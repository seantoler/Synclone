//! Layer 3: what the round `20261209-211610` left open, as Explorer and
//! the test kit do it. Real sync root, real rclone, real engine.
#![cfg(windows)]

mod common;

use std::time::{Duration, SystemTime};

use common::*;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// 8a, three times in the rounds of 9 and 10 Dec (D-056): two files of
/// the same size and modified time, one in each drive, each moved to the
/// other drive, the second about two seconds after the first (the kit's
/// check 8a does exactly this). The drive the second file left took the
/// file that had come in for its own file under a new name and renamed
/// it in the cloud. Moving to another drive is a copy: both clouds hold
/// both files afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_alike_files_swapped_between_two_drives_stay_in_both_clouds() {
    require_cloud_files!();
    let h = harness_with(|_| {}).await;
    let (other, other_cloud) = h.add_drive("Other").await;
    let body = b"moved from one cloud drive to the other\r\n";
    for gap_ms in [2_200u64, 1_200, 3_000] {
        let dir = format!("c8-{gap_ms}");
        let (mine, theirs) = (format!("{dir}/from Cloud.txt"), format!("{dir}/from Other.txt"));
        std::fs::create_dir_all(h.local(&dir)).unwrap();
        std::fs::create_dir_all(h.local_in(&other, &dir)).unwrap();
        std::fs::write(h.local(&mine), body).unwrap();
        std::fs::write(h.local_in(&other, &theirs), body).unwrap();
        // Written in the same tick of the clock.
        let when = SystemTime::now() - Duration::from_secs(5);
        for p in [h.local(&mine), h.local_in(&other, &theirs)] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        let in_other = |p: &str| std::fs::read(other_cloud.join(p)).ok();
        wait_for("both uploaded", 60, || {
            h.cloud_file(&mine).as_deref() == Some(&body[..])
                && in_other(&theirs).as_deref() == Some(&body[..])
                && synclone_provider_windows::in_sync(&h.local(&mine)) == Some(true)
                && synclone_provider_windows::in_sync(&h.local_in(&other, &theirs)) == Some(true)
        })
        .await;
        // One process, as the kit: .NET's File.Move (MoveFileEx), the
        // second move `gap_ms` after the first.
        ps(&format!(
            "[IO.File]::Move({}, {}); Start-Sleep -Milliseconds {gap_ms}; [IO.File]::Move({}, {})",
            q(&h.local_in(&other, &theirs)),
            q(&h.local(&theirs)),
            q(&h.local(&mine)),
            q(&h.local_in(&other, &mine))
        ));
        wait_for("each arrived in the other cloud", 60, || {
            h.cloud_file(&theirs).as_deref() == Some(&body[..]) && in_other(&mine).as_deref() == Some(&body[..])
        })
        .await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        let log = || {
            h.eng
                .db
                .activity(20)
                .unwrap()
                .into_iter()
                .map(|a| a.message)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            h.cloud_file(&mine).as_deref(),
            Some(&body[..]),
            "gap {gap_ms} ms: {mine} stays in the cloud it was moved out of: {:#?}",
            log()
        );
        assert_eq!(
            in_other(&theirs).as_deref(),
            Some(&body[..]),
            "gap {gap_ms} ms: {theirs} stays in the cloud it was moved out of: {:#?}",
            log()
        );
        let trash = h.eng.trash_list().unwrap();
        assert!(
            trash.is_empty(),
            "gap {gap_ms} ms: nothing went into Synclone's Trash: {trash:#?}\n{:#?}",
            log()
        );
        assert!(
            !log().iter().any(|m| m.starts_with("Renamed ")),
            "gap {gap_ms} ms: nothing was renamed in a cloud: {:#?}",
            log()
        );
    }
}
