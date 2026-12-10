//! Layer 3: Remove a drive (D-061) in a real sync root, with real rclone
//! and the real engine. Nothing in the cloud changes; downloaded files go
//! to the Windows Recycle Bin; a file not uploaded blocks it until it is
//! kept in Recovered; the folder goes and the Synclone folder stays; the
//! drive can be added again with the same name.
#![cfg(windows)]

mod common;

use common::*;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// How many Recycle Bin entries came from `path` (Synclone's own reader of
/// the bin, as the other layer 3 tests use; the Shell's view of the bin
/// is not there on CI's runners).
fn in_recycle_bin(path: &std::path::Path) -> usize {
    synclone_provider_windows::recycle_bin::find(path).unwrap().len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_drive_recycles_its_files_and_leaves_the_cloud_alone() {
    require_cloud_files!();
    let marker = "remove".to_string();
    let downloaded = format!("{marker} downloaded.txt");
    let fresh = format!("{marker} new here.txt");
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("f")).unwrap();
        std::fs::write(c.join(format!("{marker} downloaded.txt")), b"downloaded here").unwrap();
        std::fs::write(c.join("f").join("cloud only.txt"), b"only in the cloud").unwrap();
    })
    .await;
    ps(&format!(
        "Get-ChildItem -LiteralPath {} -Recurse -Force | Out-Null",
        q(&h.local(""))
    ));
    wait_for("placeholders", 30, || {
        h.local(&downloaded).exists() && h.local("f/cloud only.txt").exists()
    })
    .await;
    assert_eq!(
        ps(&format!("Get-Content -Raw -LiteralPath {}", q(&h.local(&downloaded)))),
        "downloaded here"
    );
    let cloud_before = h.cloud_snapshot();

    // A new file not uploaded yet (the drive is paused) blocks it.
    h.eng.set_paused(h.d.id, true).unwrap();
    ps(&format!(
        "[IO.File]::WriteAllText({}, 'new here, never uploaded')",
        q(&h.local(&fresh))
    ));
    wait_for("the new file seen", 30, || {
        h.eng
            .remove_preview(h.d.id)
            .unwrap()
            .unsynced
            .iter()
            .any(|p| p.as_str() == fresh)
    })
    .await;
    let e = h.eng.remove_drive(h.d.id, false).await.unwrap_err().to_string();
    assert!(e.contains("not uploaded yet"), "{e}");
    assert!(
        h.local(&fresh).is_file() && h.local(&downloaded).is_file(),
        "refused: nothing changed"
    );

    // Kept in Recovered, then removed.
    let r = h.eng.remove_drive(h.d.id, true).await.unwrap();
    let kept = r.recovered.clone().unwrap().join(&fresh);
    assert_eq!(std::fs::read(&kept).unwrap(), b"new here, never uploaded");
    assert_eq!(r.recycled, 2, "the downloaded file and the new file");
    assert!(!h.local("").exists(), "the drive's folder is gone");
    assert!(h.root.is_dir(), "the Synclone folder stays");
    assert_eq!(in_recycle_bin(&h.local(&downloaded)), 1);
    assert_eq!(in_recycle_bin(&h.local(&fresh)), 1);
    assert_eq!(h.cloud_snapshot(), cloud_before, "the cloud is exactly as it was");
    assert!(h.eng.drives().unwrap().is_empty());

    // Added again with the same name: the same name, and it works.
    let again = h
        .eng
        .connect_remote(&h.d.remote_name, Some(&h.d.display_name))
        .await
        .unwrap();
    assert_eq!(again.display_name, h.d.display_name);
    h.eng.sync_drive_now(again.id).await.unwrap();
    ps(&format!(
        "Get-ChildItem -LiteralPath {} -Recurse -Force | Out-Null",
        q(&h.local(""))
    ));
    wait_for("placeholders again", 30, || h.local("f/cloud only.txt").exists()).await;
    assert_eq!(
        ps(&format!(
            "Get-Content -Raw -LiteralPath {}",
            q(&h.local("f/cloud only.txt"))
        )),
        "only in the cloud"
    );
    assert_eq!(h.cloud_snapshot(), cloud_before);
}
