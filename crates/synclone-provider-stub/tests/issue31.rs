//! Issue #31, found by the nightly property test: a new file renamed onto
//! a name that had a change waiting, then renamed on, was never uploaded.
//! The queue kept the rename onto that name out of every batch (one step
//! per name), the change waiting there waited for the rename away from it,
//! and that rename waited for the first one: nothing ran again. The file
//! stayed on this computer, never in the cloud, with its sync arrows for
//! good. And the variants next to it, with a Synclone Trash entry at the
//! name: a rename onto a trashed name, then Restore or Empty Trash. Rule:
//! nothing leaves the cloud except through an explicit Empty Trash, and an
//! emptied entry never deletes what a later rename put at its name.

mod common;

use common::*;
use synclone_core::*;

fn ev_write(h: &H, p: &str, data: &[u8]) {
    h.write_local(p, data);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

fn ev_delete(h: &H, p: &str) {
    let path = h.local(p);
    if path.is_dir() {
        std::fs::remove_dir_all(&path).unwrap();
    } else if path.is_file() {
        std::fs::remove_file(&path).unwrap();
    } else {
        std::fs::remove_file(format!("{}.sclstub", path.display())).unwrap();
    }
    h.eng
        .handle_event(ProviderEvent::LocalDeleted {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

fn ev_rename(h: &H, from: &str, to: &str) {
    let dst = h.local(to);
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    std::fs::rename(h.local(from), &dst).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp(from),
            to: rp(to),
        })
        .unwrap();
}

async fn settle(h: &H) {
    for _ in 0..4 {
        h.sync().await;
    }
}

fn cloud_files(h: &H) -> Vec<(String, String)> {
    h.mock
        .store(FS)
        .files
        .iter()
        .map(|(k, v)| (k.clone(), String::from_utf8_lossy(&v.data).to_string()))
        .collect()
}

fn pending_steps(h: &H) -> Vec<String> {
    h.eng
        .db
        .ops(None)
        .unwrap()
        .iter()
        .map(|o| format!("{} {} {}", o.kind, o.path, o.state))
        .collect()
}

/// The shrunk case of #31, step by step as a person would do it, before
/// anything is uploaded.
#[tokio::test]
async fn a_new_file_renamed_onto_a_deleted_new_files_name_then_on_is_uploaded() {
    let h = harness().await;
    ev_write(&h, "d/c.txt", b"first, deleted");
    ev_write(&h, "d/e/f.txt", b"second, kept");
    ev_delete(&h, "d/c.txt");
    ev_rename(&h, "d/e/f.txt", "d/c.txt");
    ev_rename(&h, "d/c.txt", "a.txt");
    settle(&h).await;
    assert_eq!(
        h.remote("a.txt").as_deref(),
        Some(&b"second, kept"[..]),
        "uploaded at its last name; steps still waiting: {:?}",
        pending_steps(&h)
    );
    assert_eq!(h.remote("d/c.txt"), None);
    assert_eq!(h.read_local("a.txt").as_deref(), Some(&b"second, kept"[..]));
    assert!(pending_steps(&h).is_empty(), "{:?}", pending_steps(&h));
}

/// A synced file is deleted (a Synclone Trash entry), a new file is renamed
/// onto its name and then on. The cloud keeps the deleted file until the
/// Trash is emptied; emptying it deletes that file and nothing else.
async fn trashed_name_then_rename_onto_it_and_on(h: &H) {
    h.put("d/c.txt", b"in the cloud, deleted here");
    settle(h).await;
    ev_delete(h, "d/c.txt");
    settle(h).await;
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    ev_write(h, "d/e/f.txt", b"new here");
    ev_rename(h, "d/e/f.txt", "d/c.txt");
    ev_rename(h, "d/c.txt", "a.txt");
    settle(h).await;
    assert_eq!(
        h.remote("a.txt").as_deref(),
        Some(&b"new here"[..]),
        "{:?}",
        pending_steps(h)
    );
    assert_eq!(
        h.remote("d/c.txt").as_deref(),
        Some(&b"in the cloud, deleted here"[..]),
        "not deleted from the cloud before Empty Trash"
    );
}

#[tokio::test]
async fn renamed_onto_a_trashed_name_and_on_then_trash_emptied() {
    let h = harness().await;
    trashed_name_then_rename_onto_it_and_on(&h).await;
    h.eng.request_empty_trash().unwrap();
    settle(&h).await;
    assert_eq!(h.remote("d/c.txt"), None, "the emptied entry is deleted from the cloud");
    assert_eq!(h.remote("a.txt").as_deref(), Some(&b"new here"[..]));
    assert_eq!(h.read_local("a.txt").as_deref(), Some(&b"new here"[..]));
    assert!(pending_steps(&h).is_empty(), "{:?}", pending_steps(&h));
}

#[tokio::test]
async fn renamed_onto_a_trashed_name_and_on_then_restored() {
    let h = harness().await;
    trashed_name_then_rename_onto_it_and_on(&h).await;
    h.eng.restore_all().unwrap();
    settle(&h).await;
    assert_eq!(h.remote("d/c.txt").as_deref(), Some(&b"in the cloud, deleted here"[..]));
    assert!(matches!(
        h.status("d/c.txt"),
        LocalStatus::Placeholder | LocalStatus::File(_)
    ));
    assert_eq!(h.remote("a.txt").as_deref(), Some(&b"new here"[..]));
    assert_eq!(h.read_local("a.txt").as_deref(), Some(&b"new here"[..]));
    assert!(h.eng.trash_list().unwrap().is_empty());
}

/// The new file stays at the trashed name. Once the delete has reached
/// Synclone's Trash, a new file there is not the deleted one: both are
/// kept, the new one as a conflict copy, the deleted one back at its name
/// (as for a new file saved there; see the next test). Emptying the Trash
/// afterwards deletes nothing: the entry was closed when the deleted file
/// came back.
#[tokio::test]
async fn renamed_onto_a_trashed_name_and_left_there_keeps_both_and_empty_trash_deletes_nothing() {
    let h = harness().await;
    h.put("d/c.txt", b"in the cloud, deleted here");
    settle(&h).await;
    ev_delete(&h, "d/c.txt");
    settle(&h).await;
    ev_write(&h, "d/e/f.txt", b"new here");
    ev_rename(&h, "d/e/f.txt", "d/c.txt");
    settle(&h).await;
    let deletes = h.mock.count("operations/deletefile") + h.mock.count("operations/purge");
    h.eng.request_empty_trash().unwrap();
    settle(&h).await;
    assert_eq!(
        h.mock.count("operations/deletefile") + h.mock.count("operations/purge"),
        deletes,
        "Empty Trash deleted something; cloud: {:?}",
        cloud_files(&h)
    );
    keeps_both(&h);
}

fn keeps_both(h: &H) {
    let cloud = cloud_files(h);
    assert!(
        cloud.contains(&("d/c.txt".into(), "in the cloud, deleted here".into())),
        "{cloud:?}"
    );
    let copy = cloud
        .iter()
        .find(|(p, c)| p.starts_with("d/c (conflict - ") && c == "new here")
        .unwrap_or_else(|| panic!("the new file is kept as a conflict copy: {cloud:?}"));
    assert_eq!(h.read_local(&copy.0).as_deref(), Some(&b"new here"[..]));
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert!(pending_steps(h).is_empty(), "{:?}", pending_steps(h));
}

/// The same with a folder: a synced folder deleted here (one Trash entry),
/// a new folder renamed onto its name and then on, then Empty Trash.
#[tokio::test]
async fn a_folder_renamed_onto_a_trashed_folders_name_and_on_then_trash_emptied() {
    let h = harness().await;
    h.put("d/old.txt", b"old");
    settle(&h).await;
    ev_delete(&h, "d");
    settle(&h).await;
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    ev_write(&h, "x/new.txt", b"new");
    ev_rename(&h, "x", "d");
    ev_rename(&h, "d", "y");
    settle(&h).await;
    assert_eq!(
        h.remote("y/new.txt").as_deref(),
        Some(&b"new"[..]),
        "{:?}",
        pending_steps(&h)
    );
    assert_eq!(
        h.remote("d/old.txt").as_deref(),
        Some(&b"old"[..]),
        "kept until Empty Trash; cloud: {:?}",
        cloud_files(&h)
    );
    h.eng.request_empty_trash().unwrap();
    settle(&h).await;
    assert_eq!(h.remote("d/old.txt"), None);
    assert_eq!(h.remote("y/new.txt").as_deref(), Some(&b"new"[..]));
    assert_eq!(h.read_local("y/new.txt").as_deref(), Some(&b"new"[..]));
}

/// A folder renamed onto a trashed folder's name and left there: Empty
/// Trash must not purge what is now there.
#[tokio::test]
async fn a_folder_renamed_onto_a_trashed_folders_name_survives_empty_trash() {
    let h = harness().await;
    h.put("d/old.txt", b"old");
    settle(&h).await;
    ev_delete(&h, "d");
    settle(&h).await;
    ev_write(&h, "x/new.txt", b"new");
    ev_rename(&h, "x", "d");
    settle(&h).await;
    h.eng.request_empty_trash().unwrap();
    settle(&h).await;
    assert_eq!(h.read_local("d/new.txt").as_deref(), Some(&b"new"[..]));
    assert_eq!(
        h.remote("d/new.txt").as_deref(),
        Some(&b"new"[..]),
        "Empty Trash never deletes what a later rename put at the name; steps: {:?}",
        pending_steps(&h)
    );
}

/// For comparison with the rename above: a new file saved at a trashed
/// name, after the delete reached Synclone's Trash, is kept the same way.
#[tokio::test]
async fn a_new_file_saved_at_a_trashed_name_keeps_both() {
    let h = harness().await;
    h.put("d/c.txt", b"in the cloud, deleted here");
    settle(&h).await;
    ev_delete(&h, "d/c.txt");
    settle(&h).await;
    ev_write(&h, "d/c.txt", b"new here");
    settle(&h).await;
    keeps_both(&h);
}

/// #31 with two synced files, all within the second before anything runs:
/// delete one, rename the other onto its name, then on. The rename onto
/// that name met the step the delete left there, as in #31.
#[tokio::test]
async fn a_synced_file_renamed_onto_a_just_deleted_synced_name_then_on() {
    let h = harness().await;
    h.put("d/c.txt", b"deleted here");
    h.put("d/e/f.txt", b"renamed twice");
    settle(&h).await;
    ev_delete(&h, "d/c.txt");
    std::fs::rename(h.local("d/e/f.txt.sclstub"), h.local("d/c.txt.sclstub")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("d/e/f.txt"),
            to: rp("d/c.txt"),
        })
        .unwrap();
    std::fs::rename(h.local("d/c.txt.sclstub"), h.local("a.txt.sclstub")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("d/c.txt"),
            to: rp("a.txt"),
        })
        .unwrap();
    settle(&h).await;
    assert!(pending_steps(&h).is_empty(), "{:?}", pending_steps(&h));
    assert_eq!(
        h.remote("a.txt").as_deref(),
        Some(&b"renamed twice"[..]),
        "{:?}",
        cloud_files(&h)
    );
    assert!(h.is_placeholder("a.txt"));
    // The deleted file: in the cloud until Empty Trash, then gone; the
    // renamed one stays.
    let cloud = cloud_files(&h);
    assert!(cloud.iter().any(|(_, c)| c == "deleted here"), "{cloud:?}");
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    h.eng.request_empty_trash().unwrap();
    settle(&h).await;
    let cloud = cloud_files(&h);
    assert!(!cloud.iter().any(|(_, c)| c == "deleted here"), "{cloud:?}");
    assert_eq!(h.remote("a.txt").as_deref(), Some(&b"renamed twice"[..]), "{cloud:?}");
}
