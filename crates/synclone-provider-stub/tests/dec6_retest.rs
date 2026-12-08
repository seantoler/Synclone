//! N4 of the 6 Dec retest: on Drime, files were downloaded again right
//! after being uploaded or renamed, and the local file took the cloud's
//! time.
//!
//! What the trial's database shows (its write-ahead log keeps each
//! record's history; D-046): Drime's "modified" time is the time the
//! *entry* last changed, not the content. It moved four seconds after a
//! 4.9 MB picture was uploaded (7:01:41 to 7:01:45 PM), at every rename
//! (to the rename's time), and once twelve minutes after an upload, each
//! time with the same file ID and size. A file whose content really was
//! replaced (f9-drime.txt, same size) got a new ID. The engine read each
//! new time as a new version in the cloud and downloaded it (rule 2).

mod common;

use common::*;
use synclone_core::*;
use synclone_rclone::MockRclone;

async fn drime() -> H {
    harness_with(MockRclone::new().like_drime(), None).await
}

fn lines(h: &H) -> Vec<String> {
    h.eng.db.activity(500).unwrap().into_iter().map(|a| a.message).collect()
}

fn downloads(h: &H) -> Vec<String> {
    lines(h)
        .into_iter()
        .filter(|m| m.contains("Downloaded") || m.contains("Fetched"))
        .collect()
}

fn local_fp(h: &H, p: &str) -> LocalFingerprint {
    match h.status(p) {
        LocalStatus::File(fp) => fp,
        other => panic!("{p}: {other:?}"),
    }
}

/// What Drime does by itself some time after an upload: a new time on the
/// same file (same ID, same bytes).
fn restamp(h: &H, p: &str, secs_later: i64) {
    let o = &h.mock.store(FS).files[p];
    let t = o.mod_time.timestamp_nanos_opt().unwrap() + secs_later * 1_000_000_000;
    let id = h.mock.id_of(FS, p);
    h.mock.set_mtime(FS, p, t);
    assert_eq!(h.mock.id_of(FS, p), id);
}

/// Transfers into the cloud among the calls the fake cloud saw.
fn uploads(h: &H) -> Vec<String> {
    // Each transfer is noted twice: where from, then where to.
    let transfers: Vec<_> = h
        .mock
        .addressed()
        .into_iter()
        .filter(|a| a.method == "operations/copyfile")
        .collect();
    transfers
        .chunks(2)
        .filter(|c| c.len() == 2 && c[1].fs == FS)
        .map(|c| c[1].path.clone())
        .collect()
}

/// A few megabytes that are not all the same byte.
fn picture(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8 ^ (i / 4096) as u8).collect()
}

/// 7:01:42 PM "Uploaded big.jpg", 7:01:47 PM "Downloaded big.jpg".
#[tokio::test]
async fn an_uploaded_file_is_not_downloaded_when_drime_restamps_it() {
    let h = drime().await;
    let data = picture(4_894_645);
    h.write_local("big.jpg", &data);
    h.sync().await;
    assert_eq!(h.remote("big.jpg").map(|b| b.len()), Some(data.len()));
    let before = local_fp(&h, "big.jpg");

    restamp(&h, "big.jpg", 4);
    h.mock.clear_calls();
    // What followed the upload in the trial: a look at the file itself
    // (Windows reports a change when the file is marked in sync) ...
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("big.jpg"),
        })
        .unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    // ... and the next checks of the cloud.
    h.clock.advance(60_000);
    h.sync().await;

    // Until the 7 Dec retest this said "nothing is transferred at all".
    // A new time on the same ID is also what an edit in Drime's website
    // editor looks like (T1, D-047), so the cloud's copy is now read once,
    // into Synclone's own staging folder, and compared. Nothing is sent,
    // and nothing here is replaced.
    assert!(uploads(&h).is_empty(), "nothing is uploaded: {:?}", h.mock.calls());
    assert_eq!(
        h.mock.count("operations/copyfile"),
        1,
        "the cloud's copy is read once, to compare it: {:?}",
        h.mock.calls()
    );
    assert!(downloads(&h).is_empty(), "{:?}", downloads(&h));
    assert_eq!(
        local_fp(&h, "big.jpg"),
        before,
        "the local file keeps its size and time"
    );
    assert_eq!(h.read_local("big.jpg").unwrap(), data);
    let it = h.item("big.jpg").unwrap();
    assert!(it.local_state == LocalState::Downloaded && !it.dirty, "{it:?}");
}

/// 6:48:48 PM "Renamed q1a.txt to q1b.txt", 6:48:50 PM "Downloaded
/// q1b.txt"; the same for big.jpg to big2.jpg.
#[tokio::test]
async fn a_renamed_file_is_not_downloaded_though_drime_stamps_the_rename() {
    for (from, to, data) in [
        ("q1a.txt", "q1b.txt", b"q1".to_vec()),
        ("empty-a.txt", "empty-b.txt", Vec::new()),
        ("big.jpg", "big2.jpg", picture(3_000_000)),
    ] {
        let h = drime().await;
        h.write_local(from, &data);
        h.sync().await;
        let id = h.mock.id_of(FS, from).unwrap();
        let before = local_fp(&h, from);
        // Drime's clock at the rename is later than at the upload.
        h.mock.set_clock_offset(50);
        h.mock.clear_calls();

        std::fs::rename(h.local(from), h.local(to)).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp(from),
                to: rp(to),
            })
            .unwrap();
        h.eng.run_until_idle(true, 50).await.unwrap();
        h.clock.advance(60_000);
        h.sync().await;

        assert_eq!(
            h.mock.id_of(FS, to).as_deref(),
            Some(id.as_str()),
            "renamed in the cloud"
        );
        assert!(!h.mock.exists(FS, from));
        assert_eq!(
            h.mock.count("operations/copyfile"),
            0,
            "{from}: nothing is transferred: {:?}",
            h.mock.calls()
        );
        assert!(downloads(&h).is_empty(), "{from}: {:?}", downloads(&h));
        assert_eq!(local_fp(&h, to), before, "{from}: the local file keeps its time");
        let it = h.item(to).unwrap();
        assert!(it.local_state == LocalState::Downloaded && !it.dirty, "{it:?}");
        assert!(it.synced.is_some());
    }
}

/// 6:57:23 PM "0 new, 1 changed ... (open folders)" although nothing
/// changed in the cloud, then "Downloaded ...", and the local file's
/// modified time became 6:56 PM.
#[tokio::test]
async fn the_next_cloud_checks_report_no_change_after_a_restamp() {
    let h = drime().await;
    h.write_local("photos/swan.jpg", &picture(28_053));
    h.write_local("photos/other.jpg", b"another picture");
    h.sync().await;
    let before = local_fp(&h, "photos/swan.jpg");
    let lines_before = lines(&h).len();

    restamp(&h, "photos/swan.jpg", 743);
    h.mock.clear_calls();
    // The open folder's check, then a full check.
    h.eng.touch_folder(h.d.id, &rp("photos"));
    h.clock.advance(60_000);
    let hot = h.eng.poll_hot(h.d.id).await.unwrap();
    assert_eq!(hot.polled.modified, 0, "{hot:?}");
    h.eng.run_until_idle(true, 50).await.unwrap();
    let full = h.eng.poll_drive(h.d.id).await.unwrap();
    assert_eq!(full.changes(), 0, "{full:?}");
    h.eng.run_until_idle(true, 50).await.unwrap();

    // One read of the cloud's copy to compare it (see the first test).
    assert!(uploads(&h).is_empty(), "{:?}", h.mock.calls());
    assert_eq!(h.mock.count("operations/copyfile"), 1, "{:?}", h.mock.calls());
    assert_eq!(
        lines(&h).len(),
        lines_before,
        "nothing new in Recent activity: {:?}",
        lines(&h)
    );
    assert_eq!(local_fp(&h, "photos/swan.jpg"), before);
}

/// The other side of the rule: content replaced in the cloud (from the
/// website or another computer) is a new file to Drime, with a new ID,
/// and is still downloaded, also when its size is the same.
#[tokio::test]
async fn a_file_replaced_in_the_cloud_with_the_same_size_is_still_downloaded() {
    let h = drime().await;
    h.write_local("notes.txt", b"version one");
    h.sync().await;
    let id = h.mock.id_of(FS, "notes.txt").unwrap();
    h.put("notes.txt", b"version two");
    assert_ne!(h.mock.id_of(FS, "notes.txt").unwrap(), id, "the mock follows Drime");
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(
        h.read_local("notes.txt").unwrap(),
        b"version two",
        "{:?} {:?} {:?}",
        lines(&h),
        h.item("notes.txt"),
        h.eng.db.ops_for(h.d.id)
    );
    assert!(h.conflict_copies("").is_empty());
}

/// After a restamp, an edit made here uploads as an edit: no conflict
/// copy, and the cloud's version is the edit.
#[tokio::test]
async fn an_edit_after_a_restamp_uploads_without_a_conflict() {
    let h = drime().await;
    h.write_local("notes.txt", b"version one");
    h.sync().await;
    restamp(&h, "notes.txt", 4);
    h.write_local("notes.txt", b"version 2!!");
    h.sync().await;
    assert_eq!(h.remote("notes.txt").unwrap(), b"version 2!!");
    assert!(h.conflict_copies("").is_empty(), "{:?}", h.conflict_copies(""));
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    // And a real conflict is still one: replaced there, edited here.
    h.put("notes.txt", b"from the web");
    h.write_local("notes.txt", b"edited here!");
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("notes.txt").unwrap(), b"from the web");
    assert_eq!(h.conflict_copies("").len(), 1);
}

/// A service that keeps times and has hashes (OneDrive in the trial) is
/// compared as before: a new time with the same hash is no change, new
/// content with the same size and ID is one.
#[tokio::test]
async fn services_with_hashes_are_compared_as_before() {
    let h = harness().await;
    h.write_local("a.txt", b"version one");
    h.sync().await;
    let id = h.mock.id_of(FS, "a.txt").unwrap();
    h.put("a.txt", b"version two");
    assert_eq!(h.mock.id_of(FS, "a.txt").unwrap(), id);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("a.txt").unwrap(), b"version two");
}

/// N7: a file's size is not in its Recent activity line; it is under the
/// entry, for uploads and downloads alike.
#[tokio::test]
async fn sizes_are_in_the_details_of_an_activity_entry_not_in_its_line() {
    let h = harness().await;
    h.write_local("Deck Photos/a.jpg", &picture(28_053));
    h.put("Deck Photos/b.jpg", &picture(5_000));
    h.sync().await;
    h.open("Deck Photos/b.jpg").await;
    let acts = h.eng.db.activity(50).unwrap();
    for (line, size) in [
        ("Uploaded Deck Photos/a.jpg", "Size: 27.40 KB (28,053 bytes)"),
        ("Downloaded Deck Photos/b.jpg", "Size: 4.88 KB (5,000 bytes)"),
    ] {
        let a = acts
            .iter()
            .find(|a| a.message == line)
            .unwrap_or_else(|| panic!("{line}: {:?}", lines(&h)));
        assert_eq!(a.details.as_deref(), Some(size), "{line}");
    }
}

/// Found by CI on PR #18 (and once on PR #17, then unexplained): a file
/// renamed while its first upload was still running ended up in the cloud
/// under both names, the old one in Synclone's Trash: "Uploaded New Text
/// Document.txt", "New Text Document.txt moved to Synclone's trash",
/// "Uploaded renamed 3.txt". Windows reports a rename as a rename only
/// for a file it already knows as a cloud file; until the first upload is
/// done it just reports both names as changed. The engine then found the
/// uploaded file gone (a delete) and a new file (an upload).
///
/// A synced file that is gone, with a file of exactly its size and time
/// new in the same folder, was renamed: one file in the cloud, the same
/// one, under the new name, and nothing in the Trash.
#[tokio::test]
async fn a_rename_reported_only_as_two_changes_is_still_a_rename() {
    for order in [["old", "new"], ["new", "old"]] {
        let h = harness().await;
        h.write_local("docs/New Text Document.txt", b"typed at once");
        h.write_local("docs/other.txt", b"something else");
        h.sync().await;
        let id = h.mock.id_of(FS, "docs/New Text Document.txt").unwrap();
        h.mock.clear_calls();
        std::fs::rename(h.local("docs/New Text Document.txt"), h.local("docs/renamed.txt")).unwrap();
        for which in order {
            let path = if which == "old" {
                "docs/New Text Document.txt"
            } else {
                "docs/renamed.txt"
            };
            h.eng
                .handle_event(ProviderEvent::LocalModified {
                    drive: h.d.id,
                    path: rp(path),
                })
                .unwrap();
        }
        h.eng.run_until_idle(true, 50).await.unwrap();
        h.clock.advance(60_000);
        h.sync().await;

        assert!(
            !h.mock.exists(FS, "docs/New Text Document.txt"),
            "{order:?}: the old name is still in the cloud: {:?}",
            lines(&h)
        );
        assert_eq!(
            h.mock.id_of(FS, "docs/renamed.txt").as_deref(),
            Some(id.as_str()),
            "{order:?}: the same cloud file, renamed: {:?}",
            lines(&h)
        );
        assert!(h.eng.db.trash(None).unwrap().is_empty(), "{order:?}: {:?}", lines(&h));
        assert_eq!(
            h.mock.count("operations/copyfile"),
            0,
            "{order:?}: nothing is uploaded again"
        );
        assert_eq!(h.read_local("docs/renamed.txt").unwrap(), b"typed at once");
        let it = h.item("docs/renamed.txt").unwrap();
        assert!(
            it.local_state == LocalState::Downloaded && !it.dirty && it.synced.is_some(),
            "{it:?}"
        );
        assert!(h.item("docs/New Text Document.txt").is_none());
    }
}

/// The other side: a synced file deleted while a different file appears
/// next to it is a delete and a new file, as before.
#[tokio::test]
async fn a_delete_next_to_a_new_file_is_still_a_delete() {
    let h = harness().await;
    h.write_local("docs/old.txt", b"typed at once");
    h.sync().await;
    std::fs::remove_file(h.local("docs/old.txt")).unwrap();
    // The same size, written later: another file.
    h.clock.advance(5_000);
    h.write_local("docs/new.txt", b"typed later!!");
    for path in ["docs/old.txt", "docs/new.txt"] {
        h.eng
            .handle_event(ProviderEvent::LocalModified {
                drive: h.d.id,
                path: rp(path),
            })
            .unwrap();
    }
    h.eng.run_until_idle(true, 50).await.unwrap();
    let trash: Vec<String> = h
        .eng
        .db
        .trash(None)
        .unwrap()
        .iter()
        .map(|t| t.path.to_string())
        .collect();
    assert_eq!(trash, ["docs/old.txt"], "{:?}", lines(&h));
    assert!(h.mock.exists(FS, "docs/old.txt"), "nothing is deleted in the cloud");
    assert_eq!(h.remote("docs/new.txt").unwrap(), b"typed later!!");
}
