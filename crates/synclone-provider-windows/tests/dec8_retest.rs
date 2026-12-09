//! Layer 3 for what the 8 Dec retest found (D-051) and Explorer shows: a
//! folder deleted in the cloud stayed in the Synclone folder, "shown as
//! downloaded" (B3). Real sync root, real rclone, real engine.
//!
//! What cannot be made here: OneDrive's answer about a path in a deleted
//! folder (an error, where rclone's local folder says "not there"), and a
//! cloud slow enough for a conflict copy to be looked at during its own
//! upload (B1). Both are in the engine's tests against the fake cloud
//! (`synclone-provider-stub/tests/dec8_retest.rs`).
#![cfg(windows)]

mod common;

use std::path::Path;

use common::*;
use synclone_core::LocalState;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// What a folder listing shows, as `dir` does.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn read(p: &Path) -> String {
    ps(&format!("[IO.File]::ReadAllText({})", q(p))).trim().to_string()
}

/// The kit's run folder: folders inside folders, files downloaded in them.
/// Deleted in the cloud, all of it goes from the Synclone folder; the
/// drive ends idle with nothing needing attention, and nothing is made
/// again in the cloud.
///
/// This test passes on the build of the retest as well: there, Windows'
/// own notices about the files being removed set off the looks at the
/// subfolders that the engine did not queue itself (the engine's tests
/// show the gap without them). It did catch the first form of the D-051
/// change: a subfolder that came from the cloud was not waited for, and
/// the folder above it was made again in the cloud and kept here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_tree_deleted_in_the_cloud_goes_from_the_synclone_folder() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("run/c4/deep")).unwrap();
        std::fs::create_dir_all(c.join("run/c1")).unwrap();
        std::fs::write(c.join("run/c1/a.txt"), b"file a").unwrap();
        std::fs::write(c.join("run/c4/both changed.txt"), b"cloud version").unwrap();
        std::fs::write(c.join("run/c4/deep/leaf.txt"), b"leaf").unwrap();
        std::fs::write(c.join("run/top.txt"), b"top").unwrap();
        std::fs::write(c.join("stays.txt"), b"stays").unwrap();
    })
    .await;
    // Browsed and opened, as the kit's files were: downloaded copies.
    for dir in ["", "run", "run/c1", "run/c4", "run/c4/deep"] {
        names(&h.local(dir));
    }
    let files = [
        "run/c1/a.txt",
        "run/c4/both changed.txt",
        "run/c4/deep/leaf.txt",
        "run/top.txt",
    ];
    for f in files {
        assert!(!read(&h.local(f)).is_empty(), "{f} opens");
    }
    wait_for("the files are downloaded copies", 20, || {
        files
            .iter()
            .all(|f| h.item(f).map(|i| i.local_state) == Some(LocalState::Downloaded))
    })
    .await;

    // Deleted in the cloud, the whole folder at once.
    std::fs::remove_dir_all(h.cloud_path("run")).unwrap();
    h.poll().await;

    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while h.local("run").exists() || !h.eng.db.ops(None).unwrap().is_empty() {
        if std::time::Instant::now() > until {
            panic!(
                "timed out waiting for: the folder deleted in the cloud to go from the Synclone folder
still here: {:?} / c4: {:?}
in the cloud again: {:?}
known: {:?}
steps: {:#?}
Recent activity: {:#?}",
                names(&h.local("run")),
                names(&h.local("run/c4")),
                h.cloud_path("run")
                    .exists()
                    .then(|| (names(&h.cloud_path("run")), names(&h.cloud_path("run/c4")))),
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
                h.eng.db.ops(None).unwrap(),
                h.eng
                    .db
                    .activity(30)
                    .unwrap()
                    .into_iter()
                    .map(|a| a.message)
                    .collect::<Vec<_>>()
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert_eq!(
        names(&h.local("")),
        vec!["stays.txt".to_string()],
        "what Explorer lists"
    );
    assert!(
        !h.cloud_path("run").exists(),
        "the folder was made again in the cloud: {:?}",
        names(&h.cloud_path("run"))
    );
    assert!(h.item("run").is_none() && h.item("run/c4").is_none());
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert!(h.eng.trash_list().unwrap().is_empty(), "nothing in Synclone's Trash");
    assert_eq!(read(&h.local("stays.txt")), "stays");
    assert_eq!(h.cloud_file("stays.txt").unwrap(), b"stays");
}

// ----- What pull request #24 left without a test of its own (10 Dec) -----

/// Deleted in the cloud, a folder's downloaded files really are in the
/// Windows Recycle Bin, with their content, restorable from there; its
/// cloud-only entries are simply removed (there is nothing of them to
/// keep) and are not in the bin; nothing is in Synclone's Trash; and no
/// folder is made again in the cloud.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_of_a_deleted_folder_are_in_the_recycle_bin_and_cloud_only_entries_are_just_removed() {
    use synclone_provider_windows::recycle_bin;
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("run/sub/deeper")).unwrap();
        std::fs::write(c.join("run/downloaded.txt"), b"downloaded one").unwrap();
        std::fs::write(c.join("run/sub/downloaded too.txt"), b"downloaded two").unwrap();
        std::fs::write(c.join("run/cloud only.txt"), b"never opened").unwrap();
        std::fs::write(c.join("run/sub/deeper/cloud only too.txt"), b"never opened either").unwrap();
        std::fs::write(c.join("stays.txt"), b"stays").unwrap();
    })
    .await;
    // The whole cloud is known before anything is browsed (the service
    // checks it by itself; this harness checks when asked).
    h.poll().await;
    for dir in ["", "run", "run/sub", "run/sub/deeper"] {
        names(&h.local(dir));
    }
    let downloaded = ["run/downloaded.txt", "run/sub/downloaded too.txt"];
    let cloud_only = ["run/cloud only.txt", "run/sub/deeper/cloud only too.txt"];
    for f in downloaded {
        assert!(!read(&h.local(f)).is_empty(), "{f} opens");
    }
    let ready = || {
        downloaded
            .iter()
            .all(|f| h.item(f).map(|i| i.local_state) == Some(LocalState::Downloaded))
            && cloud_only
                .iter()
                .all(|f| h.item(f).is_some() && synclone_provider_windows::is_dehydrated(&h.local(f)))
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !ready() {
        // Browsed, as in Explorer: a folder shows what is in it once it
        // is itself there.
        for dir in ["run", "run/sub", "run/sub/deeper"] {
            names(&h.local(dir));
        }
        // (Rust's own listing does not make Windows fill a folder nothing
        // was opened in; this one does, as Explorer's does.)
        ps(&format!(
            "Get-ChildItem -Force -LiteralPath {} | Out-Null",
            q(&h.local("run/sub/deeper"))
        ));
        assert!(
            std::time::Instant::now() < until,
            "not two downloaded and two cloud-only: sub {:?}, deeper {:?} (known: {:?}) {:?}",
            names(&h.local("run/sub")),
            names(&h.local("run/sub/deeper")),
            h.item("run/sub/deeper").map(|i| (i.local_state, i.remote.is_some())),
            downloaded
                .iter()
                .chain(cloud_only.iter())
                .map(|f| format!(
                    "{f}: {:?}, on disk without content: {}",
                    h.item(f).map(|i| i.local_state),
                    synclone_provider_windows::is_dehydrated(&h.local(f))
                ))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    for f in cloud_only {
        let it = h.item(f).unwrap();
        assert!(
            it.synced.is_none() || it.local_state != LocalState::Downloaded,
            "{f}: {it:?}"
        );
    }

    std::fs::remove_dir_all(h.cloud_path("run")).unwrap();
    h.poll().await;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while h.local("run").exists() || !h.eng.db.ops(None).unwrap().is_empty() {
        assert!(
            std::time::Instant::now() < until,
            "the folder did not go: here {:?} / sub {:?}; in the cloud again: {}; steps {:#?}; {:#?}",
            names(&h.local("run")),
            names(&h.local("run/sub")),
            h.cloud_path("run").exists(),
            h.eng.db.ops(None).unwrap(),
            h.eng
                .db
                .activity(30)
                .unwrap()
                .into_iter()
                .map(|a| a.message)
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    assert!(!h.cloud_path("run").exists(), "made again in the cloud");

    // The Recycle Bin itself.
    for (f, content) in [(downloaded[0], "downloaded one"), (downloaded[1], "downloaded two")] {
        let found = recycle_bin::find(&h.local(f)).unwrap();
        assert_eq!(found.len(), 1, "{f} is in the Windows Recycle Bin once");
        assert_eq!(
            std::fs::read_to_string(&found[0].content).unwrap(),
            content,
            "{f}: the bin holds its content"
        );
    }
    for f in cloud_only {
        assert!(
            recycle_bin::find(&h.local(f)).unwrap().is_empty(),
            "{f} was never on this computer and is not in the bin"
        );
    }
    let in_bin: Vec<_> = recycle_bin::entries_under(&h.local("run"))
        .unwrap()
        .into_iter()
        .map(|e| e.original)
        .collect();
    assert_eq!(in_bin.len(), 2, "nothing else of the folder is in the bin: {in_bin:?}");
    assert!(h.eng.trash_list().unwrap().is_empty(), "nothing in Synclone's Trash");
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert_eq!(read(&h.local("stays.txt")), "stays");
}

/// A file made in the folder on this computer and never uploaded: the
/// folder is deleted in the cloud before Synclone has sent it. The file
/// stays where it is and is uploaded; the rest of the folder goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_file_in_a_folder_deleted_in_the_cloud_stays_and_is_uploaded() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("run/sub")).unwrap();
        std::fs::write(c.join("run/old.txt"), b"old").unwrap();
        std::fs::write(c.join("run/sub/older.txt"), b"older").unwrap();
    })
    .await;
    for dir in ["", "run", "run/sub"] {
        names(&h.local(dir));
    }
    assert!(!read(&h.local("run/old.txt")).is_empty());
    wait_for("old.txt downloaded", 20, || {
        h.item("run/old.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;

    // Paused, so the new file cannot be uploaded before the cloud's
    // delete is there: it is never uploaded into the old folder.
    h.eng.set_paused(h.d.id, true).unwrap();
    std::fs::write(h.local("run/sub/new here.txt"), b"made here").unwrap();
    std::fs::remove_dir_all(h.cloud_path("run")).unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert!(h.cloud_file("run/sub/new here.txt").is_none(), "held back while paused");
    h.eng.set_paused(h.d.id, false).unwrap();
    h.poll().await;

    wait_for("the new file uploaded and the rest gone", 40, || {
        h.cloud_file("run/sub/new here.txt").as_deref() == Some(&b"made here"[..])
            && !h.local("run/old.txt").exists()
            && !h.local("run/sub/older.txt").exists()
            && h.eng.db.ops(None).unwrap().is_empty()
    })
    .await;
    assert_eq!(read(&h.local("run/sub/new here.txt")), "made here");
    assert_eq!(names(&h.cloud_path("run")), vec!["sub".to_string()]);
    assert_eq!(names(&h.cloud_path("run/sub")), vec!["new here.txt".to_string()]);
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert!(h.eng.trash_list().unwrap().is_empty());
}
