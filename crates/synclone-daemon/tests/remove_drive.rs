//! Remove a drive and what goes with it (D-061), through the service's own
//! requests: the preview, the removal, the account field, and the item in
//! What needs attention for a drive whose cloud shows nothing. The stub
//! provider and real rclone, in a temp folder; the user's rclone config is
//! never read.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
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

struct Tmp(std::path::PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let p =
            std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("remove-{}-{name}", std::process::id()));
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

async fn started(base: &Path, cloud: &Path) -> Arc<Daemon> {
    std::fs::write(
        base.join("rclone.conf"),
        format!("[mine]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
    let d = Daemon::start(config(base)).await.unwrap();
    tokio::spawn(d.clone().run());
    let t = Instant::now();
    while d.engine.drives().unwrap().is_empty() && t.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cloud_that_shows_nothing_any_more_is_said_and_the_drive_can_be_removed_and_not_imported_again() {
    let tmp = Tmp::new("empty");
    let cloud = tmp.0.join("cloud");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(cloud.join("held.txt"), b"held").unwrap();
    let d = started(&tmp.0, &cloud).await;
    let drive = d.engine.drives().unwrap().into_iter().next().expect("imported");
    d.engine.poll_drive(drive.id).await.unwrap();
    let attention = |v: Value| -> Vec<Value> {
        v["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i["kind"] == "empty")
            .collect()
    };
    assert!(attention(call(&d, "attention", json!({})).await.unwrap()).is_empty());

    // rclone's own disk names no account.
    let list = call(&d, "drive.list", json!({})).await.unwrap();
    assert_eq!(list[0]["account"], Value::Null);

    // The cloud shows nothing any more.
    std::fs::remove_file(cloud.join("held.txt")).unwrap();
    d.engine.poll_drive(drive.id).await.unwrap();
    let empty = attention(call(&d, "attention", json!({})).await.unwrap());
    assert_eq!(empty.len(), 1);
    let text = empty[0]["text"].as_str().unwrap();
    assert!(
        text.contains("finds nothing at all") && text.contains("was 1 file"),
        "{text}"
    );
    let status = call(&d, "status", json!({})).await.unwrap();
    assert_eq!(status["drives_needing_attention"], 1, "{status}");
    // "I emptied it".
    call(&d, "drive.emptied_ok", json!({ "drive_id": drive.id }))
        .await
        .unwrap();
    assert!(attention(call(&d, "attention", json!({})).await.unwrap()).is_empty());

    let preview = call(&d, "drive.remove_preview", json!({ "drive_id": drive.id }))
        .await
        .unwrap();
    assert_eq!(preview["deletes_sign_in"], false, "imported: the user's own");
    let r = call(&d, "drive.remove_for_good", json!({ "drive_id": drive.id }))
        .await
        .unwrap();
    assert_eq!(r["deleted_sign_in"], false);
    assert_eq!(call(&d, "drive.list", json!({})).await.unwrap(), json!([]));
    assert!(std::fs::read_to_string(tmp.0.join("rclone.conf"))
        .unwrap()
        .contains("[mine]"));
    // Nothing comes back at the next look for sign-ins.
    assert_eq!(
        call(&d, "drive.import", json!({})).await.unwrap_or(json!([])),
        json!([])
    );
    assert!(d.engine.drives().unwrap().is_empty());
}
