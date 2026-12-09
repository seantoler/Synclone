//! Layer 5 (PLAN.md §7): the real app's windows driven through WebDriver
//! (`tauri-driver` + `msedgedriver`), against a real daemon and rclone.
//!
//! Runs with SYNCLONE_WEBDRIVER=1 and the drivers in place:
//!   cargo install --locked --root target/tools tauri-driver@2
//!   msedgedriver matching the installed Edge in target/tools/edgedriver/
//! (paths overridable with TAURI_DRIVER / MSEDGEDRIVER). See
//! scripts/webdriver-setup.ps1.
#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::*;
use fantoccini::{Client as Wd, ClientBuilder, Locator};
use serde_json::json;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tool(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| repo().join(default))
}

/// tauri-driver, killed when dropped, and the port it serves.
struct Driver(Child, u16);
impl Drop for Driver {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn enabled() -> bool {
    if std::env::var("SYNCLONE_WEBDRIVER").as_deref() != Ok("1") {
        eprintln!("SKIPPED: set SYNCLONE_WEBDRIVER=1 to run the WebDriver tests");
        return false;
    }
    true
}

/// A port nothing uses. Windows reserves ranges for Hyper-V that can
/// include tauri-driver's defaults (4444, 4445), so they are not assumed.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start_driver(d: &D) -> Driver {
    let td = tool("TAURI_DRIVER", "target/tools/bin/tauri-driver.exe");
    let ed = tool("MSEDGEDRIVER", "target/tools/edgedriver/msedgedriver.exe");
    assert!(td.exists(), "tauri-driver missing at {}", td.display());
    assert!(ed.exists(), "msedgedriver missing at {}", ed.display());
    let (port, native) = (free_port(), free_port());
    let child = Command::new(td)
        .args(["--port", &port.to_string(), "--native-port", &native.to_string()])
        .arg("--native-driver")
        .arg(ed)
        // The app finds this test's daemon, and never starts one of its own.
        .env("SYNCLONE_SOCKET", &d.config.socket)
        .env("SYNCLONE_STATE_DIR", &d.config.state_dir)
        .env("SYNCLONE_DAEMON", d.tmp.path().join("no-such-daemon.exe"))
        .env("SYNCLONE_NO_OPEN", "1")
        .env("SYNCLONE_NO_BROWSER", "1")
        // Offers `alias`, which the test uses as its local cloud.
        .env("SYNCLONE_ADVANCED", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("tauri-driver starts");
    let t = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(t.elapsed() < Duration::from_secs(20), "tauri-driver listens on {port}");
        std::thread::sleep(Duration::from_millis(100));
    }
    Driver(child, port)
}

async fn session(driver: &Driver, page: &str) -> Wd {
    let app = PathBuf::from(env!("CARGO_BIN_EXE_Synclone"));
    let mut caps = serde_json::Map::new();
    caps.insert("browserName".into(), json!("wry"));
    caps.insert(
        "tauri:options".into(),
        // WebDriver turns each argument into a `--switch`.
        json!({ "application": app, "args": [format!("open={page}")] }),
    );
    ClientBuilder::native()
        .capabilities(caps)
        .connect(&format!("http://127.0.0.1:{}", driver.1))
        .await
        .expect("WebDriver session")
}

async fn visible(c: &Wd, css: &str) -> bool {
    match c.find(Locator::Css(css)).await {
        Ok(e) => e.is_displayed().await.unwrap_or(false),
        Err(_) => false,
    }
}

async fn wait_visible(c: &Wd, css: &str, secs: u64) {
    let t = Instant::now();
    while !visible(c, css).await {
        if t.elapsed() > Duration::from_secs(secs) {
            let err = match c.find(Locator::Css(".error:not(.hidden)")).await {
                Ok(e) => e.text().await.unwrap_or_default(),
                Err(_) => String::new(),
            };
            panic!("{css} did not appear; error shown: {err:?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// For a person to look at (SYNCLONE_WEBDRIVER_SHOTS=<dir>); not asserted.
async fn shot(c: &Wd, name: &str) {
    if let Some(dir) = std::env::var_os("SYNCLONE_WEBDRIVER_SHOTS") {
        if let Ok(png) = c.screenshot().await {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(Path::new(&dir).join(format!("{name}.png")), png);
        }
    }
}

async fn click(c: &Wd, css: &str) {
    wait_visible(c, css, 15).await;
    c.find(Locator::Css(css)).await.unwrap().click().await.unwrap();
}

async fn type_into(c: &Wd, css: &str, text: &str) {
    wait_visible(c, css, 15).await;
    let e = c.find(Locator::Css(css)).await.unwrap();
    e.clear().await.unwrap();
    e.send_keys(text).await.unwrap();
    let got = e.prop("value").await.unwrap().unwrap_or_default();
    assert_eq!(got, text, "typing into {css}");
}

/// Both windows in one test: tauri-driver serves one port.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wizard_and_trash_windows_through_webdriver() {
    if !enabled() {
        return;
    }
    let d = daemon().await;
    let driver = start_driver(&d);

    // ---- Wizard, "Just one folder" (D-034): sign in, open Work, then
    // Projects in the folder list, and connect only that folder.
    let cloud2 = d.tmp.path().join("cloud2");
    for (p, data) in [
        ("Work/Projects/inside.txt", "in"),
        ("Work/Other/o.txt", "o"),
        ("Work/secret.txt", "s"),
    ] {
        std::fs::create_dir_all(cloud2.join(p).parent().unwrap()).unwrap();
        std::fs::write(cloud2.join(p), data).unwrap();
    }
    let c = session(&driver, "wizard").await;
    // ---- First run, no cloud yet: where the Synclone folder lives (retest
    // item 8). A folder that is not empty is refused in plain words; the
    // default (already in use) goes straight on.
    wait_visible(&c, "#step-where", 15).await;
    let default = c
        .find(Locator::Css("#where-path"))
        .await
        .unwrap()
        .prop("value")
        .await
        .unwrap()
        .unwrap_or_default();
    assert_eq!(PathBuf::from(&default), d.root(), "the default is shown");
    let busy = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("wd-busy-{}", std::process::id()));
    std::fs::create_dir_all(&busy).unwrap();
    std::fs::write(busy.join("file.txt"), b"x").unwrap();
    // A folder with files in it: a new Synclone folder inside it, and the
    // wizard says so before Next (retest of PR #9, item 2).
    type_into(&c, "#where-path", &busy.display().to_string()).await;
    wait_visible(&c, "#where-final", 15).await;
    let want = busy.join("Synclone").display().to_string();
    let t = std::time::Instant::now();
    let fin = loop {
        let fin = c
            .find(Locator::Css("#where-final"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        if fin.ends_with(&want) || t.elapsed() > Duration::from_secs(10) {
            break fin;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(fin.ends_with(&want), "the final folder is shown: {fin}");
    let hint = c
        .find(Locator::Css("#step-where .hint"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(hint.contains("makes a new folder called Synclone inside it"), "{hint}");
    // Something that cannot be used is refused in plain words.
    type_into(&c, "#where-path", "Synclone").await;
    click(&c, "#where-next").await;
    wait_visible(&c, "#where-error", 15).await;
    let err = c
        .find(Locator::Css("#where-error"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(err.contains("Type a full folder path"), "{err}");
    shot(&c, "0-wizard-where").await;
    let _ = std::fs::remove_dir_all(&busy);
    type_into(&c, "#where-path", &default).await;
    click(&c, "#where-next").await;
    click(&c, "#other-tile").await;
    type_into(&c, "#search", "alias").await;
    click(&c, "button[data-type='alias']").await;
    type_into(&c, "#opt-remote", &cloud2.display().to_string()).await;
    click(&c, "#connect").await;
    wait_visible(&c, "#step-what", 30).await;
    assert!(
        c.find(Locator::Css("#what-whole"))
            .await
            .unwrap()
            .is_selected()
            .await
            .unwrap(),
        "the whole cloud is the default"
    );
    assert!(!visible(&c, "#folder-box").await);
    click(&c, "#what-folder").await;
    click(&c, "#folders button[data-folder='Work']").await;
    click(&c, "#folders button[data-folder='Projects']").await;
    wait_visible(&c, "#crumbs a[data-path='Work/Projects']", 15).await;
    let picked = c
        .find(Locator::Css("#folder-path"))
        .await
        .unwrap()
        .prop("value")
        .await
        .unwrap()
        .unwrap_or_default();
    assert_eq!(picked, "Work/Projects");
    shot(&c, "4a-wizard-one-folder").await;
    click(&c, "#what-next").await;
    wait_visible(&c, "#step-name", 15).await;
    let name = c
        .find(Locator::Css("#name"))
        .await
        .unwrap()
        .prop("value")
        .await
        .unwrap();
    assert_eq!(name.as_deref(), Some("Projects"), "the default name is the folder's");
    click(&c, "#finish").await;
    wait_visible(&c, "#step-done", 20).await;
    let done = c.find(Locator::Css("#done-text")).await.unwrap().text().await.unwrap();
    assert!(done.contains("Work/Projects"), "{done}");

    // Same account, another folder, typed; an overlapping one is refused.
    click(&c, "#add-another").await;
    click(&c, "#other-tile").await;
    type_into(&c, "#search", "alias").await;
    click(&c, "button[data-type='alias']").await;
    wait_visible(&c, "#accounts-box", 15).await;
    shot(&c, "4b-wizard-same-account").await;
    click(&c, "#accounts button").await;
    wait_visible(&c, "#step-what", 15).await;
    click(&c, "#what-folder").await;
    type_into(&c, "#folder-path", "Work").await;
    click(&c, "#what-next").await;
    wait_visible(&c, "#what-error", 15).await;
    let err = c.find(Locator::Css("#what-error")).await.unwrap().text().await.unwrap();
    assert!(err.contains("already syncs"), "{err}");
    type_into(&c, "#folder-path", "Work/Other").await;
    click(&c, "#what-next").await;
    wait_visible(&c, "#step-name", 15).await;
    click(&c, "#finish").await;
    wait_visible(&c, "#step-done", 20).await;
    c.close().await.unwrap();
    let drives = d.client.ui_call("drive.list", json!({})).await.unwrap();
    let shown: Vec<(String, String, String)> = drives
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["name"].as_str().unwrap().to_string(),
                x["cloud_folder"].as_str().unwrap().to_string(),
                x["remote"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert_eq!(
        (shown[0].0.as_str(), shown[0].1.as_str()),
        ("Projects", "Work/Projects")
    );
    assert_eq!((shown[1].0.as_str(), shown[1].1.as_str()), ("Other", "Work/Other"));
    assert_eq!(shown[0].2, shown[1].2, "one sign-in for both");
    d.client.ui_call("sync", json!({})).await.unwrap();
    let projects = PathBuf::from(drives[0]["folder"].as_str().unwrap());
    assert!(projects.join("inside.txt.sclstub").exists());
    assert!(!projects.join("secret.txt.sclstub").exists());

    // ---- Wizard: add a "local" cloud (an rclone alias onto a folder).
    std::fs::write(d.cloud().join("hello.txt"), b"hello").unwrap();
    std::fs::write(d.cloud().join("old.txt"), b"old").unwrap();
    let c = session(&driver, "wizard").await;
    wait_visible(&c, "#other-tile", 15).await;
    shot(&c, "1-wizard-pick").await;
    click(&c, "#other-tile").await;
    type_into(&c, "#search", "alias").await;
    shot(&c, "2-wizard-search").await;
    click(&c, "button[data-type='alias']").await;
    wait_visible(&c, "#opt-remote", 15).await;
    shot(&c, "3-wizard-form").await;
    type_into(&c, "#opt-remote", &d.cloud().display().to_string()).await;
    click(&c, "#connect").await;
    wait_visible(&c, "#step-what", 30).await;
    click(&c, "#what-next").await;
    wait_visible(&c, "#step-name", 30).await;
    type_into(&c, "#name", "Test Local").await;
    shot(&c, "4-wizard-name").await;
    click(&c, "#finish").await;
    wait_visible(&c, "#step-done", 20).await;
    shot(&c, "5-wizard-done").await;
    let done = c.find(Locator::Css("#done-text")).await.unwrap().text().await.unwrap();
    assert!(done.contains("Test Local"), "{done}");
    c.close().await.unwrap();

    let drives = d.client.ui_call("drive.list", json!({})).await.unwrap();
    let dr = drives
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "Test Local")
        .expect("the wizard added the drive")
        .clone();
    let folder = PathBuf::from(dr["folder"].as_str().unwrap());
    assert!(folder.is_dir());
    d.client.ui_call("sync", json!({})).await.unwrap();
    let stub = folder.join("old.txt.sclstub");
    assert!(stub.exists());

    // ---- Trash: restore, then empty.
    std::fs::remove_file(&stub).unwrap();
    wait_for("trash entry", 20, || async {
        d.client
            .ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 1
    })
    .await;
    let c = session(&driver, "trash").await;
    click(&c, "#rows input[type=checkbox]").await;
    click(&c, "#restore").await;
    wait_for("restored", 20, || async { stub.exists() }).await;
    assert!(d.cloud().join("old.txt").exists());

    std::fs::remove_file(&stub).unwrap();
    wait_for("trash entry again", 20, || async {
        d.client
            .ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 1
    })
    .await;
    // The window refreshes itself every few seconds.
    wait_visible(&c, "#rows tr", 15).await;
    click(&c, "#empty-trash").await;
    wait_visible(&c, "#confirm", 5).await;
    shot(&c, "6-trash-confirm").await;
    let confirm = c
        .find(Locator::Css("#confirm-text"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(confirm.contains("1 item"), "{confirm}");
    // A click right as the question appears counts as a double click on
    // "Empty trash" and is ignored (bug 8); a person reads it first.
    tokio::time::sleep(Duration::from_millis(700)).await;
    click(&c, "#confirm-yes").await;
    wait_for("deleted from the cloud", 20, || async {
        !d.cloud().join("old.txt").exists()
    })
    .await;
    assert!(d.cloud().join("hello.txt").exists());
    wait_visible(&c, "#empty", 15).await;
    c.close().await.unwrap();
}

/// Retest bug 1 (alpha.1, 1 Dec): "Open Conflicts" opened a blank white
/// window, and closing it froze the whole app. Windows were built inside
/// a synchronous command (and the tray's menu handler), which deadlocks
/// WebView2. One conflict is ordinary; the other's copy was deleted.
/// Run alone: `cargo test -p synclone-app --test webdriver conflicts_window -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conflicts_window_opens_shows_its_list_and_closes() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_CONFLICTS").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    std::fs::write(d.cloud().join("notes.txt"), b"cloud").unwrap();
    std::fs::write(d.cloud().join("gone.txt"), b"cloud").unwrap();
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    let folder = PathBuf::from(added["folder"].as_str().unwrap());
    d.client.ui_call("sync", json!({})).await.unwrap();
    // An ordinary conflict: both versions are here.
    let copy = "notes (conflict - PC 2026-12-01 10.00).txt";
    std::fs::write(folder.join(copy), b"mine").unwrap();
    std::fs::write(d.cloud().join(copy), b"mine").unwrap();
    let rel = |p: &str| synclone_core::RelPath::new(p).unwrap();
    let db = &d.daemon.engine.db;
    db.insert_conflict(id, &rel("notes.txt"), &rel(copy)).unwrap();
    // One whose copy no longer exists anywhere.
    db.insert_conflict(id, &rel("gone.txt"), &rel("gone (conflict - PC 2026-12-01 10.00).txt"))
        .unwrap();

    let driver = start_driver(&d);
    let c = session(&driver, "attention").await;
    click(&c, "section[data-kind='conflicts'] button").await;
    let main = c.window().await.unwrap();
    let t = Instant::now();
    let conflicts = loop {
        let hs = tokio::time::timeout(Duration::from_secs(10), c.windows())
            .await
            .expect("the app answers while the window opens")
            .unwrap();
        if let Some(h) = hs.into_iter().find(|h| *h != main) {
            break h;
        }
        assert!(t.elapsed() < Duration::from_secs(15), "no Conflicts window opened");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    c.switch_to_window(conflicts).await.unwrap();
    wait_visible(&c, "#rows tr", 15).await;
    let text = c.find(Locator::Css("#rows")).await.unwrap().text().await.unwrap();
    assert!(text.contains("notes.txt"), "{text}");
    shot(&c, "conflicts").await;
    // Closed through Tauri, as the title bar's X does (a page's
    // `window.close()` would close only the web content).
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        c.execute("window.__TAURI__.core.invoke('close_self')", vec![]),
    )
    .await;
    c.switch_to_window(main).await.unwrap();
    let t = Instant::now();
    loop {
        let n = tokio::time::timeout(Duration::from_secs(10), c.windows())
            .await
            .expect("the app still answers after the Conflicts window closed")
            .unwrap()
            .len();
        if n == 1 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "the Conflicts window did not close"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Still alive: the attention window reloads and answers.
    let alive = tokio::time::timeout(Duration::from_secs(10), c.execute("return document.title", vec![]))
        .await
        .expect("the app froze")
        .unwrap();
    assert_eq!(alive, json!("What needs attention"));
    // And it opens again.
    click(&c, "section[data-kind='conflicts'] button").await;
    wait_for("the Conflicts window again", 15, || async {
        c.windows().await.map(|w| w.len() == 2).unwrap_or(false)
    })
    .await;
    c.close().await.unwrap();
}

/// Bug 8 of the alpha.1 trial: "the Trash window's delete button seemed to
/// need two presses". Run alone (tauri-driver serves one port):
/// `cargo test -p synclone-app --test webdriver trash_empty -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trash_empty_asks_once_and_shows_what_it_does() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_TRASH").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    for i in 0..14 {
        std::fs::write(d.cloud().join(format!("photo{i:02}.jpg")), b"photo").unwrap();
    }
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = PathBuf::from(added["folder"].as_str().unwrap());
    d.client.ui_call("sync", json!({})).await.unwrap();
    for i in 0..14 {
        std::fs::remove_file(folder.join(format!("photo{i:02}.jpg.sclstub"))).unwrap();
    }
    wait_for("trash entries", 30, || async {
        d.client
            .ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 14
    })
    .await;
    let driver = start_driver(&d);
    let c = session(&driver, "trash").await;
    wait_visible(&c, "#rows tr", 15).await;
    // Where things are on screen: the user scrolled down to reach the button.
    let view = |css: &'static str| {
        let c = c.clone();
        async move {
            let v = c
                .execute(
                    &format!("const r = document.querySelector('{css}').getBoundingClientRect(); return [r.x, r.y, r.width, r.height, window.innerHeight];"),
                    vec![],
                )
                .await
                .unwrap();
            let a: Vec<f64> = serde_json::from_value(v).unwrap();
            ((a[0], a[1], a[2], a[3]), a[4])
        }
    };
    c.execute("window.scrollTo(0, document.body.scrollHeight)", vec![])
        .await
        .unwrap();
    let (before, height) = view("#empty-trash").await;
    click(&c, "#empty-trash").await;
    wait_visible(&c, "#confirm", 5).await;
    let (yes, _) = view("#confirm-yes").await;
    let (text, _) = view("#confirm-text").await;
    shot(&c, "trash-confirm").await;
    eprintln!("window height {height}; empty-trash at {before:?}, confirm text at {text:?}, confirm-yes at {yes:?}");
    assert!(
        text.1 >= 0.0 && text.1 + text.3 <= height && yes.1 + yes.3 <= height,
        "the question is not on screen: text {text:?}, button {yes:?}, window height {height}"
    );
    let overlap = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| {
        a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
    };
    assert!(
        !overlap(before, yes),
        "the confirm button opened right under the pointer: {before:?} / {yes:?}"
    );
    // A double click is not a yes; a deliberate click deletes, with progress.
    tokio::time::sleep(Duration::from_millis(700)).await;
    click(&c, "#confirm-yes").await;
    wait_for("deleted from the cloud", 30, || async {
        std::fs::read_dir(d.cloud()).unwrap().count() == 0
    })
    .await;
    wait_visible(&c, "#done", 5).await;
    let (done, _) = view("#done").await;
    assert!(done.1 + done.3 <= height, "the result is on screen: {done:?}");
    c.close().await.unwrap();
}

/// Retest items 6 and 7 (1 Dec). Quitting asks first, in the owner's words,
/// and Cancel keeps everything running. Disconnecting says so and disables
/// its buttons until it is done. Run alone:
/// `cargo test -p synclone-app --test webdriver quit_and_disconnect -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quit_asks_first_and_disconnect_shows_progress() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_QUIT").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    std::fs::write(d.cloud().join("a.txt"), b"a").unwrap();
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    let driver = start_driver(&d);

    // ---- Disconnect: progress while it works.
    let c = session(&driver, &format!("disconnect?id={id}")).await;
    wait_visible(&c, "#go", 15).await;
    wait_for("drive loaded", 15, || async {
        c.find(Locator::Css("#title"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("Cloud")
    })
    .await;
    // The click and the state right after it, in one go.
    let v = c
        .execute(
            "document.getElementById('go').click(); \
             const b = document.getElementById('busy'); \
             return [!b.classList.contains('hidden'), b.textContent.trim(), \
                     document.getElementById('go').disabled, document.getElementById('cancel').disabled, \
                     !!b.querySelector('.spinner')];",
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(v, json!([true, "Disconnecting…", true, true, true]), "{v}");
    shot(&c, "disconnecting").await;
    wait_for("disconnected", 30, || async {
        c.find(Locator::Css("#text"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("is disconnected")
    })
    .await;
    assert!(!visible(&c, "#busy").await);
    assert!(c
        .find(Locator::Css("#cancel"))
        .await
        .unwrap()
        .is_enabled()
        .await
        .unwrap());
    c.close().await.unwrap();

    // ---- Quit: asks, and Cancel keeps it running. Opened from another
    // window, as the tray does (the app stays when its last window closes,
    // so a new session could not reach it).
    let c = session(&driver, "activity").await;
    wait_visible(&c, "h1", 15).await;
    let base = c.window().await.unwrap();
    let open_quit = || async {
        c.execute("window.__TAURI__.core.invoke('open_window', { page: 'quit' })", vec![])
            .await
            .unwrap();
        let t = std::time::Instant::now();
        loop {
            let hs = c.windows().await.unwrap();
            if let Some(h) = hs.into_iter().find(|h| *h != base) {
                c.switch_to_window(h).await.unwrap();
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(15), "no Quit window");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    open_quit().await;
    wait_visible(&c, "#quit", 15).await;
    let text = c.find(Locator::Css("main")).await.unwrap().text().await.unwrap();
    assert!(text.contains("Quit Synclone?"), "{text}");
    assert!(
        text.contains("Your cloud drives won't sync until Synclone starts again. Changes you make in the meantime will sync then."),
        "{text}"
    );
    shot(&c, "quit").await;
    click(&c, "#cancel").await;
    wait_for("the Quit window closed", 15, || async {
        c.windows().await.map(|w| w.len() == 1).unwrap_or(false)
    })
    .await;
    c.switch_to_window(base.clone()).await.unwrap();
    assert!(
        synclone_app::daemon::is_running(&d.client).await,
        "Cancel quits nothing"
    );
    // Quit: the service stops.
    open_quit().await;
    click(&c, "#quit").await;
    wait_for("the service stopped", 30, || async {
        !synclone_app::daemon::is_running(&d.client).await
    })
    .await;
    let _ = c.close().await;
}

/// F4 of the 5 Dec retest: an entry opened in Recent activity or in What
/// needs attention closed again a few seconds later (both windows redraw
/// every 5 seconds), and a long line in Recent activity needed a horizontal
/// scrollbar. Opened entries stay open across a refresh, also when the list
/// changes; long lines wrap. Run alone:
/// `cargo test -p synclone-app --test webdriver opened_entries -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opened_entries_stay_open_and_long_lines_wrap() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_ENTRIES").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    std::fs::write(d.cloud().join("notes.txt"), b"v1").unwrap();
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    d.client.ui_call("sync", json!({})).await.unwrap();
    let db = &d.daemon.engine.db;
    let rel = |p: &str| synclone_core::RelPath::new(p).unwrap();
    // One line with no place to break it, as a long path has none.
    let long = format!(
        "operations/copyfile failed: {}New-Text-Document.txt: object not found",
        "a-very-long-folder-name-without-spaces\\".repeat(12)
    );
    db.log_activity_with(
        Some(id),
        Some(&rel("notes.txt")),
        "upload",
        "Could not upload notes.txt yet. Synclone will try again.",
        Some(&long),
        true,
    );
    let op = db
        .enqueue_op("hydrate", id, &rel("notes.txt"), &json!({}), i64::MAX)
        .unwrap();
    db.fail_op(op, &long).unwrap();
    let driver = start_driver(&d);

    // The page is wider than its window when anything needs a horizontal
    // scrollbar.
    let no_sideways_scroll = "const e = document.documentElement; \
        return e.scrollWidth <= e.clientWidth && \
        [...document.querySelectorAll('details pre, details p')].every((p) => p.scrollWidth <= p.clientWidth);";
    let open_count = "return document.querySelectorAll('details[open]').length;";

    // ---- Recent activity.
    let c = session(&driver, "activity").await;
    click(&c, "#list details summary").await;
    assert_eq!(c.execute(open_count, vec![]).await.unwrap(), json!(1));
    assert_eq!(
        c.execute(no_sideways_scroll, vec![]).await.unwrap(),
        json!(true),
        "a long line in Recent activity needs a horizontal scrollbar"
    );
    shot(&c, "activity-open").await;
    // Across two refreshes, the second with a new line above it.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(
        c.execute(open_count, vec![]).await.unwrap(),
        json!(1),
        "the opened entry closed when Recent activity refreshed"
    );
    db.log_activity(Some(id), Some(&rel("other.txt")), "upload", "Uploaded other.txt", false);
    wait_for("the new line", 15, || async {
        c.find(Locator::Css("#list"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("Uploaded other.txt")
    })
    .await;
    assert_eq!(
        c.execute(open_count, vec![]).await.unwrap(),
        json!(1),
        "the opened entry closed when a new line arrived"
    );
    let opened = c
        .find(Locator::Css("#list details[open] summary"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(opened.contains("Could not upload notes.txt"), "{opened}");
    c.close().await.unwrap();

    // ---- What needs attention.
    let c = session(&driver, "attention").await;
    click(&c, "section[data-kind='failed'] details summary").await;
    assert_eq!(c.execute(open_count, vec![]).await.unwrap(), json!(1));
    assert_eq!(
        c.execute(no_sideways_scroll, vec![]).await.unwrap(),
        json!(true),
        "a long line in What needs attention needs a horizontal scrollbar"
    );
    shot(&c, "attention-open").await;
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(
        c.execute(open_count, vec![]).await.unwrap(),
        json!(1),
        "the opened Details closed when What needs attention refreshed"
    );
    c.close().await.unwrap();
}

/// D1 of the 8 Dec retest: with two items ("Could not sync ..." and "1 file
/// changed in two places") What needs attention cut off its Close button
/// at the bottom of the window. The buttons stay in reach wherever the
/// list is scrolled to, and every item can still be read in full. Run
/// alone: `cargo test -p synclone-app --test webdriver attention_buttons -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attention_buttons_stay_in_reach_with_two_items() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_ATTENTION").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    std::fs::write(d.cloud().join("notes.txt"), b"v1").unwrap();
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "OneDrive_synclone-test", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    d.client.ui_call("sync", json!({})).await.unwrap();
    let db = &d.daemon.engine.db;
    let rel = |p: &str| synclone_core::RelPath::new(p).unwrap();
    // The two items of the retest: a step that failed for good, on a path
    // as long as the kit's, and one conflict.
    let stuck = format!(
        "_retest-20261208-184929/c4/both changed{}.txt",
        " (conflict - SYNCLONE-VM 2026-12-08 18.54)".repeat(5)
    );
    let op = db
        .enqueue_op("reconcile", id, &rel(&stuck), &json!({}), i64::MAX)
        .unwrap();
    db.fail_op(
        op,
        "operations/stat failed (500): couldn't list files: itemNotFound: The resource could not be found.",
    )
    .unwrap();
    // (Its file is on this computer, so the item does not clear itself.)
    let drive = d.daemon.engine.drive(id).unwrap();
    let folder = d.daemon.folder(&drive);
    let stuck_here = folder.join(stuck.replace('/', std::path::MAIN_SEPARATOR_STR));
    std::fs::create_dir_all(stuck_here.parent().unwrap()).unwrap();
    std::fs::write(&stuck_here, b"x").unwrap();
    std::fs::write(folder.join("report.txt"), b"mine").unwrap();
    std::fs::write(folder.join("report (conflict - PC 2026-12-08 18.54).txt"), b"mine").unwrap();
    std::fs::write(folder.join("held.txt"), b"x").unwrap();
    let held = db
        .enqueue_op("reconcile", id, &rel("held.txt"), &json!({}), i64::MAX)
        .unwrap();
    db.fail_op(held, "operations/copyfile failed (500): something").unwrap();
    db.insert_conflict(
        id,
        &rel("report.txt"),
        &rel("report (conflict - PC 2026-12-08 18.54).txt"),
    )
    .unwrap();
    let items = d.client.ui_call("attention", json!({})).await.unwrap();
    let kinds: Vec<&str> = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"failed") && kinds.contains(&"conflicts"), "{items}");

    let driver = start_driver(&d);
    let c = session(&driver, "attention").await;
    wait_visible(&c, "section[data-kind='conflicts']", 20).await;
    shot(&c, "attention-two-items").await;
    // Close is wholly inside the window, and it is what a click there hits.
    let in_reach = "const b = document.getElementById(arguments[0]); const r = b.getBoundingClientRect(); \
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); \
        return r.top >= 0 && r.bottom <= window.innerHeight && r.left >= 0 && r.right <= window.innerWidth && hit === b;";
    let overflows = "return document.documentElement.scrollHeight > window.innerHeight;";
    assert_eq!(
        c.execute(overflows, vec![]).await.unwrap(),
        json!(true),
        "the test needs more items than fit the window"
    );
    for (where_, scroll) in [
        ("at the top", "window.scrollTo(0, 0)"),
        (
            "half-way",
            "window.scrollTo(0, document.documentElement.scrollHeight / 2)",
        ),
        (
            "at the bottom",
            "window.scrollTo(0, document.documentElement.scrollHeight)",
        ),
    ] {
        c.execute(scroll, vec![]).await.unwrap();
        for button in ["close", "retry-all"] {
            assert_eq!(
                c.execute(in_reach, vec![json!(button)]).await.unwrap(),
                json!(true),
                "the {button} button is out of reach with the list {where_}"
            );
        }
    }
    // Scrolled to the end, the last item's own button is above the bar of
    // buttons, not under it.
    let last_clear = "const bs = document.querySelectorAll('#items section button'); const b = bs[bs.length - 1]; \
        const r = b.getBoundingClientRect(); \
        return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === b;";
    assert_eq!(
        c.execute(last_clear, vec![]).await.unwrap(),
        json!(true),
        "the last item's button is covered"
    );
    shot(&c, "attention-two-items-end").await;
    c.close().await.unwrap();
}

/// T2 and T3 of the 7 Dec retest, in the Trash window itself. T3: after
/// restoring one of three items while the delete question was open, it
/// still said "Delete 3 items (4.7 MB) from the cloud?", and the question
/// and the "Restored." note were still there later. T2: there was no way
/// to delete only the selected items from the cloud. Run alone:
/// `cargo test -p synclone-app --test webdriver trash_selected -- --test-threads 1`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trash_selected_delete_and_no_stale_question_or_note() {
    if !enabled() || std::env::var("SYNCLONE_WEBDRIVER_TRASH").as_deref() != Ok("1") {
        return;
    }
    let d = daemon().await;
    let names = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];
    for (i, n) in names.iter().enumerate() {
        std::fs::write(d.cloud().join(n), vec![b'x'; 10 * (i + 1)]).unwrap();
    }
    let added = d
        .client
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = PathBuf::from(added["folder"].as_str().unwrap());
    d.client.ui_call("sync", json!({})).await.unwrap();
    for n in names {
        std::fs::remove_file(folder.join(format!("{n}.sclstub"))).unwrap();
    }
    wait_for("trash entries", 30, || async {
        d.client
            .ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 5
    })
    .await;
    let driver = start_driver(&d);
    let c = session(&driver, "trash").await;
    wait_visible(&c, "#rows tr", 15).await;
    let text = |css: &'static str| {
        let c = c.clone();
        async move { c.find(Locator::Css(css)).await.unwrap().text().await.unwrap() }
    };
    let rows = || {
        let c = c.clone();
        async move { c.find_all(Locator::Css("#rows tr")).await.unwrap().len() }
    };

    // T3: the question is open for all five; one is restored meanwhile.
    click(&c, "#empty-trash").await;
    wait_visible(&c, "#confirm", 5).await;
    assert!(text("#confirm-text")
        .await
        .starts_with("Delete 5 items (150 bytes) from the cloud?"));
    click(&c, "tr[data-path='a.txt'] input").await;
    assert!(
        !visible(&c, "#confirm").await,
        "choosing an item closes a question asked about another set"
    );
    click(&c, "#empty-trash").await;
    wait_visible(&c, "#confirm", 5).await;
    click(&c, "#restore").await;
    wait_for("the restored item leaves the list", 15, || async { rows().await == 4 }).await;
    assert!(
        !visible(&c, "#confirm").await,
        "the question about 5 items is still open with 4 in the list: {}",
        text("#confirm-text").await
    );
    assert_eq!(text("#done").await, "Restored.");
    // The note goes when the list changes again (here: restored elsewhere).
    let list = d.client.ui_call("trash.list", json!({})).await.unwrap();
    let id_b = list.as_array().unwrap().iter().find(|t| t["path"] == "b.txt").unwrap()["id"].clone();
    d.client.ui_call("trash.restore", json!({"id": id_b})).await.unwrap();
    wait_for("the list follows", 20, || async { rows().await == 3 }).await;
    assert!(
        !visible(&c, "#done").await,
        "\"Restored.\" stayed after the list changed"
    );

    // T2: delete only the selected item from the cloud.
    assert!(
        !c.find(Locator::Css("#delete-selected"))
            .await
            .unwrap()
            .is_enabled()
            .await
            .unwrap(),
        "nothing selected, nothing to delete"
    );
    click(&c, "tr[data-path='d.txt'] input").await;
    click(&c, "#delete-selected").await;
    wait_visible(&c, "#confirm", 5).await;
    assert!(
        text("#confirm-text")
            .await
            .starts_with("Delete 1 item (40 bytes) from the cloud?"),
        "{}",
        text("#confirm-text").await
    );
    shot(&c, "trash-delete-selected").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    click(&c, "#confirm-yes").await;
    wait_for("the selected item is deleted from the cloud", 30, || async {
        !d.cloud().join("d.txt").exists()
    })
    .await;
    wait_for("the list follows", 15, || async { rows().await == 2 }).await;
    assert!(
        d.cloud().join("c.txt").exists() && d.cloud().join("e.txt").exists(),
        "the items not selected are still in the cloud"
    );
    assert_eq!(text("#done").await, "Deleted 1 item from the cloud.");
    assert!(!visible(&c, "#confirm").await);

    // Reopened from the tray: no question and no note from last time.
    click(&c, "#empty-trash").await;
    wait_visible(&c, "#confirm", 5).await;
    c.execute("window.onReopen()", vec![]).await.unwrap();
    assert!(!visible(&c, "#confirm").await && !visible(&c, "#done").await);
    assert_eq!(rows().await, 2);
    c.close().await.unwrap();
}
