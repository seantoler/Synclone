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
