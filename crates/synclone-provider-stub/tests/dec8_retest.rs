//! What the 8 Dec retest found (build #56 in a virtual machine, D-051),
//! against the fake cloud:
//!
//! * B1: a conflict copy was itself taken for a conflict, five times over,
//!   on OneDrive. The step that makes a conflict copy also uploads it; the
//!   copy's own look (the folder watcher reports the new file) ran beside
//!   that step when something else was running the queue too, which
//!   Refresh does, and met the copy's own upload half done.
//! * B3: a folder deleted in the cloud stayed here. OneDrive answers a
//!   question about a path whose folder is gone with an error that was not
//!   read as "not there"; and a folder inside the deleted folder was never
//!   looked at, so the folder above it waited for good.
//! * B3: a step that failed stayed in "What needs attention" after its
//!   file was gone from both sides.
//! * B2: Refresh did not answer while one step could not finish.

mod common;

use std::time::{Duration, Instant};

use common::*;
use synclone_core::*;
use synclone_rclone::{ErrorKind, MockRclone};

const V1: &[u8] = b"the version both sides start from\r\n";
const HERE: &[u8] = b"edited on this PC while the drive was paused, and longer than before\r\n";
const THERE: &[u8] = b"changed in the cloud\r\n";

fn lines(h: &H) -> Vec<String> {
    h.eng.db.activity(500).unwrap().into_iter().map(|a| a.message).collect()
}

fn uploads_of(h: &H, path: &str) -> usize {
    let line = format!("Uploaded {path}");
    lines(h).iter().filter(|l| **l == line).count()
}

/// The 8 Dec case: a file changed here and in the cloud; while the step
/// that keeps both is still uploading the copy, the watcher reports the
/// copy as a new file and a second runner (Refresh) works the queue too.
/// With `early`, the cloud lists the copy from the moment its upload
/// starts, not yet complete.
async fn conflict_with_the_copy_looked_at_during_its_upload(h: &H, early: bool) {
    h.write_local("c4/both changed.txt", V1);
    h.sync().await;
    assert_eq!(h.remote("c4/both changed.txt").unwrap(), V1);

    h.write_local("c4/both changed.txt", HERE);
    h.mock.overwrite(FS, "c4/both changed.txt", THERE, 5);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("c4/both changed.txt"),
        })
        .unwrap();
    h.mock.set_latency(15);
    h.mock.set_upload_latency(400);
    h.mock.show_uploads_early(early);

    // Two runners work the queue, as in the retest: the service's own
    // loop, and Refresh, which runs what is waiting without delay.
    let runner = |eng: std::sync::Arc<Engine>| {
        tokio::spawn(async move {
            for _ in 0..250 {
                eng.run_until_idle(true, 20).await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    let (one, two) = (runner(h.eng.clone()), runner(h.eng.clone()));
    // The watcher: every new conflict copy is reported once, as soon as it
    // is there.
    let mut reported: Vec<String> = Vec::new();
    while !(one.is_finished() && two.is_finished()) {
        for name in h.conflict_copies("c4") {
            if !reported.contains(&name) {
                h.eng
                    .handle_event(ProviderEvent::LocalCreated {
                        drive: h.d.id,
                        path: rp(&format!("c4/{name}")),
                    })
                    .unwrap();
                reported.push(name);
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    one.await.unwrap();
    two.await.unwrap();
    assert!(!reported.is_empty(), "the watcher saw the copy");

    h.mock.set_latency(0);
    h.mock.set_upload_latency(0);
    h.clock.advance(60_000);
    h.eng.run_until_idle(true, 50).await.unwrap();
    // And later looks: a scan, a full check of the cloud, the queue.
    for _ in 0..3 {
        h.clock.advance(400_000);
        h.sync().await;
    }

    let copies = h.conflict_copies("c4");
    assert_eq!(
        copies.len(),
        1,
        "one conflict copy here, found {copies:?}\n{:#?}",
        lines(h)
    );
    let copy = format!("c4/{}", copies[0]);
    assert_eq!(
        h.remote_conflict_copies(),
        vec![copy.clone()],
        "one conflict copy in the cloud"
    );
    let open = h.eng.open_conflicts().unwrap();
    assert_eq!(open.len(), 1, "one conflict on the list: {open:?}");
    assert_eq!(open[0].path, rp("c4/both changed.txt"));
    assert_eq!(open[0].conflict_copy_path, rp(&copy));
    let all = h.eng.db.conflicts(true).unwrap();
    assert_eq!(all.len(), 1, "the copy was never itself judged a conflict: {all:?}");
    assert_eq!(h.read_local("c4/both changed.txt").unwrap(), THERE);
    assert_eq!(h.remote("c4/both changed.txt").unwrap(), THERE);
    assert_eq!(h.read_local(&copy).unwrap(), HERE);
    assert_eq!(h.remote(&copy).unwrap(), HERE);
    assert_eq!(uploads_of(h, &copy), 1, "the copy is uploaded once\n{:#?}", lines(h));
    assert!(
        !lines(h).iter().any(|l| l.starts_with(&format!("Downloaded {copy}"))),
        "the copy is never fetched back over itself\n{:#?}",
        lines(h)
    );
    let it = h.item(&copy).unwrap();
    assert!(it.synced.is_some() && !it.dirty, "the copy is in sync: {it:?}");
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:?}", h.eng.db.ops(None));
}

/// B1 on a service with a content hash (OneDrive's kind), the copy listed
/// by the cloud while its upload still runs.
#[tokio::test]
async fn a_conflict_copy_is_never_itself_a_conflict_with_a_content_hash() {
    let h = harness().await;
    assert!(h.d.hash_type.is_some());
    conflict_with_the_copy_looked_at_during_its_upload(&h, true).await;
}

/// The same service, where the cloud shows a file only once it is whole:
/// the copy must still be uploaded once, not twice side by side.
#[tokio::test]
async fn a_conflict_copy_is_uploaded_once_with_a_content_hash() {
    let h = harness().await;
    conflict_with_the_copy_looked_at_during_its_upload(&h, false).await;
}

/// B1 on a service without a content hash that keeps file times.
#[tokio::test]
async fn a_conflict_copy_is_never_itself_a_conflict_without_a_content_hash() {
    let h = harness_with(MockRclone::new().without_hashes(), None).await;
    assert!(h.d.hash_type.is_none() && h.d.keeps_mod_times);
    conflict_with_the_copy_looked_at_during_its_upload(&h, true).await;
}

#[tokio::test]
async fn a_conflict_copy_is_uploaded_once_without_a_content_hash() {
    let h = harness_with(MockRclone::new().without_hashes(), None).await;
    conflict_with_the_copy_looked_at_during_its_upload(&h, false).await;
}

/// B1 on a service with neither a hash nor kept times (Drime's kind, here
/// without Drime's own answer about content).
#[tokio::test]
async fn a_conflict_copy_is_never_itself_a_conflict_where_the_content_decides() {
    let h = harness_with(MockRclone::new().without_hashes().with_own_times(), None).await;
    assert!(h.d.hash_type.is_none() && !h.d.keeps_mod_times);
    conflict_with_the_copy_looked_at_during_its_upload(&h, true).await;
}

/// B1 on Drime as measured, answering about content.
#[tokio::test]
async fn a_conflict_copy_is_never_itself_a_conflict_on_drime() {
    let h = harness_with(MockRclone::new().like_drime().with_content_tags(), None).await;
    conflict_with_the_copy_looked_at_during_its_upload(&h, true).await;
}

/// A conflict copy whose upload stopped half-way (the service was stopped,
/// the connection dropped): the cloud holds part of it and nothing is
/// recorded. It is sent again; it is not a conflict.
#[tokio::test]
async fn a_conflict_copy_left_half_uploaded_is_sent_again() {
    let h = harness().await;
    h.write_local("c4/both changed.txt", V1);
    h.sync().await;
    h.write_local("c4/both changed.txt", HERE);
    h.mock.overwrite(FS, "c4/both changed.txt", THERE, 5);
    // The copy's upload fails; the step is tried again later.
    h.mock.fail_next("operations/copyfile", ErrorKind::Other, 1);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("c4/both changed.txt"),
        })
        .unwrap();
    h.eng.run_until_idle(true, 1).await.unwrap();
    let copies = h.conflict_copies("c4");
    assert_eq!(copies.len(), 1, "{copies:?}");
    let copy = format!("c4/{}", copies[0]);
    assert!(h.item(&copy).is_none() && h.remote(&copy).is_none());
    // What the cloud kept of the failed upload; and the watcher's report.
    h.put(&copy, &HERE[..20]);
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp(&copy),
        })
        .unwrap();
    // The copy's own look runs first (the other step is still waiting).
    {
        let c = h.eng.db.lock();
        c.execute("UPDATE ops SET not_before = 0 WHERE path = ?1", [copy.as_str()])
            .unwrap();
    }
    h.eng.run_until_idle(false, 5).await.unwrap();
    assert_eq!(h.conflict_copies("c4"), vec![copies[0].clone()], "no copy of the copy");
    assert_eq!(
        h.remote(&copy).unwrap(),
        HERE,
        "the copy is whole in the cloud\n{:#?}\n{:#?}",
        h.eng.db.ops(None),
        lines(&h)
    );
    h.clock.advance(400_000);
    h.sync().await;
    assert_eq!(h.conflict_copies("c4").len(), 1);
    assert_eq!(h.eng.db.conflicts(true).unwrap().len(), 1);
    assert_eq!(h.read_local("c4/both changed.txt").unwrap(), THERE);
    assert_eq!(h.read_local(&copy).unwrap(), HERE);
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:?}", h.eng.db.ops(None));
}

// ----------------------------------------------------------------------
// B3
// ----------------------------------------------------------------------

/// A run folder as the kit left it: folders two deep, downloaded files in
/// them, everything in sync.
async fn synced_run_folder(h: &H) {
    h.write_local("run/c1/a.txt", b"file a");
    h.write_local("run/c4/both changed.txt", b"cloud version");
    h.write_local("run/c4/deep/er/leaf.txt", b"leaf");
    h.write_local("run/top.txt", b"top");
    h.sync().await;
    for p in [
        "run/c1/a.txt",
        "run/c4/both changed.txt",
        "run/c4/deep/er/leaf.txt",
        "run/top.txt",
    ] {
        assert!(h.remote(p).is_some(), "{p} uploaded");
    }
}

async fn settle(h: &H) {
    for _ in 0..6 {
        h.clock.advance(400_000);
        h.sync().await;
    }
}

fn assert_run_folder_gone(h: &H) {
    assert!(
        !h.local("run").exists(),
        "the folder deleted in the cloud is gone here: {:?}\nops: {:#?}\n{:#?}",
        h.stub
            .scan(&h.d)
            .unwrap()
            .into_iter()
            .map(|e| e.path.to_string())
            .collect::<Vec<_>>(),
        h.eng.db.ops(None).unwrap(),
        lines(h)
    );
    let left: Vec<String> = h
        .eng
        .db
        .subtree(h.d.id, &rp("run"))
        .unwrap()
        .into_iter()
        .map(|i| i.path.to_string())
        .collect();
    assert!(left.is_empty() && h.item("run").is_none(), "no record of it: {left:?}");
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:#?}", h.eng.db.ops(None));
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert_eq!(h.recycled().len(), 4, "its four files went to the system's bin");
    assert!(h.eng.trash_list().unwrap().is_empty(), "nothing in Synclone's Trash");
    assert_nothing_put_back(h);
}

/// The folder deleted in the cloud is not made again there, in part or
/// whole.
fn assert_nothing_put_back(h: &H) {
    let store = h.mock.store(FS);
    let back: Vec<&String> = store
        .dirs
        .keys()
        .chain(store.files.keys())
        .filter(|k| k.as_str() == "run" || k.starts_with("run/"))
        .collect();
    assert!(back.is_empty(), "made again in the cloud: {back:?}\n{:#?}", lines(h));
}

/// The same folder as it is when it came from the cloud: its files opened
/// (downloaded), its folders only ever shown, never synced themselves.
async fn run_folder_from_the_cloud(h: &H) {
    for (p, data) in [
        ("run/c1/a.txt", &b"file a"[..]),
        ("run/c4/both changed.txt", b"cloud version"),
        ("run/c4/deep/er/leaf.txt", b"leaf"),
        ("run/top.txt", b"top"),
    ] {
        h.put(p, data);
    }
    h.sync().await;
    for p in [
        "run/c1/a.txt",
        "run/c4/both changed.txt",
        "run/c4/deep/er/leaf.txt",
        "run/top.txt",
    ] {
        h.open(p).await;
        assert!(matches!(h.status(p), LocalStatus::File(_)), "{p} is downloaded");
    }
}

/// A folder with folders inside it, deleted in the cloud: all of it goes
/// here too (rule 6), the files to the system's bin.
#[tokio::test]
async fn a_folder_tree_deleted_in_the_cloud_is_removed_here() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.mock.remove(FS, "run");
    settle(&h).await;
    assert_run_folder_gone(&h);
}

/// A tree that came from the cloud, deleted there: every folder goes,
/// whatever order they are looked at in, and none is made again in the
/// cloud. (Found by the layer 3 test: a folder that was only ever shown
/// has no synced state, was not waited for, and the folder above it was
/// taken to hold something worth keeping.)
#[tokio::test]
async fn a_folder_tree_from_the_cloud_deleted_there_is_removed_here() {
    let h = harness().await;
    run_folder_from_the_cloud(&h).await;
    h.mock.remove(FS, "run");
    settle(&h).await;
    assert_run_folder_gone(&h);
}

#[tokio::test]
async fn a_folder_tree_from_the_cloud_deleted_there_is_removed_here_when_the_service_answers_with_an_error() {
    let h = harness().await;
    run_folder_from_the_cloud(&h).await;
    h.mock.fail_under_missing_folders(true);
    h.mock.remove(FS, "run");
    settle(&h).await;
    assert_run_folder_gone(&h);
}

/// A folder just removed can go on being listed for a moment (Windows
/// lists it until the last program lets go). The folder above it must
/// not take that for something worth keeping: it was made again in the
/// cloud and stayed here (the layer 3 test in CI on 9 Dec, one run in
/// two there, about one in eleven on a busy PC).
#[tokio::test]
async fn a_removed_folder_that_is_still_listed_does_not_keep_the_folder_above_it() {
    let h = harness().await;
    run_folder_from_the_cloud(&h).await;
    h.stub.list_although_gone(h.d.id, &rp("run/c4/gone"));
    h.stub.list_although_gone(h.d.id, &rp("run/c4/deep/er/gone too"));
    h.mock.remove(FS, "run");
    settle(&h).await;
    h.stub.list_what_is_there();
    assert_run_folder_gone(&h);
}

/// A look at a file that began before the delete was seen can write back
/// that the file is in the cloud. The folder above it, looked at before
/// the file is looked at again, must wait for it and not be made again in
/// the cloud.
#[tokio::test]
async fn a_file_wrongly_recorded_as_in_the_cloud_does_not_keep_its_deleted_folder() {
    let h = harness_with_settings(EngineSettings {
        concurrency: 1,
        ..Default::default()
    })
    .await;
    run_folder_from_the_cloud(&h).await;
    let before = h.eng.db.item(h.d.id, &rp("run/c4/both changed.txt")).unwrap().unwrap();
    h.mock.remove(FS, "run");
    h.eng.poll_drive(h.d.id).await.unwrap();
    // The stale record, written after the delete was seen.
    h.eng.db.upsert_item(&before).unwrap();
    {
        let c = h.eng.db.lock();
        c.execute("DELETE FROM ops WHERE path = 'run/c4/both changed.txt'", [])
            .unwrap();
    }
    // Nothing is waiting to look at the file again; the folder above it
    // asks for that itself.
    settle(&h).await;
    assert_run_folder_gone(&h);
}

/// Looked at from the top down, one folder at a time, each before what is
/// inside it has been dealt with: the order that went wrong.
#[tokio::test]
async fn a_deleted_folder_tree_is_removed_whatever_order_its_folders_are_looked_at_in() {
    let h = harness_with_settings(EngineSettings {
        concurrency: 1,
        ..Default::default()
    })
    .await;
    run_folder_from_the_cloud(&h).await;
    h.mock.remove(FS, "run");
    h.eng.poll_drive(h.d.id).await.unwrap();
    // Folders first, outermost first; the files last.
    for p in ["run", "run/c4", "run/c4/deep", "run/c4/deep/er", "run/c1"] {
        let it = h.eng.db.item(h.d.id, &rp(p)).unwrap();
        assert!(it.is_some(), "{p} is known");
        {
            let c = h.eng.db.lock();
            c.execute("UPDATE ops SET not_before = 0 WHERE path = ?1", [p]).unwrap();
        }
        h.eng.run_until_idle(false, 1).await.unwrap();
    }
    settle(&h).await;
    assert_run_folder_gone(&h);
}

/// The same on a service that answers a question about a path under a
/// deleted folder with an error (OneDrive in the 8 Dec retest: HTTP 500,
/// "couldn't list files: itemNotFound"). The step failed fifty times,
/// "Attention needed" stayed, and the folder was never removed.
#[tokio::test]
async fn a_folder_deleted_in_the_cloud_is_removed_here_when_the_service_answers_with_an_error() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.mock.fail_under_missing_folders(true);
    h.mock.remove(FS, "run");
    settle(&h).await;
    assert_run_folder_gone(&h);
    assert!(
        !lines(&h).iter().any(|l| l.starts_with("Could not")),
        "nothing was reported as failing\n{:#?}",
        lines(&h)
    );
}

/// The same error for a path whose folder is still there is an error: the
/// file is not taken as deleted, and nothing here is removed.
#[tokio::test]
async fn an_error_about_a_file_whose_folder_exists_removes_nothing() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.mock.fail_next_with(
        "operations/stat",
        ErrorKind::Other,
        "couldn't list files: itemNotFound: The resource could not be found.",
    );
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("run/top.txt"),
        })
        .unwrap();
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 5).await.unwrap();
    assert_eq!(h.read_local("run/top.txt").unwrap(), b"top");
    assert!(h.recycled().is_empty());
    assert!(h.item("run/top.txt").unwrap().remote.is_some());
}

/// Rule 7 still holds under that error: a file edited here inside a folder
/// deleted in the cloud is kept and uploaded again; the rest goes.
#[tokio::test]
async fn an_edited_file_in_a_folder_deleted_in_the_cloud_is_kept_and_uploaded_again() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.mock.fail_under_missing_folders(true);
    h.write_local("run/c4/both changed.txt", b"edited here, not yet uploaded");
    h.mock.remove(FS, "run");
    settle(&h).await;
    assert_eq!(
        h.read_local("run/c4/both changed.txt").unwrap(),
        b"edited here, not yet uploaded"
    );
    assert_eq!(
        h.remote("run/c4/both changed.txt").unwrap(),
        b"edited here, not yet uploaded"
    );
    assert!(!h.local("run/c1").exists() && !h.local("run/top.txt").exists());
    assert!(!h.local("run/c4/deep").exists());
    assert_eq!(h.recycled().len(), 3);
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:#?}", h.eng.db.ops(None));
}

/// What build #56 left in the virtual machine's database: the deleted
/// folder waiting for a subfolder that no step looks at, and the file's
/// step failed for good. The fixed build clears it up by itself.
#[tokio::test]
async fn the_state_left_by_the_8_dec_build_clears_up() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.mock.fail_under_missing_folders(true);
    h.mock.remove(FS, "run");
    for p in [
        "run",
        "run/c1",
        "run/c1/a.txt",
        "run/c4",
        "run/c4/both changed.txt",
        "run/c4/deep",
        "run/c4/deep/er",
        "run/c4/deep/er/leaf.txt",
        "run/top.txt",
    ] {
        let mut it = h.item(p).unwrap();
        it.remote = None;
        h.eng.db.upsert_item(&it).unwrap();
    }
    let run = h
        .eng
        .db
        .enqueue_op("reconcile", h.d.id, &rp("run"), &serde_json::json!({}), 0)
        .unwrap();
    h.eng.db.retry_op(run, "children pending", 0).unwrap();
    let file = h
        .eng
        .db
        .enqueue_op(
            "reconcile",
            h.d.id,
            &rp("run/c4/both changed.txt"),
            &serde_json::json!({}),
            0,
        )
        .unwrap();
    h.eng
        .db
        .fail_op(file, "operations/stat failed: couldn't list files: itemNotFound")
        .unwrap();
    assert_eq!(h.eng.failed_steps().unwrap().len(), 1, "its file is still here");
    // "Try again", as the owner pressed it; then time passes.
    h.eng.db.retry_failed(None).unwrap();
    for _ in 0..8 {
        h.clock.advance(60_000);
        h.eng.run_until_idle(false, 20).await.unwrap();
    }
    assert!(
        !h.local("run").exists(),
        "ops: {:#?}\n{:#?}",
        h.eng.db.ops(None),
        lines(&h)
    );
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:#?}", h.eng.db.ops(None));
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert_eq!(h.recycled().len(), 4);
}

/// A step that failed for good is listed until its file is gone from both
/// sides; then it clears itself, with no "Try again".
#[tokio::test]
async fn a_failed_step_clears_itself_once_its_file_is_gone_from_both_sides() {
    let h = harness_with_settings(EngineSettings {
        max_attempts: 3,
        concurrency: 2,
        ..Default::default()
    })
    .await;
    h.sync().await;
    h.write_local("notes/stuck.txt", b"cannot be sent");
    h.mock.fail_next("operations/copyfile", ErrorKind::Other, 50);
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("notes/stuck.txt"),
        })
        .unwrap();
    for _ in 0..10 {
        h.clock.advance(3_600_000);
        h.eng.run_until_idle(false, 5).await.unwrap();
    }
    let failed = h.eng.failed_steps().unwrap();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].path, rp("notes/stuck.txt"));
    // Still here: it stays listed, however often it is asked.
    assert_eq!(h.eng.failed_steps().unwrap().len(), 1);
    // Deleted here; it never reached the cloud.
    std::fs::remove_file(h.local("notes/stuck.txt")).unwrap();
    assert!(h.remote("notes/stuck.txt").is_none());
    assert!(
        h.eng.failed_steps().unwrap().is_empty(),
        "gone from both sides: nothing needs attention"
    );
    assert!(h.eng.db.ops(Some("failed")).unwrap().is_empty());
    assert!(h.item("notes/stuck.txt").is_none());
}

/// Gone here but still in the cloud is not "gone from both sides".
#[tokio::test]
async fn a_failed_step_stays_while_the_cloud_still_has_the_file() {
    let h = harness_with_settings(EngineSettings {
        max_attempts: 3,
        concurrency: 2,
        ..Default::default()
    })
    .await;
    h.write_local("notes/kept.txt", b"v1");
    h.sync().await;
    h.write_local("notes/kept.txt", b"v2 cannot be sent");
    h.mock.fail_next("operations/copyfile", ErrorKind::Other, 50);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("notes/kept.txt"),
        })
        .unwrap();
    for _ in 0..10 {
        h.clock.advance(3_600_000);
        h.eng.run_until_idle(false, 5).await.unwrap();
    }
    assert_eq!(h.eng.failed_steps().unwrap().len(), 1);
    std::fs::remove_file(h.local("notes/kept.txt")).unwrap();
    assert_eq!(h.eng.failed_steps().unwrap().len(), 1, "the cloud still has it");
    assert_eq!(h.remote("notes/kept.txt").unwrap(), b"v1");
}

// ----------------------------------------------------------------------
// B2
// ----------------------------------------------------------------------

/// Refresh answers although one step cannot finish (a file a program keeps
/// open; in the retest, a folder waiting for a subfolder nobody looked
/// at), and still does everything else that is waiting.
#[tokio::test]
async fn refresh_answers_while_a_step_cannot_finish() {
    let h = harness().await;
    h.sync().await;
    h.write_local("held open.txt", b"a program is writing this");
    h.write_local("ready.txt", b"ready to go");
    h.stub.set_open(h.d.id, &rp("held open.txt"), true);
    let t = Instant::now();
    let r = tokio::time::timeout(
        Duration::from_secs(20),
        h.eng.refresh(&[h.d.id], Duration::from_millis(600)),
    )
    .await
    .expect("Refresh answers")
    .unwrap();
    assert!(t.elapsed() < Duration::from_secs(5), "took {:?}", t.elapsed());
    assert_eq!(h.remote("ready.txt").unwrap(), b"ready to go");
    assert!(h.remote("held open.txt").is_none());
    assert_eq!(r.waiting, 1, "it says one step is still waiting: {r:?}");
    // Closed: the service's own loop sends it, with no second Refresh.
    h.stub.set_open(h.d.id, &rp("held open.txt"), false);
    h.clock.advance(60_000);
    h.eng.run_until_idle(false, 10).await.unwrap();
    assert_eq!(h.remote("held open.txt").unwrap(), b"a program is writing this");
}

/// One Refresh tries a failing step once more, not fifty times: in the
/// retest a single Refresh used up every try of a step in 88 seconds and
/// left it under "Attention needed".
#[tokio::test]
async fn refresh_does_not_use_up_a_failing_steps_tries() {
    let h = harness().await;
    h.sync().await;
    h.write_local("flaky.txt", b"the service is having a bad minute");
    h.mock.fail_next("operations/copyfile", ErrorKind::Other, 1000);
    let r = h.eng.refresh(&[h.d.id], Duration::from_millis(600)).await.unwrap();
    let ops = h.eng.db.ops(None).unwrap();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert_eq!(ops[0].state, "pending", "still being tried, not given up on");
    assert!(ops[0].attempts <= 2, "tried {} times by one Refresh", ops[0].attempts);
    assert_eq!(r.waiting, 1);
    assert!(h.eng.failed_steps().unwrap().is_empty());
}

// ----- What pull request #24 left without a test of its own (10 Dec) -----

/// A file made here inside the folder and never uploaded, not even once:
/// when the folder is deleted in the cloud the file is kept and uploaded,
/// and the rest of the folder goes. With the cloud answering plainly and
/// with OneDrive's error.
#[tokio::test]
async fn a_new_file_never_uploaded_in_a_folder_deleted_in_the_cloud_is_kept_and_uploaded() {
    for with_error in [false, true] {
        let h = harness().await;
        synced_run_folder(&h).await;
        h.mock.fail_under_missing_folders(with_error);
        h.write_local("run/c4/brand new.txt", b"made here, never uploaded");
        assert!(h.item("run/c4/brand new.txt").is_none(), "not known yet");
        h.mock.remove(FS, "run");
        settle(&h).await;
        let why = format!("with_error={with_error}\n{:#?}", lines(&h));
        assert_eq!(
            h.read_local("run/c4/brand new.txt").as_deref(),
            Some(&b"made here, never uploaded"[..]),
            "{why}"
        );
        assert_eq!(
            h.remote("run/c4/brand new.txt").as_deref(),
            Some(&b"made here, never uploaded"[..]),
            "{why}"
        );
        assert!(!h.local("run/c1").exists() && !h.local("run/top.txt").exists(), "{why}");
        assert!(
            !h.local("run/c4/both changed.txt").exists() && !h.local("run/c4/deep").exists(),
            "{why}"
        );
        assert_eq!(h.recycled().len(), 4, "the four synced files went to the bin\n{why}");
        assert!(h.eng.trash_list().unwrap().is_empty(), "{why}");
        assert!(h.eng.failed_steps().unwrap().is_empty(), "{why}");
        assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:#?}", h.eng.db.ops(None));
    }
}

/// Entries that were only ever shown (cloud-only, nothing of them on this
/// computer) are removed with the folder: not kept, not put in the bin,
/// not put in Synclone's Trash. The one downloaded file beside them goes
/// to the bin.
#[tokio::test]
async fn cloud_only_entries_in_a_folder_deleted_in_the_cloud_are_removed() {
    for with_error in [false, true] {
        let h = harness().await;
        for (p, data) in [
            ("run/c1/shown only.txt", &b"one"[..]),
            ("run/c4/deep/shown only too.txt", b"two"),
            ("run/c4/opened.txt", b"three"),
        ] {
            h.put(p, data);
        }
        h.sync().await;
        h.open("run/c4/opened.txt").await;
        assert!(h.is_placeholder("run/c1/shown only.txt") && h.is_placeholder("run/c4/deep/shown only too.txt"));
        h.mock.fail_under_missing_folders(with_error);
        h.mock.remove(FS, "run");
        settle(&h).await;
        let why = format!(
            "with_error={with_error}\nhere: {:?}\nknown: {:?}\nsteps: {:?}\n{:#?}",
            h.stub
                .scan(&h.d)
                .unwrap()
                .into_iter()
                .map(|e| format!("{} {:?}", e.path, e.status))
                .collect::<Vec<_>>(),
            h.eng
                .db
                .subtree(h.d.id, &rp("run"))
                .unwrap()
                .iter()
                .map(|i| format!(
                    "{} dir={} remote={} synced={} {:?}",
                    i.path,
                    i.is_dir,
                    i.remote.is_some(),
                    i.synced.is_some(),
                    i.local_state
                ))
                .collect::<Vec<_>>(),
            h.eng
                .db
                .ops(None)
                .unwrap()
                .iter()
                .map(|o| format!("{} {} {} {:?}", o.kind, o.path, o.state, o.last_error))
                .collect::<Vec<_>>(),
            lines(&h)
        );
        assert!(!h.local("run").exists(), "{why}");
        assert_eq!(
            h.recycled(),
            vec![b"three".to_vec()],
            "only the downloaded file is in the bin\n{why}"
        );
        assert!(h.eng.trash_list().unwrap().is_empty(), "{why}");
        assert!(h.eng.db.subtree(h.d.id, &rp("run")).unwrap().is_empty(), "{why}");
        assert_nothing_put_back(&h);
        assert!(h.eng.failed_steps().unwrap().is_empty(), "{why}");
    }
}

/// Seen on the real OneDrive (10 Dec): a folder deleted in the cloud while
/// it is open in Explorer answers the next look at it with an error, not
/// with "not there". Recent activity then said "the cloud did not let
/// Synclone read the folder" for each folder of the deleted tree. That
/// line is for a folder that exists and cannot be listed (the Personal
/// Vault), not for one that is gone.
#[tokio::test]
async fn a_folder_deleted_in_the_cloud_is_not_reported_as_one_the_cloud_will_not_let_us_read() {
    let h = harness().await;
    synced_run_folder(&h).await;
    h.stub.set_open_folders(vec![
        (h.d.id, rp("run")),
        (h.d.id, rp("run/c4")),
        (h.d.id, rp("run/c4/deep")),
    ]);
    h.mock.fail_under_missing_folders(true);
    h.mock.remove(FS, "run");
    for _ in 0..4 {
        h.clock.advance(60_000);
        let _ = h.eng.poll_hot(h.d.id).await;
        let _ = h.eng.poll_drive(h.d.id).await;
        h.sync().await;
    }
    settle(&h).await;
    let said: Vec<String> = lines(&h).into_iter().filter(|l| l.contains("did not let")).collect();
    assert!(said.is_empty(), "{said:#?}");
    assert_run_folder_gone(&h);
}
