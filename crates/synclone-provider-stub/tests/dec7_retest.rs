//! T1 of the 7 Dec retest: a same-size edit made in the editor built into
//! Drime's website was never detected.
//!
//! conf-d.txt held "cloud edit here" (15 bytes) and was in sync. The
//! website's editor changed it to "cloud edit HERE" (15 bytes) and saved.
//! The trial's database shows what Synclone was told afterwards: the same
//! file ID (1299175556), the same size, and a new time (10:15:28 PM, where
//! the synced version had 10:07:25 PM). PR #18's rule read "same ID, same
//! size" as "unchanged" (D-046), so the file on the PC stayed as it was,
//! and an edit made here would have been uploaded over the website's.
//!
//! Drime reports nothing that follows a file's content through rclone (no
//! hash, no version; D-047). So a new time on the same ID and size is
//! neither "unchanged" nor "changed" until the content has been looked at.

mod common;

use common::*;
use synclone_core::*;
use synclone_rclone::MockRclone;

const SYNCED: &[u8] = b"cloud edit here";
const EDITED: &[u8] = b"cloud edit HERE";

async fn drime() -> H {
    harness_with(MockRclone::new().like_drime(), None).await
}

fn lines(h: &H) -> Vec<String> {
    h.eng.db.activity(500).unwrap().into_iter().map(|a| a.message).collect()
}

fn local_fp(h: &H, p: &str) -> LocalFingerprint {
    match h.status(p) {
        LocalStatus::File(fp) => fp,
        other => panic!("{p}: {other:?}"),
    }
}

/// conf-d.txt uploaded from here and in sync.
async fn synced_conf_d() -> (H, String) {
    let h = drime().await;
    h.write_local("conf-d.txt", SYNCED);
    h.write_local("other.txt", b"something else");
    h.sync().await;
    assert_eq!(h.remote("conf-d.txt").unwrap(), SYNCED);
    let id = h.mock.id_of(FS, "conf-d.txt").unwrap();
    (h, id)
}

/// What the website's editor does: other bytes, the same number of them,
/// the same file ID, a new time.
fn edit_on_the_website(h: &H, p: &str, data: &[u8], id: &str) {
    assert_eq!(h.remote(p).unwrap().len(), data.len(), "a same-size edit");
    h.mock.edit_in_place(FS, p, data, 8 * 60);
    assert_eq!(h.mock.id_of(FS, p).as_deref(), Some(id), "the editor keeps the ID");
}

/// Uploads to the cloud among the calls the fake cloud saw (a transfer
/// whose destination is the cloud, not a folder on this computer).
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

/// The blocker as seen: the file on the PC still said "cloud edit here"
/// after a Refresh of the drive, and for the rest of the session.
#[tokio::test]
async fn a_same_size_edit_in_drimes_editor_is_downloaded() {
    let (h, id) = synced_conf_d().await;
    edit_on_the_website(&h, "conf-d.txt", EDITED, &id);
    // "Refresh" in the drive's menu: a full check.
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(
        h.read_local("conf-d.txt").unwrap(),
        EDITED,
        "the website's edit is on this computer: {:?}",
        lines(&h)
    );
    assert_eq!(h.remote("conf-d.txt").unwrap(), EDITED, "and still in the cloud");
    assert!(h.conflict_copies("").is_empty(), "{:?}", h.conflict_copies(""));
    assert!(
        lines(&h).iter().any(|m| m.ends_with("Downloaded conf-d.txt")),
        "{:?}",
        lines(&h)
    );
    let it = h.item("conf-d.txt").unwrap();
    assert!(it.local_state == LocalState::Downloaded && !it.dirty, "{it:?}");
    // Nothing more happens on the next checks.
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
}

/// The same through the check of an open folder (every 30 s on Drime),
/// which is how the earlier, different-size edit was noticed in the trial.
#[tokio::test]
async fn the_open_folders_check_notices_a_same_size_edit_too() {
    let h = drime().await;
    h.write_local("docs/conf-d.txt", SYNCED);
    h.sync().await;
    let id = h.mock.id_of(FS, "docs/conf-d.txt").unwrap();
    edit_on_the_website(&h, "docs/conf-d.txt", EDITED, &id);
    h.eng.touch_folder(h.d.id, &rp("docs"));
    h.clock.advance(60_000);
    h.eng.poll_hot(h.d.id).await.unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(h.read_local("docs/conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
}

/// The consequence the owner named: "If I then edit the stale local copy,
/// Synclone would upload it over the website's version with no conflict."
/// Both versions are kept: the website's under the name, this computer's
/// as a conflict copy, uploaded as a new file.
#[tokio::test]
async fn an_edit_here_on_top_of_an_in_place_edit_there_makes_a_conflict_copy() {
    // Before any check of the cloud has run, an edit here: of the same
    // size, then of another size.
    for mine in [&b"local edit made"[..], &b"a longer local edit"[..]] {
        let (h, id) = synced_conf_d().await;
        edit_on_the_website(&h, "conf-d.txt", EDITED, &id);
        let h = &h;
        h.mock.clear_calls();
        h.write_local("conf-d.txt", mine);
        h.eng
            .handle_event(ProviderEvent::LocalModified {
                drive: h.d.id,
                path: rp("conf-d.txt"),
            })
            .unwrap();
        h.eng.run_until_idle(true, 50).await.unwrap();
        h.clock.advance(60_000);
        h.sync().await;

        assert_eq!(
            h.remote("conf-d.txt").unwrap(),
            EDITED,
            "the website's version was overwritten: {:?}",
            lines(h)
        );
        assert!(
            !uploads(h).contains(&"conf-d.txt".to_string()),
            "nothing was ever uploaded over conf-d.txt: {:?}",
            h.mock.calls()
        );
        assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED, "{:?}", lines(h));
        let copies = h.conflict_copies("");
        assert_eq!(copies.len(), 1, "{copies:?}: {:?}", lines(h));
        assert_eq!(h.read_local(&copies[0]).unwrap(), mine, "this computer's version");
        assert_eq!(h.remote(&copies[0]).unwrap(), mine, "uploaded as a new file");
        assert_eq!(h.eng.open_conflicts().unwrap().len(), 1);
    }
}

/// A file that is only in the cloud here: nothing to download, and
/// opening it gives the website's version.
#[tokio::test]
async fn a_cloud_only_file_edited_in_place_opens_with_the_new_content() {
    let h = drime().await;
    h.put("conf-d.txt", SYNCED);
    h.sync().await;
    assert!(h.is_placeholder("conf-d.txt"));
    let id = h.mock.id_of(FS, "conf-d.txt").unwrap();
    edit_on_the_website(&h, "conf-d.txt", EDITED, &id);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(h.is_placeholder("conf-d.txt"), "still only in the cloud");
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
    h.open("conf-d.txt").await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED);
    // Downloaded, freed, edited on the website, opened again.
    h.eng.free(h.d.id, &rp("conf-d.txt"), false).unwrap();
    assert!(h.is_placeholder("conf-d.txt"));
    edit_on_the_website(&h, "conf-d.txt", SYNCED, &id);
    h.clock.advance(60_000);
    h.sync().await;
    h.open("conf-d.txt").await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    assert!(h.conflict_copies("").is_empty());
}

/// Drime moving a file's time by itself (N4) and the website's editor look
/// the same from outside. Told apart by the content: after a restamp
/// nothing changes on this computer, no line appears in Recent activity,
/// and nothing is uploaded; the one transfer is Synclone reading the
/// cloud's copy to compare it.
#[tokio::test]
async fn a_restamp_is_checked_once_and_changes_nothing_here() {
    let (h, id) = synced_conf_d().await;
    let before = local_fp(&h, "conf-d.txt");
    let lines_before = lines(&h);
    let t = h.mock.store(FS).files["conf-d.txt"].mod_time;
    h.mock
        .set_mtime(FS, "conf-d.txt", t.timestamp_nanos_opt().unwrap() + 743_000_000_000);
    assert_eq!(h.mock.id_of(FS, "conf-d.txt").unwrap(), id);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(local_fp(&h, "conf-d.txt"), before, "the local file is untouched");
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    assert_eq!(lines(&h), lines_before, "nothing new in Recent activity");
    assert!(uploads(&h).is_empty(), "{:?}", h.mock.calls());
    assert_eq!(
        h.mock.count("operations/copyfile"),
        1,
        "the cloud's copy is read once, to compare: {:?}",
        h.mock.calls()
    );
    // The new time is now the synced version's: the next checks read nothing.
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
    assert!(h.conflict_copies("").is_empty());
}

/// A restamp and then an edit here, before any check of the cloud ran in
/// between (Drime restamped a picture four seconds after its upload): the
/// cloud's copy is checked against what was synced, found to be it, and
/// the edit uploads as an edit, with no conflict copy.
#[tokio::test]
async fn an_edit_here_after_a_restamp_is_checked_then_uploaded() {
    let (h, _) = synced_conf_d().await;
    let t = h.mock.store(FS).files["conf-d.txt"].mod_time;
    h.mock
        .set_mtime(FS, "conf-d.txt", t.timestamp_nanos_opt().unwrap() + 4_000_000_000);
    h.write_local("conf-d.txt", b"edited here, longer");
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("conf-d.txt"),
        })
        .unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(
        h.remote("conf-d.txt").unwrap(),
        b"edited here, longer",
        "{:?}",
        lines(&h)
    );
    assert!(h.conflict_copies("").is_empty(), "{:?}", h.conflict_copies(""));
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
}

/// A file synced before this version, for which Synclone kept no record of
/// the content it synced: with the file unchanged here, the copy on this
/// computer is that record. With an edit here on top of a new time there,
/// nothing can show that the cloud's copy is still the synced one, so
/// both are kept (never an upload over a copy that was not verified).
#[tokio::test]
async fn files_synced_by_an_older_version_are_verified_or_kept_twice() {
    // Unchanged here, restamped there: verified against the local file.
    let (h, _) = synced_conf_d().await;
    h.eng.db.forget_synced_sums_for_test(h.d.id).unwrap();
    let t = h.mock.store(FS).files["conf-d.txt"].mod_time;
    h.mock
        .set_mtime(FS, "conf-d.txt", t.timestamp_nanos_opt().unwrap() + 60_000_000_000);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    assert!(h.conflict_copies("").is_empty());
    assert!(!lines(&h).iter().any(|m| m.contains("Downloaded")), "{:?}", lines(&h));

    // Unchanged here, edited there: downloaded.
    let (h, id) = synced_conf_d().await;
    h.eng.db.forget_synced_sums_for_test(h.d.id).unwrap();
    edit_on_the_website(&h, "conf-d.txt", EDITED, &id);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED);

    // Edited here, only restamped there, no record: both kept.
    let (h, _) = synced_conf_d().await;
    h.eng.db.forget_synced_sums_for_test(h.d.id).unwrap();
    let t = h.mock.store(FS).files["conf-d.txt"].mod_time;
    h.mock
        .set_mtime(FS, "conf-d.txt", t.timestamp_nanos_opt().unwrap() + 60_000_000_000);
    h.write_local("conf-d.txt", b"edited here");
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.remote("conf-d.txt").unwrap(), SYNCED, "not uploaded over");
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    let copies = h.conflict_copies("");
    assert_eq!(copies.len(), 1, "{:?}", lines(&h));
    assert_eq!(h.read_local(&copies[0]).unwrap(), b"edited here");
}

/// Rule 8 with an in-place edit: a file deleted here and then edited on
/// the website is not deleted from the cloud when the Trash is emptied; it
/// comes back. One that Drime only restamped is deleted as asked.
#[tokio::test]
async fn emptying_the_trash_never_deletes_a_file_edited_in_place_meanwhile() {
    for edited in [true, false] {
        let (h, id) = synced_conf_d().await;
        std::fs::remove_file(h.local("conf-d.txt")).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp("conf-d.txt"),
            })
            .unwrap();
        h.eng.run_until_idle(true, 50).await.unwrap();
        assert_eq!(h.eng.trash_list().unwrap().len(), 1, "{:?}", lines(&h));
        if edited {
            edit_on_the_website(&h, "conf-d.txt", EDITED, &id);
        } else {
            let t = h.mock.store(FS).files["conf-d.txt"].mod_time;
            h.mock
                .set_mtime(FS, "conf-d.txt", t.timestamp_nanos_opt().unwrap() + 60_000_000_000);
        }
        let entry = h.eng.trash_list().unwrap().pop();
        if let Some(t) = entry {
            h.eng.empty_trash_entry(t.id).await.unwrap();
        }
        if edited {
            assert_eq!(
                h.remote("conf-d.txt").as_deref(),
                Some(EDITED),
                "deleted from the cloud although it changed there: {:?}",
                lines(&h)
            );
            assert!(h.eng.trash_list().unwrap().is_empty(), "restored, not waiting");
        } else {
            assert!(h.remote("conf-d.txt").is_none(), "{:?}", lines(&h));
        }
    }
}

// ------------------------------------------------------------------
// T2 and T3: the Trash
// ------------------------------------------------------------------

/// T3: Recent activity said "moved to Synclone's trash", "moved the local
/// copy to the trash" (meaning Windows' Recycle Bin) and "Restored n4b.jpg
/// from the Recycle Bin". One name for each, every time: Synclone's Trash,
/// and the Windows Recycle Bin.
#[tokio::test]
async fn each_trash_is_called_by_one_name() {
    let h = harness().await;
    h.put("mine.txt", b"deleted here");
    h.put("theirs.txt", b"deleted in the cloud");
    h.sync().await;
    h.open("theirs.txt").await;
    h.open("mine.txt").await;
    let (trash, bin) = (synclone_core::trash_name(), synclone_core::system_bin_name());
    assert_eq!(trash, "Synclone's Trash");
    #[cfg(windows)]
    assert_eq!(bin, "the Windows Recycle Bin");

    // Deleted here: into Synclone's Trash.
    std::fs::remove_file(h.local("mine.txt")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalDeleted {
            drive: h.d.id,
            path: rp("mine.txt"),
        })
        .unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    // Deleted in the cloud, with a downloaded copy here: that copy goes to
    // the system's bin.
    h.mock.remove(FS, "theirs.txt");
    h.sync().await;
    assert_eq!(h.recycled(), vec![b"deleted in the cloud".to_vec()]);
    // Emptied: deleted from the cloud.
    let id = h.eng.trash_list().unwrap()[0].id;
    h.eng.empty_trash_entry(id).await.unwrap();

    let all = lines(&h);
    for want in [
        format!("mine.txt moved to {trash} (still in the cloud until you empty {trash})"),
        format!("theirs.txt was deleted in the cloud; moved the local copy to {bin}"),
        format!("Deleted mine.txt from the cloud (emptied from {trash})"),
    ] {
        assert!(all.contains(&want), "missing {want:?} in {all:?}");
    }
    for l in &all {
        let rest = l.replace(&trash, "").replace(bin, "");
        let low = rest.to_lowercase();
        assert!(
            !low.contains("trash") && !low.contains("recycle bin"),
            "another name for a trash in {l:?}"
        );
    }
}

/// T2: "Delete selected from the cloud" deletes the chosen entries and
/// only those; the rest wait in Synclone's Trash, still in the cloud.
#[tokio::test]
async fn deleting_selected_entries_from_the_cloud_leaves_the_rest() {
    let h = harness().await;
    for n in ["a.txt", "b.txt", "c.txt"] {
        h.put(n, n.as_bytes());
    }
    h.sync().await;
    for n in ["a.txt", "b.txt", "c.txt"] {
        h.open(n).await;
        std::fs::remove_file(h.local(n)).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp(n),
            })
            .unwrap();
    }
    h.eng.run_until_idle(true, 50).await.unwrap();
    let list = h.eng.trash_list().unwrap();
    assert_eq!(list.len(), 3);
    let id = |n: &str| list.iter().find(|t| t.path.as_str() == n).unwrap().id;

    let asked = h.eng.request_empty_trash_of(Some(&[id("b.txt")])).unwrap();
    assert_eq!(
        (asked.count, asked.total_size),
        (1, 5),
        "the question counts the selection"
    );
    h.eng.run_until_idle(false, 50).await.unwrap();
    assert!(h.remote("b.txt").is_none(), "deleted from the cloud");
    assert!(h.remote("a.txt").is_some() && h.remote("c.txt").is_some());
    let left: Vec<String> = h.eng.trash_list().unwrap().iter().map(|t| t.path.to_string()).collect();
    assert_eq!(left, ["a.txt", "c.txt"]);

    // Nothing selected is not everything; an entry that left the Trash is
    // not reached by its old ID, and then nothing at all is deleted.
    assert!(h.eng.request_empty_trash_of(Some(&[])).is_err());
    h.eng.restore_trash(id("a.txt"), None).unwrap();
    assert!(h.eng.request_empty_trash_of(Some(&[id("a.txt"), id("c.txt")])).is_err());
    h.eng.run_until_idle(false, 50).await.unwrap();
    assert!(h.remote("a.txt").is_some() && h.remote("c.txt").is_some());
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
}
