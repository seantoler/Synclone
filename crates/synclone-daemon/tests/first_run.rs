//! The first run (finding 2 of the 4 Dec retest): nothing is connected and
//! no folder is made until the Synclone folder is chosen, even when the
//! rclone config already has sign-ins. The stub provider and real rclone,
//! all in a temp folder; the user's rclone config is never read.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use synclone_daemon::{location_file, Config, Daemon, ProviderKind};

fn config(base: &Path, first_run: bool) -> Config {
    let mut c = Config::from_env();
    c.state_dir = base.join("state");
    c.sync_root = base.join("home").join("Synclone");
    c.socket = if cfg!(windows) {
        let tag = base.file_name().unwrap().to_string_lossy();
        format!(r"\\.\pipe\synclone-{tag}-{first_run}")
    } else {
        base.join("d.sock").display().to_string()
    };
    c.rclone_config = Some(base.join("rclone.conf"));
    c.rclone = Some(synclone_rclone::locate::find_rclone().expect("rclone: run scripts/fetch-rclone"));
    c.rclone_args = Vec::new();
    c.provider = ProviderKind::Stub;
    c.sync_root_account = "test-unused".into();
    c.settings.only_remotes = None;
    c.first_run = first_run;
    c
}

fn signed_in_before(base: &Path) {
    let cloud = base.join("cloud");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(
        base.join("rclone.conf"),
        format!("[onedrive]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
}

async fn call(d: &Arc<Daemon>, m: &str, p: Value) -> anyhow::Result<Value> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    d.dispatch(m, p, tx).await
}

/// A fresh folder under Cargo's temp dir in the repository (Windows
/// refuses a Synclone folder under %TEMP%), removed when dropped.
struct Tmp(std::path::PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let p = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("firstrun-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn drives_after_start(d: &Arc<Daemon>) -> usize {
    tokio::spawn(d.clone().run());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    d.engine.drives().unwrap().len()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_connected_before_the_folder_is_chosen() {
    let tmp = Tmp::new("a");
    signed_in_before(tmp.path());
    let d = Daemon::start(config(tmp.path(), true)).await.unwrap();
    assert_eq!(
        drives_after_start(&d).await,
        0,
        "a cloud was connected before the folder step"
    );
    assert!(
        !tmp.path().join("home").exists(),
        "the folder was made before it was chosen"
    );
    let s = call(&d, "settings.get", json!({})).await.unwrap();
    assert_eq!(
        (s["first_run"].clone(), s["sync_root_can_change"].clone()),
        (json!(true), json!(true))
    );
    let e = call(&d, "drive.import", json!({})).await.unwrap_err();
    assert_eq!(e.to_string(), "Choose where your Synclone folder goes first.");
    // Keeping the suggested folder writes it down; the service starts again.
    let r = call(
        &d,
        "location.set",
        json!({ "path": tmp.path().join("home").join("Synclone").display().to_string() }),
    )
    .await
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["changed"], true, "{r}");
    assert!(location_file(&tmp.path().join("state")).exists());
    let t = Instant::now();
    while !d.restart_requested() {
        assert!(t.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    d.shutdown();
}

/// An install from before the folder was written down, already in use: an
/// upgrade keeps its folder and drives and is not a first run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_install_in_use_without_a_written_folder_is_not_a_first_run() {
    let tmp = Tmp::new("b");
    signed_in_before(tmp.path());
    {
        let d = Daemon::start(config(tmp.path(), false)).await.unwrap();
        assert_eq!(drives_after_start(&d).await, 1);
        d.shutdown();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(!location_file(&tmp.path().join("state")).exists());
    let d = Daemon::start(config(tmp.path(), true)).await.unwrap();
    let s = call(&d, "settings.get", json!({})).await.unwrap();
    assert_eq!(s["first_run"], false, "{s}");
    assert_eq!(
        std::fs::read_to_string(location_file(&tmp.path().join("state"))).unwrap(),
        tmp.path().join("home").join("Synclone").display().to_string()
    );
    assert_eq!(d.engine.drives().unwrap().len(), 1);
    d.shutdown();
}
