//! The service's view of transfers (D-062): `transfers`, and `status`'s
//! line for the tray. Stub provider, real rclone, temp folder only.

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use synclone_core::engine::progress::Direction;
use synclone_core::RelPath;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn status_has_the_trays_line_while_a_file_moves() {
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("progress-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("rclone.conf"), "").unwrap();
    let d = Daemon::start(config(&base)).await.unwrap();
    let s = call(&d, "status", json!({})).await.unwrap();
    assert_eq!(s["transfer_line"], Value::Null);
    assert_eq!(call(&d, "transfers", json!({})).await.unwrap(), json!([]));

    let t = d.engine.transfers.start(
        1,
        "Drime",
        &RelPath::new("Books/Audiobook.m4b").unwrap(),
        Direction::Upload,
        4_187_593_113,
        None,
    );
    let s = call(&d, "status", json!({})).await.unwrap();
    assert_eq!(s["state"], "Syncing", "a file moving is work going on");
    assert_eq!(s["transfer_line"], "Uploading 1 file \u{b7} Audiobook.m4b 0% of 3.9 GB");
    let list = call(&d, "transfers", json!({})).await.unwrap();
    assert_eq!(list[0]["name"], "Audiobook.m4b");
    assert_eq!(list[0]["direction"], "upload");
    assert_eq!(list[0]["state"], "running");
    drop(t);
    let s = call(&d, "status", json!({})).await.unwrap();
    assert_eq!(s["transfer_line"], Value::Null, "cleared when it fails or is cancelled");
    assert_ne!(s["state"], "Syncing");
    let _ = std::fs::remove_dir_all(&base);
}
