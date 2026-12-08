//! A first automated look at WebDAV (docs/plans/webdav.md, D-050): what the
//! real rclone reports for the same server under different "vendor"
//! settings, against rclone's own WebDAV server on this computer
//! (`rclone serve webdav`). No account and no network beyond 127.0.0.1.
//!
//! This is why Synclone's wizard will have to ask which kind of WebDAV
//! server it is talking to: with `vendor = other` the server shows no
//! checksums and its file times are the upload's, so Synclone falls to
//! "size, and the file read back when in doubt"; the same server reached
//! as `owncloud` shows checksums and keeps the times files are given.
//!
//! Requires `scripts/fetch-rclone` to have been run (or SYNCLONE_RCLONE).

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};
use synclone_rclone::locate::find_rclone;
use synclone_rclone::*;

struct Server {
    child: Child,
    url: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// rclone's WebDAV server on a folder of the test, on a free local port.
fn serve(dir: &std::path::Path, conf: &std::path::Path) -> Server {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let child = Command::new(find_rclone().expect("rclone not found: run scripts/fetch-rclone or set SYNCLONE_RCLONE"))
        .args(["serve", "webdav"])
        .arg(dir)
        .args(["--addr", &addr.to_string(), "--etag-hash", "md5"])
        // Data safety: never the user's real rclone config.
        .env("RCLONE_CONFIG", conf)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("rclone serve webdav starts");
    let server = Server {
        child,
        url: format!("http://{addr}"),
    };
    let until = std::time::Instant::now() + Duration::from_secs(30);
    while TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_err() {
        assert!(std::time::Instant::now() < until, "the WebDAV server did not start");
        std::thread::sleep(Duration::from_millis(100));
    }
    server
}

#[tokio::test]
async fn the_vendor_setting_decides_what_a_webdav_server_can_tell() {
    let dir = tempfile::tempdir().unwrap();
    let conf = dir.path().join("rclone.conf");
    std::fs::write(&conf, "").unwrap();
    let served = dir.path().join("served");
    std::fs::create_dir_all(&served).unwrap();
    let server = serve(&served, &conf);

    let mut cfg = DaemonConfig::new(find_rclone().unwrap());
    cfg.config_file = Some(conf);
    cfg.log_file = Some(dir.path().join("rclone.log"));
    let d = RcloneDaemon::start(cfg).await.expect("rclone rcd starts");
    let c = d.client();
    for vendor in ["other", "owncloud"] {
        let mut p = Map::new();
        p.insert("url".into(), Value::String(server.url.clone()));
        p.insert("vendor".into(), Value::String(vendor.into()));
        c.config_create(
            &format!("dav-{vendor}"),
            "webdav",
            p,
            &ConfigOpts {
                non_interactive: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    // What Synclone asks when a drive is connected.
    let other = c.fsinfo("dav-other:").await.unwrap();
    assert_eq!(other.preferred_hash(), None, "{other:?}");
    assert!(!other.keeps_mod_times(), "{other:?}");
    let owncloud = c.fsinfo("dav-owncloud:").await.unwrap();
    assert!(owncloud.preferred_hash().is_some(), "{owncloud:?}");
    assert!(owncloud.keeps_mod_times(), "{owncloud:?}");
    for info in [&other, &owncloud] {
        assert!(info.feature("Move") && info.feature("DirMove"), "{info:?}");
    }

    // A file from 2001, uploaded through each.
    let local = dir.path().join("local");
    std::fs::create_dir_all(&local).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for name in ["other.txt", "owncloud.txt"] {
        let f = local.join(name);
        std::fs::write(&f, b"hello webdav").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let local_fs = local.display().to_string();
    c.copyfile(&local_fs, "other.txt", "dav-other:", "docs/other.txt")
        .await
        .unwrap();
    c.copyfile(&local_fs, "owncloud.txt", "dav-owncloud:", "docs/owncloud.txt")
        .await
        .unwrap();

    let opts = ListOpts {
        hash_types: vec!["md5".into(), "sha1".into()],
        ..Default::default()
    };
    let year = |e: &RemoteEntry| e.mod_time.map(|t| t.format("%Y").to_string());
    // As "other": the time is the upload's, and there is no checksum.
    let e = c.stat("dav-other:", "docs/other.txt", &opts).await.unwrap().unwrap();
    assert_eq!(e.size, 12);
    assert_ne!(
        year(&e).as_deref(),
        Some("2001"),
        "the file's own time was kept after all: {e:?}"
    );
    assert!(e.hashes.as_ref().map(|h| h.is_empty()).unwrap_or(true), "{e:?}");
    // As "owncloud": the file's time is kept and its checksum is reported.
    let e = c
        .stat("dav-owncloud:", "docs/owncloud.txt", &opts)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(year(&e).as_deref(), Some("2001"), "{e:?}");
    let md5 = e.hashes.as_ref().and_then(|h| h.get("md5")).cloned();
    assert!(md5.is_some(), "a checksum is reported: {e:?}");

    // A rename on the server works through both, and keeps the content.
    c.movefile("dav-other:", "docs/other.txt", "dav-other:", "docs/renamed.txt")
        .await
        .unwrap();
    assert_eq!(std::fs::read(served.join("docs/renamed.txt")).unwrap(), b"hello webdav");
    assert!(!served.join("docs/other.txt").exists());
    d.shutdown().await;
    drop(server);
}
