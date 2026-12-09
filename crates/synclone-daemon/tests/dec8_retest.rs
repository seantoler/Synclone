//! B2 of the 8 Dec retest (D-051), through the service's own requests:
//! Refresh answers in bounded time while a step cannot finish, and other
//! requests are answered meanwhile. The stub provider and real rclone, all
//! in a temp folder; the user's rclone config is never read.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use synclone_core::{ProviderEvent, RelPath};
use synclone_daemon::{Config, Daemon, ProviderKind};

fn config(base: &Path) -> Config {
    let mut c = Config::from_env();
    c.state_dir = base.join("state");
    c.sync_root = base.join("home").join("Synclone");
    c.socket = if cfg!(windows) {
        let tag = base.file_name().unwrap().to_string_lossy();
        format!(r"\\.\pipe\synclone-{tag}")
    } else {
        base.join("d.sock").display().to_string()
    };
    c.rclone_config = Some(base.join("rclone.conf"));
    c.rclone = Some(synclone_rclone::locate::find_rclone().expect("rclone: run scripts/fetch-rclone"));
    c.rclone_args = Vec::new();
    c.provider = ProviderKind::Stub;
    c.sync_root_account = "test-unused".into();
    c.settings.only_remotes = None;
    c.first_run = false;
    c
}

async fn call(d: &Arc<Daemon>, m: &str, p: Value) -> anyhow::Result<Value> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    d.dispatch(m, p, tx).await
}

/// A fresh folder under Cargo's temp dir in the repository, removed when
/// dropped.
struct Tmp(std::path::PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let p =
            std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("dec8-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refresh_answers_and_so_does_everything_else_while_a_step_cannot_finish() {
    let tmp = Tmp::new("refresh");
    let base = tmp.0.clone();
    let cloud = base.join("cloud");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(
        base.join("rclone.conf"),
        format!("[onedrive]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
    let d = Daemon::start(config(&base)).await.unwrap();
    tokio::spawn(d.clone().run());
    let t = Instant::now();
    while d.engine.drives().unwrap().is_empty() && t.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let drive = d
        .engine
        .drives()
        .unwrap()
        .into_iter()
        .next()
        .expect("the drive is connected");
    let folder = d.folder(&drive);

    // A step that can never finish: its drive's steps are held by a claim
    // nothing releases, as a transfer that hangs would hold them.
    std::fs::write(folder.join("stuck.txt"), b"this one never gets anywhere").unwrap();
    std::fs::write(folder.join("ready.txt"), b"ready to go").unwrap();
    let stuck = RelPath::new("stuck.txt").unwrap();
    let held = d.engine.hold_for_test(drive.id, &stuck);
    d.engine
        .handle_event(ProviderEvent::LocalCreated {
            drive: drive.id,
            path: stuck.clone(),
        })
        .unwrap();

    let t = Instant::now();
    let refresh = {
        let d = d.clone();
        let id = drive.id;
        tokio::spawn(async move { call(&d, "sync", json!({ "drive_id": id, "wait_secs": 3 })).await })
    };
    // Other requests are answered while Refresh is at work.
    tokio::time::sleep(Duration::from_millis(300)).await;
    for m in ["status", "attention", "activity", "drive.list"] {
        let t = Instant::now();
        let r = tokio::time::timeout(Duration::from_secs(5), call(&d, m, json!({}))).await;
        assert!(r.is_ok(), "{m} was not answered while Refresh ran");
        assert!(t.elapsed() < Duration::from_secs(2), "{m} took {:?}", t.elapsed());
    }
    let r = tokio::time::timeout(Duration::from_secs(30), refresh)
        .await
        .expect("Refresh answers")
        .unwrap()
        .unwrap();
    assert!(t.elapsed() < Duration::from_secs(15), "Refresh took {:?}", t.elapsed());
    assert_eq!(r["still_working"], true, "{r}");
    assert_eq!(std::fs::read(cloud.join("ready.txt")).unwrap(), b"ready to go");
    assert!(!cloud.join("stuck.txt").exists());

    // Released: the service's own loop finishes it; no second Refresh.
    drop(held);
    let t = Instant::now();
    while !cloud.join("stuck.txt").exists() && t.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(cloud.join("stuck.txt").exists(), "the held step never ran");
    d.shutdown();
    tokio::time::sleep(Duration::from_millis(500)).await;
}
