//! Layer 3: progressive hydration (D-067). A program reading a cloud-only
//! file gets its first bytes long before the whole file is here, and the
//! copy engine File Explorer uses moves during the download. The safety
//! rules: the last bytes of a file are never handed over before the whole
//! content has matched the cloud's hash; a download that fails or is
//! cancelled partway leaves a cloud-only file, not a half one; and a
//! registration made by an earlier version is changed in place, with
//! nothing deleted, downloaded or uploaded.
#![cfg(windows)]

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::*;
use synclone_core::engine::progress::{Direction, TransferState};
use synclone_core::Provider as _;
use synclone_provider_windows::{attributes, is_dehydrated, Hydration, WindowsProvider, WindowsProviderConfig};

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

const SIZE: usize = 96 * 1024 * 1024;

fn body(seed: u8) -> Vec<u8> {
    let mut b = vec![0u8; SIZE];
    for (i, x) in b.iter_mut().enumerate() {
        *x = ((i % 251) as u8).wrapping_add(seed);
    }
    b
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

/// Run PowerShell in another process; its output and whether it succeeded
/// (a reader that fails is part of some tests).
fn ps_may_fail(script: &str) -> (bool, String) {
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("powershell runs");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success() && out.stderr.is_empty(), text.trim().to_string())
}

/// Bytes of the file's content that are on this PC (0: cloud-only).
/// Opened without recall and without reading: measuring never downloads.
fn on_disk(p: &Path) -> i64 {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL
    std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .custom_flags(0x0200_0000 | 0x0010_0000)
        .open(p)
        .ok()
        .and_then(|f| cloud_filter::placeholder::Placeholder::from(f).info().ok().flatten())
        .map(|i| i.on_disk_data_size())
        .unwrap_or(-1)
}

/// A harness with one 96 MiB file in the cloud, its placeholder listed,
/// and rclone held to 24 MB/s, so a download takes about four seconds.
async fn slow_large(tweak: impl FnOnce(&mut WindowsProviderConfig)) -> H {
    let h = harness_cfg(|c| std::fs::write(c.join("large.bin"), body(0)).unwrap(), tweak).await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    wait_for("placeholder", 30, || h.local("large.bin").exists()).await;
    h.eng.api.bwlimit("24M").await.unwrap();
    h
}

/// Watch the tray's record of the download: when it started, and when it
/// reached all its bytes (ms since 1970).
/// When the download started and when it had all its bytes.
type Span = (Option<u64>, Option<u64>);

fn watch_download(h: &H) -> (Arc<AtomicBool>, std::thread::JoinHandle<Span>) {
    let stop = Arc::new(AtomicBool::new(false));
    let (s, eng) = (stop.clone(), h.eng.clone());
    let t = std::thread::spawn(move || {
        let (mut started, mut complete) = (None, None);
        while !s.load(Ordering::Relaxed) {
            for t in eng.transfers.list() {
                if t.direction == Direction::Download && t.name == "large.bin" {
                    started.get_or_insert(now_ms());
                    if t.done >= t.total && t.total > 0 || t.state == TransferState::Done {
                        complete.get_or_insert(now_ms());
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        (started, complete)
    });
    (stop, t)
}

/// Copy `from` to `to` with CopyFileEx, the copy engine File Explorer's
/// copy dialog shows, from another process. Returns whether it succeeded
/// and every progress call: (ms since 1970, bytes copied). With
/// `cancel_after`, the copy is cancelled once that many bytes are copied.
fn copy_engine(from: &Path, to: &Path, cancel_after: Option<u64>) -> (bool, Vec<(u64, u64)>) {
    let (_, out) = ps_may_fail(&format!(
        r#"Add-Type @"
using System; using System.Runtime.InteropServices; using System.Collections.Generic;
public static class SyncloneCopy {{
  public delegate uint Progress(long total, long done, long sTotal, long sDone, uint n, uint reason, IntPtr a, IntPtr b, IntPtr d);
  [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern bool CopyFileEx(string from, string to, Progress p, IntPtr d, IntPtr cancel, uint flags);
  public static List<string> Seen = new List<string>();
  public static bool Run(string from, string to, long cancelAfter) {{
    Progress p = (t, done, st, sd, n, r, a, b, d) => {{
      Seen.Add(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + " " + done);
      return (cancelAfter > 0 && done >= cancelAfter) ? 1u : 0u;
    }};
    bool ok = CopyFileEx(from, to, p, IntPtr.Zero, IntPtr.Zero, 0); GC.KeepAlive(p); return ok;
  }}
}}
"@
$ok = [SyncloneCopy]::Run({}, {}, {})
"ok $ok"
[SyncloneCopy]::Seen"#,
        q(from),
        q(to),
        cancel_after.unwrap_or(0)
    ));
    let ok = out.lines().any(|l| l.trim() == "ok True");
    let seen = out
        .lines()
        .filter_map(|l| {
            let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 2).then(|| (v[0], v[1]))
        })
        .collect();
    (ok, seen)
}

/// What is on this PC of `p` once things settle: `None` while part of it.
async fn settles_whole_or_cloud_only(p: &Path, secs: u64) -> i64 {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let d = on_disk(p);
        if d == 0 || (d == SIZE as i64 && !is_dehydrated(p)) {
            return d;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{} left part downloaded: {d} of {SIZE} bytes on this PC",
            p.display()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The first bytes reach the copy engine long before the whole file is
/// here. (A program opening the file the ordinary way waits in the open
/// itself until all of it is here, on this PC as before: the open, not the
/// read, takes the time; see D-067.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_gets_its_first_bytes_long_before_the_whole_file_is_down() {
    require_cloud_files!();
    let h = slow_large(|_| {}).await;
    assert_eq!(
        WindowsProvider::hydration_of(&h.account).unwrap(),
        Hydration::Progressive
    );
    let begun = now_ms();
    let (ok, seen) = copy_engine(&h.local("large.bin"), &h.base.join("copied.bin"), None);
    let ended = now_ms();
    h.eng.api.bwlimit("off").await.unwrap();
    assert!(ok, "the copy failed: {seen:?}");
    let first = seen
        .iter()
        .find(|(_, d)| *d > 0)
        .map(|(t, _)| t - begun)
        .expect("bytes copied");
    let all = ended - begun;
    println!("first bytes copied after {first} ms, the whole copy took {all} ms");
    assert!(all >= 2_000, "the download was too quick to tell ({all} ms)");
    assert!(
        first * 4 < all,
        "the first bytes came after {first} ms of {all} ms: the reader waited for the whole file"
    );
    assert_eq!(
        std::fs::read(h.base.join("copied.bin")).unwrap(),
        body(0),
        "the content"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_engine_moves_during_the_download_before_synclone_reaches_100() {
    require_cloud_files!();
    let h = slow_large(|_| {}).await;
    let dest = h.base.join("copied.bin");
    let (stop, watcher) = watch_download(&h);
    let (ok, seen) = copy_engine(&h.local("large.bin"), &dest, None);
    stop.store(true, Ordering::Relaxed);
    let (started, complete) = watcher.join().unwrap();
    h.eng.api.bwlimit("off").await.unwrap();
    assert!(ok, "the copy failed");
    let (started, complete) = (
        started.expect("download recorded"),
        complete.expect("download completed"),
    );
    let span = complete.saturating_sub(started);
    // Readings strictly between nothing and everything, in the first four
    // fifths of the download: not the last seconds.
    let early: Vec<_> = seen
        .iter()
        .filter(|(t, done)| *done > 0 && (*done as usize) < SIZE && *t < started + span * 4 / 5)
        .collect();
    println!(
        "download {span} ms; copy progress {} calls, {} in its first four fifths",
        seen.len(),
        early.len()
    );
    assert!(span >= 2_000, "the download was too quick to tell ({span} ms)");
    assert!(
        early.len() >= 3,
        "the copy did not move during the download: {} readings between 0 and all before {} ms of {span} ms ({:?})",
        early.len(),
        span * 4 / 5,
        seen.iter()
            .map(|(t, d)| (t.saturating_sub(started), *d))
            .collect::<Vec<_>>()
    );
    for w in early.windows(2) {
        assert!(w[1].1 >= w[0].1, "the copy went backwards");
    }
    assert_eq!(std::fs::read(&dest).unwrap(), body(0), "the copy's content");
    // One download, not one per read.
    assert_eq!(
        h.eng
            .transfers
            .list()
            .iter()
            .filter(|t| t.direction == Direction::Download && t.name == "large.bin")
            .count(),
        1,
        "{:?}",
        h.eng.transfers.list()
    );
}

/// The cloud's file is saved again while it downloads: what arrives is
/// part one version, part the other. The reader never gets the whole of
/// that, and no part of it stays on this PC.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn content_that_does_not_match_the_cloud_is_never_handed_over_whole() {
    require_cloud_files!();
    let h = slow_large(|_| {}).await;
    let p = h.local("large.bin");
    let dest = h.base.join("copied.bin");
    let cloud = h.cloud_path("large.bin");
    let changer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1200));
        // Same size, other content, written in place.
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(&cloud).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f.write_all(&body(7)).unwrap();
    });
    let (ok, _) = copy_engine(&p, &dest, None);
    changer.join().unwrap();
    if ok {
        let got = std::fs::read(&dest).unwrap();
        assert!(
            got == body(7),
            "the copy succeeded with content that is not the cloud's"
        );
    }
    // Never part of it: cloud-only, or whole and the cloud's.
    let d = settles_whole_or_cloud_only(&p, 30).await;
    h.eng.api.bwlimit("off").await.unwrap();
    println!("copy succeeded: {ok}; on this PC afterwards: {d} bytes");
    if d != 0 {
        assert_eq!(std::fs::read(&p).unwrap(), body(7));
    }
    // Read again: refused ("not in sync with the cloud") until the engine
    // has looked at the cloud's file again, then the new content, whole.
    // Every read that succeeds is the cloud's new content.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        match std::fs::read(&p) {
            Ok(got) => {
                assert!(got == body(7), "read again: not the cloud's content");
                break;
            }
            Err(e) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "still refused a minute after the cloud changed: {e}"
                );
                println!("read again: refused for now ({e})");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_cancelled_partway_leaves_a_cloud_only_file() {
    require_cloud_files!();
    let h = slow_large(|_| {}).await;
    let p = h.local("large.bin");
    let (ok, seen) = copy_engine(&p, &h.base.join("copied.bin"), Some(16 << 20));
    assert!(!ok, "the copy was cancelled");
    assert!(seen.iter().any(|(_, d)| *d >= 16 << 20), "{seen:?}");
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while on_disk(&p) != 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "{} of {SIZE} bytes stay on this PC after the cancel",
            on_disk(&p)
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(is_dehydrated(&p));
    h.eng.api.bwlimit("off").await.unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), body(0), "read again, whole");
}

/// Synclone stops in the middle of a download (a crash, a power cut): at
/// the next start the part downloaded is dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_a_crash_ended_partway_is_dropped_at_the_next_start() {
    require_cloud_files!();
    let mut h = slow_large(|_| {}).await;
    let p = h.local("large.bin");
    let (from, to) = (p.clone(), h.base.join("copied.bin"));
    let copy = std::thread::spawn(move || copy_engine(&from, &to, None));
    wait_for("some bytes here", 30, || on_disk(&p) >= 8 << 20).await;
    // The process goes: nothing more is served, nothing is cleaned up.
    let db = h.eng.db.clone();
    h.prov.stop_as_if_crashed();
    h.stop();
    let (ok, _) = copy.join().unwrap();
    assert!(!ok, "the copy cannot finish without Synclone");
    let left = on_disk(&p);
    println!("left by the stop: {left} bytes");
    assert!(left > 0, "the stop left part of it, as a crash would");
    let mut cfg = WindowsProviderConfig::new(&h.root);
    cfg.account = h.account.clone();
    let prov = WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    assert_eq!(on_disk(&p), 0, "dropped at start ({left} bytes were left)");
    assert!(is_dehydrated(&p));
    h.eng.api.bwlimit("off").await.unwrap();
    prov.disconnect();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_registration_an_earlier_version_made_is_changed_in_place() {
    require_cloud_files!();
    // Registered as 0.1.0-alpha.2 did, with three kinds of file.
    let mut h = harness_cfg(
        |c| {
            std::fs::create_dir_all(c.join("docs")).unwrap();
            std::fs::write(c.join("docs/cloud only.txt"), b"in the cloud").unwrap();
            std::fs::write(c.join("docs/opened.txt"), b"opened once").unwrap();
            std::fs::write(c.join("docs/kept.txt"), b"always kept").unwrap();
        },
        |cfg| cfg.hydration = Hydration::Full,
    )
    .await;
    assert_eq!(WindowsProvider::hydration_of(&h.account).unwrap(), Hydration::Full);
    ps(&format!(
        "Get-ChildItem -LiteralPath {} | Out-Null",
        q(&h.local("docs"))
    ));
    wait_for("placeholders", 30, || h.local("docs/kept.txt").exists()).await;
    assert_eq!(std::fs::read(h.local("docs/opened.txt")).unwrap(), b"opened once");
    ps(&format!("attrib +P {}", q(&h.local("docs/kept.txt"))));
    wait_for("kept downloaded", 30, || !is_dehydrated(&h.local("docs/kept.txt"))).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let files = ["docs/cloud only.txt", "docs/opened.txt", "docs/kept.txt"];
    let before: Vec<_> = files
        .iter()
        .map(|f| {
            let p = h.local(f);
            (attributes(&p).map(|a| a.0), on_disk(&p))
        })
        .collect();
    let cloud = h.cloud_snapshot();
    let db = h.eng.db.clone();
    h.stop();

    // The new version starts on the same folder.
    let mut cfg = WindowsProviderConfig::new(&h.root);
    cfg.account = h.account.clone();
    cfg.hydration = Hydration::Progressive;
    let p = WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    let mut events = p.take_events().unwrap();
    assert_eq!(
        WindowsProvider::hydration_of(&h.account).unwrap(),
        Hydration::Progressive,
        "the registration was changed in place"
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        seen.push(format!("{e:?}"));
    }
    assert!(seen.is_empty(), "the new start told the engine of changes: {seen:?}");
    let after: Vec<_> = files
        .iter()
        .map(|f| {
            let q = h.local(f);
            (attributes(&q).map(|a| a.0), on_disk(&q))
        })
        .collect();
    assert_eq!(
        before, after,
        "every file is as it was, placeholders and downloads alike"
    );
    assert_eq!(h.cloud_snapshot(), cloud, "nothing in the cloud changed");
    assert_eq!(p.progress_reports(), 0, "nothing was downloaded");
    assert_eq!(std::fs::read(h.local("docs/kept.txt")).unwrap(), b"always kept");
    // A cloud-only file is still served, now under the new registration.
    assert_eq!(std::fs::read(h.local("docs/cloud only.txt")).unwrap(), b"in the cloud");
    p.disconnect();
}

/// The engine's own downloads (Always keep, an update from the cloud) are
/// staged and checked before they fill the placeholder; under the new
/// registration they still do, whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn always_keep_and_free_up_space_work_as_before() {
    require_cloud_files!();
    let h = harness_cfg(
        |c| std::fs::write(c.join("song.mp3"), vec![5u8; 300_000]).unwrap(),
        |_| {},
    )
    .await;
    let p = h.local("song.mp3");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    wait_for("placeholder", 30, || p.exists()).await;
    ps(&format!("attrib +P {}", q(&p)));
    wait_for("kept downloaded", 30, || !is_dehydrated(&p) && on_disk(&p) == 300_000).await;
    assert_eq!(std::fs::read(&p).unwrap(), vec![5u8; 300_000]);
    ps(&format!("attrib -P +U {}", q(&p)));
    wait_for("freed", 30, || on_disk(&p) == 0).await;
    assert_eq!(
        std::fs::read(&p).unwrap(),
        vec![5u8; 300_000],
        "read back after freeing"
    );
}
