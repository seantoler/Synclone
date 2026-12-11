//! Layer 3: issue #31 and the variants next to it, with ordinary file
//! operations in a real sync root (.NET's File and Directory calls, as
//! Explorer and most programs do them). Real rclone, real engine.
#![cfg(windows)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// Lists a folder from another process, as opening it in Explorer does.
fn names(dir: &Path) -> String {
    ps(&format!(
        "((Get-ChildItem -LiteralPath {} -Force).Name | Sort-Object) -join ','",
        q(dir)
    ))
}

fn pending(h: &H) -> Vec<String> {
    h.eng
        .db
        .ops(None)
        .unwrap()
        .iter()
        .map(|o| format!("{} {} {} tries {}", o.kind, o.path, o.state, o.attempts))
        .collect()
}

/// #31 as found: two new files, the first deleted, the second renamed onto
/// its name and then on, all before anything is uploaded. The file must
/// reach the cloud at its last name and leave no step waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_file_renamed_onto_a_deleted_new_files_name_then_on_is_uploaded() {
    require_cloud_files!();
    let h = harness_with(|_| {}).await;
    std::fs::create_dir_all(h.local("d/e")).unwrap();
    ps(&format!(
        "[IO.File]::WriteAllText({c}, 'first, deleted'); [IO.File]::WriteAllText({f}, 'second, kept'); \
         [IO.File]::Delete({c}); [IO.File]::Move({f}, {c}); [IO.File]::Move({c}, {a})",
        c = q(&h.local("d/c.txt")),
        f = q(&h.local("d/e/f.txt")),
        a = q(&h.local("a.txt")),
    ));
    wait_for("a.txt in the cloud", 60, || {
        h.cloud_file("a.txt").as_deref() == Some(&b"second, kept"[..])
    })
    .await;
    wait_for("no step waiting", 30, || pending(&h).is_empty()).await;
    assert_eq!(h.cloud_file("d/c.txt"), None);
    assert_eq!(std::fs::read(h.local("a.txt")).unwrap(), b"second, kept");
    wait_for("a.txt in sync", 30, || {
        synclone_provider_windows::in_sync(&h.local("a.txt")) == Some(true)
    })
    .await;
}

/// A synced file deleted (in Synclone's Trash), a new file renamed onto its
/// name and then on; then Empty Trash. The cloud keeps the deleted file
/// until the Trash is emptied, and emptying it leaves the renamed file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renamed_onto_a_trashed_name_and_on_then_trash_emptied() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("d")).unwrap();
        std::fs::write(c.join("d").join("c.txt"), b"in the cloud, deleted here").unwrap();
    })
    .await;
    names(&h.local("d"));
    wait_for("placeholder", 30, || h.local("d/c.txt").exists()).await;
    // From another process, as Explorer does (the provider's own deletes are not reported).
    ps(&format!("Remove-Item -LiteralPath {}", q(&h.local("d/c.txt"))));
    wait_for("in Synclone's Trash", 30, || h.eng.trash_list().unwrap().len() == 1).await;
    std::fs::create_dir_all(h.local("d/e")).unwrap();
    ps(&format!(
        "[IO.File]::WriteAllText({f}, 'new here'); [IO.File]::Move({f}, {c}); [IO.File]::Move({c}, {a})",
        c = q(&h.local("d/c.txt")),
        f = q(&h.local("d/e/f.txt")),
        a = q(&h.local("a.txt")),
    ));
    wait_for("a.txt in the cloud", 60, || {
        h.cloud_file("a.txt").as_deref() == Some(&b"new here"[..])
    })
    .await;
    wait_for("no step waiting", 30, || pending(&h).is_empty()).await;
    assert_eq!(
        h.cloud_file("d/c.txt").as_deref(),
        Some(&b"in the cloud, deleted here"[..]),
        "not deleted from the cloud before Empty Trash"
    );
    h.eng.request_empty_trash().unwrap();
    wait_for("emptied", 30, || h.cloud_file("d/c.txt").is_none()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(h.cloud_file("a.txt").as_deref(), Some(&b"new here"[..]));
    assert_eq!(std::fs::read(h.local("a.txt")).unwrap(), b"new here");
}

/// A synced folder deleted (one Trash entry), a new folder renamed onto its
/// name and then on. The deleted folder stays where it was in the cloud
/// (it was moved with the rename before the fix, and its deleted file came
/// back inside the new folder), and Empty Trash deletes only it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_renamed_onto_a_trashed_folders_name_and_on_then_trash_emptied() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("d")).unwrap();
        std::fs::write(c.join("d").join("old.txt"), b"old").unwrap();
    })
    .await;
    names(&h.local("d"));
    wait_for("placeholder", 30, || h.local("d/old.txt").exists()).await;
    ps(&format!("Remove-Item -LiteralPath {} -Recurse", q(&h.local("d"))));
    wait_for("in Synclone's Trash", 30, || h.eng.trash_list().unwrap().len() == 1).await;
    std::fs::create_dir_all(h.local("x")).unwrap();
    ps(&format!(
        "[IO.File]::WriteAllText({n}, 'new'); [IO.Directory]::Move({x}, {d}); [IO.Directory]::Move({d}, {y})",
        n = q(&h.local("x/new.txt")),
        x = q(&h.local("x")),
        d = q(&h.local("d")),
        y = q(&h.local("y")),
    ));
    wait_for("y/new.txt in the cloud", 60, || {
        h.cloud_file("y/new.txt").as_deref() == Some(&b"new"[..])
    })
    .await;
    wait_for("no step waiting", 30, || pending(&h).is_empty()).await;
    assert_eq!(
        h.cloud_file("d/old.txt").as_deref(),
        Some(&b"old"[..]),
        "kept until Empty Trash"
    );
    assert_eq!(
        h.cloud_file("y/old.txt"),
        None,
        "the deleted file is not carried into the new folder"
    );
    assert!(!h.local("y/old.txt").exists());
    h.eng.request_empty_trash().unwrap();
    wait_for("emptied", 30, || h.cloud_file("d/old.txt").is_none()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(h.cloud_file("y/new.txt").as_deref(), Some(&b"new"[..]));
    assert_eq!(std::fs::read(h.local("y/new.txt")).unwrap(), b"new");
}

/// #31 with two synced files, as one quick sequence in Explorer: delete
/// one, rename the other onto its name, then on. Windows reports these
/// (unlike for files never uploaded, which are not placeholders yet), so
/// the rename onto that name met the step the delete left there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_synced_file_renamed_onto_a_just_deleted_synced_name_then_on() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("d").join("e")).unwrap();
        std::fs::write(c.join("d").join("c.txt"), b"deleted here").unwrap();
        std::fs::write(c.join("d").join("e").join("f.txt"), b"renamed twice").unwrap();
    })
    .await;
    names(&h.local("d"));
    names(&h.local("d/e"));
    wait_for("placeholders", 30, || {
        h.local("d/c.txt").exists() && h.local("d/e/f.txt").exists()
    })
    .await;
    ps(&format!(
        "Remove-Item -LiteralPath {c}; [IO.File]::Move({f}, {c}); [IO.File]::Move({c}, {a})",
        c = q(&h.local("d/c.txt")),
        f = q(&h.local("d/e/f.txt")),
        a = q(&h.local("a.txt")),
    ));
    wait_for("a.txt in the cloud", 60, || {
        h.cloud_file("a.txt").as_deref() == Some(&b"renamed twice"[..])
    })
    .await;
    wait_for("no step waiting", 30, || pending(&h).is_empty()).await;
    assert_eq!(h.cloud_file("d/e/f.txt"), None, "renamed in the cloud, not copied");
    assert_eq!(
        h.cloud_file("d/c.txt").as_deref(),
        Some(&b"deleted here"[..]),
        "kept until Empty Trash"
    );
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    h.eng.request_empty_trash().unwrap();
    wait_for("emptied", 30, || h.cloud_file("d/c.txt").is_none()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(h.cloud_file("a.txt").as_deref(), Some(&b"renamed twice"[..]));
    assert!(h.local("a.txt").exists());
}

/// Found by the test above in CI: a file deleted within 300 ms of its
/// folder being opened came back (the folder's second fill-in made it
/// again), and the delete never reached Synclone's Trash.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_deleted_right_after_its_folder_is_opened_stays_deleted() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("d")).unwrap();
        std::fs::write(c.join("d").join("c.txt"), b"deleted at once").unwrap();
        std::fs::write(c.join("d").join("kept.txt"), b"kept").unwrap();
    })
    .await;
    // Opened and deleted in one go, from another process.
    ps(&format!(
        "$n = (Get-ChildItem -LiteralPath {d} -Force).Name; Remove-Item -LiteralPath {c}; $n -join ','",
        d = q(&h.local("d")),
        c = q(&h.local("d/c.txt"))
    ));
    wait_for("in Synclone's Trash", 30, || h.eng.trash_list().unwrap().len() == 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!h.local("d/c.txt").exists(), "the deleted file came back");
    assert!(h.local("d/kept.txt").exists());
    assert_eq!(
        h.cloud_file("d/c.txt").as_deref(),
        Some(&b"deleted at once"[..]),
        "kept in the cloud until Empty Trash"
    );
}
