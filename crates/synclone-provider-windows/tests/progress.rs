//! Layer 3: the progress of a large download Windows asks for (D-062). A
//! cloud-only file read by another program is served in 1 MiB steps, each
//! reported to Windows (CfReportProviderProgress, what File Explorer's
//! progress shows), and recorded for the tray: several intermediate
//! figures, never backwards, 100 % at the end.
#![cfg(windows)]

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use synclone_core::engine::progress::{Direction, TransferState};

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// SHA-256 of a file, read by another program with .NET (CI's runners
/// cannot load `Get-FileHash` in powershell.exe).
fn sha256(p: &std::path::Path) -> String {
    ps(&format!(
        "$f = [IO.File]::OpenRead({}); try {{ [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($f)) }} finally {{ $f.Dispose() }}",
        q(p)
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_download_reports_its_progress_to_windows_and_the_tray() {
    require_cloud_files!();
    const SIZE: usize = 96 * 1024 * 1024;
    let h = harness_with(|c| {
        let mut body = vec![0u8; SIZE];
        for (i, b) in body.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        std::fs::write(c.join("large.bin"), &body).unwrap();
    })
    .await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    wait_for("placeholder", 30, || h.local("large.bin").exists()).await;
    // Slow enough to be seen on the way (rclone's own limit).
    h.eng.api.bwlimit("32M").await.unwrap();
    let before = h.prov.progress_reports();

    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sampler = {
        let (stop, seen, eng) = (stop.clone(), seen.clone(), h.eng.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                seen.lock().unwrap().extend(eng.transfers.list());
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    // Read by another program, as opening it would.
    let hash = sha256(&h.local("large.bin"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    stop.store(true, Ordering::Relaxed);
    sampler.join().unwrap();
    h.eng.api.bwlimit("off").await.unwrap();

    let want = sha256(&h.cloud_path("large.bin"));
    assert_eq!(hash, want, "the content");
    // Windows was told at every step: 96 steps of 1 MiB.
    let reports = h.prov.progress_reports() - before;
    assert!(reports >= 96, "{reports} progress reports to Windows");
    // The tray's record: several figures on the way, never backwards, 100 % at the end.
    let seen = seen.lock().unwrap().clone();
    let mine: Vec<_> = seen
        .iter()
        .filter(|t| t.direction == Direction::Download && t.name == "large.bin")
        .collect();
    let mut last = 0;
    for t in &mine {
        assert!(t.done >= last && t.done <= t.total, "{mine:?}");
        last = t.done;
    }
    let mut on_the_way: Vec<u8> = mine
        .iter()
        .filter(|t| t.state == TransferState::Running && t.percent > 0)
        .map(|t| t.percent)
        .collect();
    on_the_way.dedup();
    println!("percent seen on the way: {on_the_way:?}; {reports} reports to Windows");
    assert!(on_the_way.len() >= 3, "intermediate figures: {on_the_way:?}");
    assert!(on_the_way.iter().all(|p| *p < 100));
    let end = mine.last().expect("recorded");
    assert_eq!(
        (end.state, end.percent, end.done),
        (TransferState::Done, 100, SIZE as u64)
    );
    assert!(end.by.is_some(), "who asked is kept: {end:?}");
}
