//! Cloud services other than the three priority ones (D-050): what the
//! engine does on a service that reports no content hash, in the two
//! shapes rclone's own data shows (docs/PROVIDER_AUDIT.md):
//!
//! * no hash, and the service keeps the time a file is given (FTP, SMB,
//!   SFTP without shell hashes, HDFS, ...): size and modified time;
//! * no hash, and the service sets file times itself (Mega, Seafile, Zoho,
//!   SugarSync, ...): the time says when something was stored, not what.
//!   A new time on a file of the same size is settled by reading the
//!   cloud's copy and comparing it with what was synced, before it is
//!   taken as changed or as unchanged. Until D-050 only Drime was treated
//!   so; on any other such service a restamp was a download, and a
//!   restamp under a local edit was a conflict copy of an unchanged file.
//!
//! Each case: uploads, downloads, conflicts, Trash. The drive's type here
//! is `memory`, a type Synclone knows nothing about by name.

mod common;

use common::*;
use synclone_core::compare::CompareMethod;
use synclone_core::*;
use synclone_rclone::MockRclone;

const SYNCED: &[u8] = b"cloud edit here";
const EDITED: &[u8] = b"cloud edit HERE";

/// No hash; times are kept.
async fn kept_times() -> H {
    harness_with(MockRclone::new().without_hashes(), None).await
}

/// No hash; the service stamps its own times.
async fn own_times() -> H {
    harness_with(MockRclone::new().without_hashes().with_own_times(), None).await
}

fn lines(h: &H) -> Vec<String> {
    h.eng.db.activity(500).unwrap().into_iter().map(|a| a.message).collect()
}

/// Transfers the fake cloud saw: (read from the cloud, written to it).
fn transfers(h: &H) -> (Vec<String>, Vec<String>) {
    let all: Vec<_> = h
        .mock
        .addressed()
        .into_iter()
        .filter(|a| a.method == "operations/copyfile")
        .collect();
    let mut reads = Vec::new();
    let mut writes = Vec::new();
    for c in all.chunks(2) {
        if c.len() == 2 {
            if c[0].fs == FS {
                reads.push(c[0].path.clone());
            }
            if c[1].fs == FS {
                writes.push(c[1].path.clone());
            }
        }
    }
    (reads, writes)
}

fn edit_here(h: &H, p: &str, data: &[u8]) {
    h.write_local(p, data);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

fn delete_here(h: &H, p: &str) {
    std::fs::remove_file(h.local(p)).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalDeleted {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

async fn settle(h: &H) {
    h.eng.run_until_idle(true, 50).await.unwrap();
    h.clock.advance(60_000);
    h.sync().await;
}

async fn synced(h: &H) {
    h.write_local("conf.txt", SYNCED);
    h.write_local("docs/other.txt", b"something else");
    h.sync().await;
    assert_eq!(h.remote("conf.txt").unwrap(), SYNCED);
}

/// The method is decided from what the service reports, said in the log
/// line of the connection and kept for the drive's details.
#[tokio::test]
async fn the_method_is_chosen_from_what_the_service_reports() {
    let h = harness().await;
    assert_eq!(h.eng.compare_method(&h.d), CompareMethod::Hash("md5".into()));
    let h = kept_times().await;
    assert_eq!(h.eng.compare_method(&h.d), CompareMethod::SizeAndTime);
    let h = own_times().await;
    assert_eq!(
        h.eng.compare_method(&h.d),
        CompareMethod::ContentWhenInDoubt { named: false }
    );
    let h = harness_with(MockRclone::new().like_drime(), None).await;
    assert_eq!(
        h.eng.compare_method(&h.d),
        CompareMethod::ContentWhenInDoubt { named: true }
    );
    // The "Connected" entry of Recent activity says how, when opened.
    let connected = h
        .eng
        .db
        .activity(50)
        .unwrap()
        .into_iter()
        .find(|a| a.message.starts_with("Connected "))
        .expect("a Connected entry");
    let how = connected.details.unwrap_or_default();
    assert!(
        how.starts_with("How changes are told: By size, and by asking the service"),
        "{how}"
    );
}

// ---------------------------------------------------------------------
// Uploads.

/// An upload settles: the next checks transfer nothing, though on the
/// second kind of service the cloud's copy carries the server's time, not
/// the file's.
#[tokio::test]
async fn an_upload_settles_and_is_not_fetched_back() {
    for h in [kept_times().await, own_times().await] {
        synced(&h).await;
        h.mock.clear_calls();
        for _ in 0..3 {
            h.clock.advance(60_000);
            h.sync().await;
        }
        let (reads, writes) = transfers(&h);
        assert!(reads.is_empty() && writes.is_empty(), "{:?}", h.mock.calls());
        assert!(h.conflict_copies("").is_empty());
        let it = h.item("conf.txt").unwrap();
        assert!(it.local_state == LocalState::Downloaded && !it.dirty, "{it:?}");
    }
}

/// A same-size edit here is uploaded, once.
#[tokio::test]
async fn a_same_size_edit_here_is_uploaded_once() {
    for h in [kept_times().await, own_times().await] {
        synced(&h).await;
        h.mock.clear_calls();
        edit_here(&h, "conf.txt", EDITED);
        settle(&h).await;
        assert_eq!(h.remote("conf.txt").unwrap(), EDITED, "{:?}", lines(&h));
        assert_eq!(transfers(&h).1, vec!["conf.txt"], "{:?}", h.mock.calls());
        assert!(h.conflict_copies("").is_empty());
        h.mock.clear_calls();
        h.clock.advance(60_000);
        h.sync().await;
        assert!(transfers(&h).1.is_empty(), "{:?}", h.mock.calls());
    }
}

// ---------------------------------------------------------------------
// Downloads.

/// Other content of the same size written over the cloud's copy by
/// another device (the ID stays, the time moves) is downloaded.
#[tokio::test]
async fn a_same_size_change_in_the_cloud_is_downloaded() {
    for h in [kept_times().await, own_times().await] {
        synced(&h).await;
        h.mock.clear_calls();
        h.mock.overwrite(FS, "conf.txt", EDITED, 90);
        h.clock.advance(60_000);
        h.sync().await;
        assert_eq!(h.read_local("conf.txt").unwrap(), EDITED, "{:?}", lines(&h));
        assert_eq!(h.remote("conf.txt").unwrap(), EDITED);
        assert!(h.conflict_copies("").is_empty());
        assert!(transfers(&h).1.is_empty(), "nothing uploaded: {:?}", h.mock.calls());
    }
}

/// A change of another size is downloaded on both; a file that is only in
/// the cloud here opens with the new content.
#[tokio::test]
async fn a_change_of_another_size_is_downloaded_and_a_cloud_only_file_opens_new() {
    for h in [kept_times().await, own_times().await] {
        synced(&h).await;
        h.mock.overwrite(FS, "conf.txt", b"a longer version from elsewhere", 90);
        h.put("cloud only.txt", SYNCED);
        h.clock.advance(60_000);
        h.sync().await;
        assert_eq!(h.read_local("conf.txt").unwrap(), b"a longer version from elsewhere");
        assert!(h.is_placeholder("cloud only.txt"));
        h.mock.overwrite(FS, "cloud only.txt", EDITED, 90);
        h.clock.advance(60_000);
        h.sync().await;
        h.open("cloud only.txt").await;
        assert_eq!(h.read_local("cloud only.txt").unwrap(), EDITED);
        assert!(h.conflict_copies("").is_empty());
    }
}

/// Where the service sets times itself, a new time alone is not a change:
/// the content is read and compared once, nothing on this computer is
/// touched, Recent activity stays quiet, and the next checks read nothing.
/// (Until D-050 this was a download on every service but Drime.)
#[tokio::test]
async fn a_restamp_on_a_service_that_sets_its_own_times_changes_nothing_here() {
    let h = own_times().await;
    synced(&h).await;
    let before = h.status("conf.txt");
    let activity = lines(&h).len();
    h.mock.clear_calls();
    h.mock.restamp(FS, "conf.txt", 600);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.status("conf.txt"), before, "the file here is untouched");
    assert_eq!(
        lines(&h).len(),
        activity,
        "{:?}",
        &lines(&h)[..lines(&h).len() - activity]
    );
    let (reads, writes) = transfers(&h);
    assert_eq!(reads, vec!["conf.txt"], "read once to compare: {:?}", h.mock.calls());
    assert!(writes.is_empty());
    h.mock.clear_calls();
    for _ in 0..2 {
        h.clock.advance(60_000);
        h.sync().await;
    }
    assert!(transfers(&h).0.is_empty(), "settled: {:?}", h.mock.calls());
    let it = h.item("conf.txt").unwrap();
    assert!(it.local_state == LocalState::Downloaded && !it.dirty, "{it:?}");
}

/// The case times cannot show at all: other content, the same size, the
/// same second. On a service with kept times that is beyond what size and
/// time can tell (as for any sync tool without hashes); what matters is
/// that an edit here is then still never lost: it goes up as the newer
/// version, and the cloud's unseen version is what the service's own
/// version history is for. Recorded here so the limit is a tested fact.
#[tokio::test]
async fn the_same_size_and_the_same_time_is_the_limit_of_size_and_time() {
    let h = kept_times().await;
    synced(&h).await;
    h.mock.overwrite(FS, "conf.txt", EDITED, 0);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(
        h.read_local("conf.txt").unwrap(),
        SYNCED,
        "not noticed: {:?}",
        lines(&h)
    );
    assert_eq!(h.remote("conf.txt").unwrap(), EDITED, "and not overwritten by a check");
    assert!(h.conflict_copies("").is_empty());
}

// ---------------------------------------------------------------------
// Conflicts.

/// An edit here on top of a same-size change there: both versions are
/// kept, the cloud's under the name, and nothing is uploaded over it.
#[tokio::test]
async fn an_edit_here_and_a_same_size_change_there_make_a_conflict_copy() {
    for kind in ["kept", "own"] {
        for mine in [&b"local edit made"[..], &b"a longer local edit"[..]] {
            let h = if kind == "kept" {
                kept_times().await
            } else {
                own_times().await
            };
            synced(&h).await;
            h.mock.overwrite(FS, "conf.txt", EDITED, 90);
            h.mock.clear_calls();
            edit_here(&h, "conf.txt", mine);
            settle(&h).await;
            assert_eq!(
                h.remote("conf.txt").unwrap(),
                EDITED,
                "{kind}: the cloud's version was overwritten: {:?}",
                lines(&h)
            );
            assert!(
                !transfers(&h).1.contains(&"conf.txt".to_string()),
                "{kind}: nothing was ever uploaded over conf.txt: {:?}",
                h.mock.calls()
            );
            assert_eq!(h.read_local("conf.txt").unwrap(), EDITED);
            let copies = h.conflict_copies("");
            assert_eq!(copies.len(), 1, "{kind}: {copies:?}: {:?}", lines(&h));
            assert_eq!(h.read_local(&copies[0]).unwrap(), mine);
            assert_eq!(h.remote(&copies[0]).unwrap(), mine);
            assert_eq!(h.eng.open_conflicts().unwrap().len(), 1);
        }
    }
}

/// An edit here while the service only restamped its copy: no conflict,
/// the edit is uploaded. (Until D-050: a conflict copy of a file nobody
/// else had changed, on every such service but Drime.)
#[tokio::test]
async fn an_edit_here_after_a_restamp_there_is_just_an_upload() {
    let h = own_times().await;
    synced(&h).await;
    h.mock.restamp(FS, "conf.txt", 600);
    edit_here(&h, "conf.txt", b"a longer local edit");
    settle(&h).await;
    assert_eq!(h.remote("conf.txt").unwrap(), b"a longer local edit", "{:?}", lines(&h));
    assert!(h.conflict_copies("").is_empty(), "{:?}", lines(&h));
    assert!(h.eng.open_conflicts().unwrap().is_empty());
}

// ---------------------------------------------------------------------
// Trash.

/// A file deleted here waits in Synclone's Trash and stays in the cloud;
/// Restore brings it back; deleting it from the cloud deletes it.
#[tokio::test]
async fn the_trash_keeps_restores_and_deletes() {
    for h in [kept_times().await, own_times().await] {
        synced(&h).await;
        delete_here(&h, "conf.txt");
        h.eng.run_until_idle(true, 50).await.unwrap();
        let entry = h.eng.trash_list().unwrap().pop().expect("in the Trash");
        assert_eq!(h.remote("conf.txt").unwrap(), SYNCED, "still in the cloud");
        h.eng.restore_trash(entry.id, None).unwrap();
        h.eng.run_until_idle(true, 50).await.unwrap();
        assert!(h.eng.trash_list().unwrap().is_empty());
        h.open("conf.txt").await;
        assert_eq!(h.read_local("conf.txt").unwrap(), SYNCED);

        delete_here(&h, "conf.txt");
        h.eng.run_until_idle(true, 50).await.unwrap();
        let entry = h.eng.trash_list().unwrap().pop().expect("in the Trash again");
        h.eng.empty_trash_entry(entry.id).await.unwrap();
        assert!(h.remote("conf.txt").is_none(), "{:?}", lines(&h));
        assert_eq!(h.remote("docs/other.txt").unwrap(), b"something else", "only that one");
    }
}

/// The Trash never deletes a version it has not seen: a file changed in
/// the cloud after it was deleted here (the same size) comes back instead.
/// One the service only restamped is deleted as asked.
#[tokio::test]
async fn the_trash_does_not_delete_a_version_changed_since() {
    for kind in ["kept", "own"] {
        let h = if kind == "kept" {
            kept_times().await
        } else {
            own_times().await
        };
        synced(&h).await;
        delete_here(&h, "conf.txt");
        h.eng.run_until_idle(true, 50).await.unwrap();
        let entry = h.eng.trash_list().unwrap().pop().expect("in the Trash");
        h.mock.overwrite(FS, "conf.txt", EDITED, 90);
        h.eng.empty_trash_entry(entry.id).await.unwrap();
        assert_eq!(h.remote("conf.txt").as_deref(), Some(EDITED), "{kind}: {:?}", lines(&h));
        assert!(h.eng.trash_list().unwrap().is_empty(), "{kind}: restored, not waiting");
    }
    let h = own_times().await;
    synced(&h).await;
    delete_here(&h, "conf.txt");
    h.eng.run_until_idle(true, 50).await.unwrap();
    let entry = h.eng.trash_list().unwrap().pop().expect("in the Trash");
    h.mock.restamp(FS, "conf.txt", 600);
    h.eng.empty_trash_entry(entry.id).await.unwrap();
    assert!(h.remote("conf.txt").is_none(), "{:?}", lines(&h));
}

/// On services where an upload is first written under a working name
/// (SFTP, FTP, SMB, a local folder: `<name>.<8 hex digits>.partial`, by
/// rclone), a listing made while an upload runs shows that working file.
/// It is not a file of the person's: it gets no entry here, and one that
/// was taken in earlier goes. A file that merely ends in `.partial` is
/// shown like any other. (Seen in CI, 2026-12-08: the retest kit found
/// `movie final.bin.aaa1c01f.partial` in the Synclone folder.)
#[tokio::test]
async fn an_upload_still_being_written_in_the_cloud_is_not_shown_as_a_file() {
    for h in [kept_times().await, harness_with(MockRclone::new(), None).await] {
        h.put("movie.bin", SYNCED);
        h.put("movie.bin.aaa1c01f.partial", b"half of it");
        h.put("notes.partial", b"a file somebody named so");
        h.clock.advance(60_000);
        h.sync().await;
        assert!(h.is_placeholder("movie.bin"));
        assert!(h.item("notes.partial").is_some(), "{:?}", lines(&h));
        assert_eq!(
            h.status("movie.bin.aaa1c01f.partial"),
            LocalStatus::Absent,
            "{:?}",
            lines(&h)
        );
        assert!(h.item("movie.bin.aaa1c01f.partial").is_none());
        // Nothing was changed in the cloud over it.
        assert_eq!(h.remote("movie.bin.aaa1c01f.partial").unwrap(), b"half of it");
        assert!(transfers(&h).1.is_empty(), "{:?}", h.mock.calls());
    }
}
