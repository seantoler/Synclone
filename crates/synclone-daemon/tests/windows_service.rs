//! Layer 3, the whole service (retest of PR #9, 1 Dec; D-039): a real
//! `Daemon` with all its loops, on a real sync root registered with
//! Windows, real `rclone rcd` and an `alias` remote onto a temp "cloud".
//! User actions run in a separate PowerShell process. Everything lives in
//! Cargo's temp dir inside the repository; the user's rclone config and
//! sync root are never touched (each test has its own sync root account).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use synclone_core::*;
use synclone_daemon::{Config, Daemon, ProviderKind};

static N: AtomicU32 = AtomicU32::new(0);

/// Windows refuses two sync root registrations at the same moment
/// (0x801F000F, "do not attach the filter to the volume at this time"):
/// these tests run one at a time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct S {
    base: PathBuf,
    cloud: PathBuf,
    d: Arc<Daemon>,
    run: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
    /// Unregisters the test's sync root, also after a failure, before its
    /// folder is deleted (a deleted folder leaves an orphaned record only
    /// an administrator can remove, D-044).
    unregister: Option<synclone_provider_windows::testing::UnregisterOnDrop>,
}

fn supported() -> bool {
    let ok = synclone_provider_windows::cloud_files_supported();
    if !ok {
        eprintln!("SKIPPED: the Cloud Files API is not available on this machine");
    }
    ok
}

fn config(base: &Path, root: &Path, account: &str) -> Config {
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    let mut c = Config::from_env();
    c.state_dir = state;
    c.sync_root = root.to_path_buf();
    c.socket = format!(r"\\.\pipe\synclone-test-{account}");
    c.rclone_config = Some(base.join("rclone.conf"));
    c.rclone = Some(synclone_rclone::locate::find_rclone().expect("rclone: run scripts/fetch-rclone"));
    c.rclone_args = Vec::new();
    c.scan_interval = Duration::from_secs(60);
    c.provider = ProviderKind::Native;
    c.sync_root_account = account.to_string();
    c.first_run = false;
    c.settings.debounce_ms = 300;
    c.settings.open_retry_ms = 500;
    c.settings.backoff_base_ms = 300;
    c.settings.backoff_max_ms = 2_000;
    c.settings.only_remotes = None;
    c
}

async fn service(setup_cloud: impl FnOnce(&Path)) -> S {
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tag = format!("{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("svc{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let cloud = base.join("cloud");
    let root = base.join("Synclone");
    std::fs::create_dir_all(&cloud).unwrap();
    setup_cloud(&cloud);
    std::fs::write(
        base.join("rclone.conf"),
        format!("[cloud]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
    let account = format!("test-{tag}");
    if n == 0 {
        // What killed earlier runs left behind (finding 11).
        synclone_provider_windows::testing::sweep_test_registrations();
    }
    let unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    // The first registration on GitHub's Dev Drive can be refused for a
    // while (0x801F000F, "do not attach the filter at this time"), longer
    // than the service's own retries. Only that is waited out, up to a
    // minute; anything else fails the test.
    let t = Instant::now();
    let d = loop {
        match Daemon::start(config(&base, &root, &account)).await {
            Ok(d) => break d,
            Err(e) if format!("{e:#}").contains("0x801F000F") && t.elapsed() < Duration::from_secs(60) => {
                eprintln!("the filter is busy, waiting: {e:#}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => panic!("the service starts: {e:#}"),
        }
    };
    let run = Some(tokio::spawn(d.clone().run()));
    // `run` imports the remote as a drive named after it.
    let t = Instant::now();
    while d.engine.drives().unwrap().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(20), "the remote was never imported");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    S {
        base,
        cloud,
        d,
        run,
        unregister: Some(unregister),
    }
}

impl S {
    fn drive(&self) -> Drive {
        self.d.engine.drives().unwrap().remove(0)
    }
    fn local(&self, p: &str) -> PathBuf {
        let mut x = self.d.folder(&self.drive());
        for s in p.split('/').filter(|s| !s.is_empty()) {
            x.push(s);
        }
        x
    }
    fn cloud_file(&self, p: &str) -> Option<Vec<u8>> {
        std::fs::read(self.cloud.join(p)).ok()
    }
    fn put_cloud(&self, p: &str, data: &[u8]) {
        let path = self.cloud.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    async fn call(&self, method: &str, p: Value) -> anyhow::Result<Value> {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        self.d.dispatch(method, p, tx).await
    }
    fn item(&self, p: &str) -> Option<synclone_core::db::Item> {
        self.d
            .engine
            .db
            .item(self.drive().id, &RelPath::new(p).unwrap())
            .unwrap()
    }
}

impl Drop for S {
    fn drop(&mut self) {
        self.d.shutdown();
        if let Some(r) = self.run.take() {
            r.abort();
        }
        self.d.release();
        drop(self.unregister.take());
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn ps(script: &str) -> String {
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .expect("powershell runs");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    assert!(
        out.status.success() && stderr.is_empty(),
        "powershell failed: {script}\nstdout: {stdout}\nstderr: {stderr}"
    );
    stdout
}

fn q(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "''"))
}

async fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(secs);
    while !f() {
        if Instant::now() > until {
            panic!("timed out waiting for: {what}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Retest item 3: with the drive paused from the tray, a save in Notepad
/// uploaded at once. Paused means nothing moves either way: no upload,
/// download or delete; the changes wait, and on resume the usual rules
/// apply, so a file changed on both sides makes a conflict copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_drive_holds_every_change_and_resumes_by_the_usual_rules() {
    if !supported() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let s = service(|c| {
        std::fs::write(c.join("notes.txt"), b"first version").unwrap();
        std::fs::write(c.join("both.txt"), b"both, first").unwrap();
        std::fs::write(c.join("gone.txt"), b"to be deleted").unwrap();
        std::fs::write(c.join("cloud-side.txt"), b"cloud side, first").unwrap();
    })
    .await;
    let id = s.drive().id;
    ps(&format!("(Get-ChildItem -LiteralPath {}).Name", q(&s.local(""))));
    for f in ["notes.txt", "both.txt", "gone.txt", "cloud-side.txt"] {
        ps(&format!("[IO.File]::ReadAllText({}) | Out-Null", q(&s.local(f))));
        wait_for("downloaded", 15, || {
            s.item(f).map(|i| i.local_state) == Some(LocalState::Downloaded)
        })
        .await;
    }
    // Pause from the tray.
    s.call("drive.pause", json!({ "drive_id": id })).await.unwrap();
    // Saved here, as Notepad does (in place), and by replacing the file.
    ps(&format!(
        "[IO.File]::WriteAllText({}, 'saved while paused')",
        q(&s.local("notes.txt"))
    ));
    ps(&format!(
        "Set-Content -NoNewline -LiteralPath {} -Value 'both, here'; [IO.File]::Replace({}, {}, [NullString]::Value)",
        q(&s.local("both.tmp")),
        q(&s.local("both.tmp")),
        q(&s.local("both.txt"))
    ));
    ps(&format!(
        "Set-Content -LiteralPath {} -Value 'made while paused'",
        q(&s.local("new.txt"))
    ));
    ps(&format!("Remove-Item -LiteralPath {}", q(&s.local("gone.txt"))));
    // Changed on the website meanwhile.
    s.put_cloud("both.txt", b"both, on the website");
    s.put_cloud("cloud-side.txt", b"cloud side, second");
    // Everything the service would do in this time: events, the ops
    // loop, open-folder checks, a scan and a "Refresh".
    tokio::time::sleep(Duration::from_secs(4)).await;
    s.d.engine.scan_drive(id).unwrap();
    let _ = s.call("sync", json!({ "drive_id": id })).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(
        s.cloud_file("notes.txt").unwrap(),
        b"first version",
        "uploaded while paused"
    );
    assert_eq!(s.cloud_file("new.txt"), None, "a new file uploaded while paused");
    assert_eq!(s.cloud_file("gone.txt").unwrap(), b"to be deleted");
    assert_eq!(
        std::fs::read(s.local("cloud-side.txt")).unwrap(),
        b"cloud side, first",
        "downloaded while paused"
    );
    assert_eq!(std::fs::read(s.local("both.txt")).unwrap(), b"both, here");

    // Resume: the usual rules.
    s.call("drive.resume", json!({ "drive_id": id })).await.unwrap();
    let _ = s.call("sync", json!({ "drive_id": id })).await;
    wait_for("uploaded after resuming", 30, || {
        s.cloud_file("notes.txt").as_deref() == Some(b"saved while paused".as_slice())
            && s.cloud_file("new.txt").is_some()
    })
    .await;
    wait_for("the cloud change arrives", 30, || {
        std::fs::read(s.local("cloud-side.txt")).ok().as_deref() == Some(b"cloud side, second".as_slice())
    })
    .await;
    // Changed on both sides: the website's version keeps the name, this
    // computer's is kept as a conflict copy.
    wait_for("a conflict copy", 30, || {
        std::fs::read_dir(s.local(""))
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("both (conflict - "))
    })
    .await;
    wait_for("the website's version keeps the name", 30, || {
        std::fs::read(s.local("both.txt")).ok().as_deref() == Some(b"both, on the website".as_slice())
    })
    .await;
    // The delete went to Synclone's Trash; nothing was deleted in the cloud.
    assert_eq!(s.cloud_file("gone.txt").unwrap(), b"to be deleted");
    assert_eq!(s.d.engine.trash_list().unwrap().len(), 1);
}

/// Retest item 2: choosing the Synclone folder on first run failed with
/// "the Synclone service did not start" (log: "moving the Synclone folder:
/// The cloud operation is invalid. (0x8007017C)"). The app stopped the
/// service and started a new one, which found the old one still connected
/// to the folder (D-039). Now the running service moves onto the chosen
/// folder itself: it lets go of the old one first, in the same process.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn choosing_the_folder_on_first_run_moves_the_running_service() {
    if !supported() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tag = format!("{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("svc{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let state = base.join("state");
    std::fs::create_dir_all(&state).unwrap();
    // No clouds yet (an empty rclone config); the current folder is in the
    // test's own space, never the user's default.
    std::fs::write(base.join("rclone.conf"), "").unwrap();
    let first = base.join("C-drive").join("Synclone");
    let chosen = base.join("D-drive").join("Synclone");
    std::fs::write(synclone_daemon::location_file(&state), first.display().to_string()).unwrap();
    let account = format!("test-{tag}");
    // Unregistered when the test ends, passed or failed (finding 11).
    let unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let pipe = format!(r"\\.\pipe\synclone-test-{account}");
    for (k, v) in [
        ("SYNCLONE_STATE_DIR", state.display().to_string()),
        ("SYNCLONE_SOCKET", pipe.clone()),
        ("SYNCLONE_RCLONE_CONFIG", base.join("rclone.conf").display().to_string()),
        ("SYNCLONE_SYNC_ROOT_ACCOUNT", account.clone()),
        ("SYNCLONE_PROVIDER", "native".into()),
    ] {
        std::env::set_var(k, v);
    }
    std::env::remove_var("SYNCLONE_ROOT");
    let service = tokio::spawn(synclone_daemon::run_from_env());
    let call = |m: &'static str, p: Value| {
        let pipe = pipe.clone();
        async move { synclone_daemon::rpc::call(&pipe, m, p, &mut |_| {}).await }
    };
    let pid = std::process::id();
    let t = Instant::now();
    while call("status", json!({})).await.is_err() {
        if service.is_finished() {
            panic!("the service stopped: {:#}", service.await.unwrap().unwrap_err());
        }
        assert!(t.elapsed() < Duration::from_secs(30), "the service never answered");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let registered_at = || {
        synclone_provider_windows::WindowsProvider::registered_path(&account)
            .ok()
            .flatten()
    };
    assert_eq!(registered_at().as_deref(), Some(first.as_path()));
    let r = call("location.set", json!({ "path": chosen.display().to_string() }))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    // The same service answers again, now on the chosen folder.
    let t = Instant::now();
    loop {
        if let Ok(s) = call("settings.get", json!({})).await {
            if s["sync_root"].as_str() == Some(&chosen.display().to_string()) {
                assert!(s["location_error"].is_null(), "{s}");
                break;
            }
            assert!(s["location_error"].is_null(), "{s}");
        }
        assert!(
            t.elapsed() < Duration::from_secs(40),
            "the service did not move to the chosen folder"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(std::process::id(), pid);
    assert_eq!(registered_at().as_deref(), Some(chosen.as_path()));
    assert!(!first.exists(), "the empty previous folder is removed");
    call("shutdown", json!({})).await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(30), service).await;
    assert!(matches!(r, Ok(Ok(Ok(())))), "the service did not stop cleanly: {r:?}");
    // Unregistered before the folder goes: a deleted folder leaves an
    // orphaned record only an administrator can remove (D-044).
    drop(unregister);
    let _ = std::fs::remove_dir_all(&base);
}

/// Finding 2 of the 4 Dec retest: a first start with no settings, on a
/// computer that already had cloud sign-ins in its rclone config, made
/// %USERPROFILE%\Synclone, registered it and imported every cloud as a
/// whole-cloud drive, so the wizard never asked where the folder goes. On
/// any first run nothing is connected and no folder is made or registered
/// until the folder is chosen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_first_run_with_existing_sign_ins_asks_for_the_folder_first() {
    if !supported() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tag = format!("{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("svc{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let state = base.join("state");
    let cloud = base.join("cloud");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(cloud.join("hello.txt"), b"hi").unwrap();
    // A sign-in made before Synclone ever ran (no settings, no state).
    std::fs::write(
        base.join("rclone.conf"),
        format!("[onedrive]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
    // The default folder, in the test's own space (never the user's).
    let default = base.join("home").join("Synclone");
    let chosen = base.join("D-drive").join("Synclone");
    let account = format!("test-{tag}");
    let unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let pipe = format!(r"\\.\pipe\synclone-test-{account}");
    for (k, v) in [
        ("SYNCLONE_STATE_DIR", state.display().to_string()),
        ("SYNCLONE_SOCKET", pipe.clone()),
        ("SYNCLONE_RCLONE_CONFIG", base.join("rclone.conf").display().to_string()),
        ("SYNCLONE_SYNC_ROOT_ACCOUNT", account.clone()),
        ("SYNCLONE_PROVIDER", "native".into()),
        ("SYNCLONE_DEFAULT_ROOT", default.display().to_string()),
    ] {
        std::env::set_var(k, v);
    }
    std::env::remove_var("SYNCLONE_ROOT");
    std::env::remove_var("SYNCLONE_ONLY_REMOTES");
    let service = tokio::spawn(synclone_daemon::run_from_env());
    let call = |m: &'static str, p: Value| {
        let pipe = pipe.clone();
        async move { synclone_daemon::rpc::call(&pipe, m, p, &mut |_| {}).await }
    };
    let t = Instant::now();
    while call("status", json!({})).await.is_err() {
        if service.is_finished() {
            panic!("the service stopped: {:#}", service.await.unwrap().unwrap_err());
        }
        assert!(t.elapsed() < Duration::from_secs(30), "the service never answered");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Give a start-up import every chance to happen.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let registered_at = || {
        synclone_provider_windows::WindowsProvider::registered_path(&account)
            .ok()
            .flatten()
    };
    let drives = call("drive.list", json!({})).await.unwrap();
    let s = call("settings.get", json!({})).await.unwrap();
    let early = (drives.clone(), registered_at(), default.exists());
    assert_eq!(
        early,
        (json!([]), None, false),
        "before the folder is chosen: no drive, no registration, no folder (settings {s})"
    );
    assert_eq!(s["first_run"], true, "{s}");
    assert_eq!(s["sync_root_can_change"], true, "{s}");
    // Adding a cloud is refused until the folder is chosen.
    assert!(call("drive.import", json!({})).await.is_err());
    // The wizard's folder step: another folder.
    let r = call("location.set", json!({ "path": chosen.display().to_string() }))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let t = Instant::now();
    loop {
        if let Ok(s) = call("settings.get", json!({})).await {
            if s["sync_root"].as_str() == Some(&chosen.display().to_string()) && s["first_run"] == false {
                break;
            }
        }
        assert!(
            t.elapsed() < Duration::from_secs(40),
            "the service did not move to the chosen folder"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(registered_at().as_deref(), Some(chosen.as_path()));
    assert!(!default.exists(), "the default folder was never made");
    // Clouds signed in before are connected now, in the chosen folder.
    let t = Instant::now();
    loop {
        let d = call("drive.list", json!({})).await.unwrap();
        if d.as_array().map(|a| a.len()) == Some(1) {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "the existing sign-in was not connected: {d}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    call("shutdown", json!({})).await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(30), service).await;
    assert!(matches!(r, Ok(Ok(Ok(())))), "the service did not stop cleanly: {r:?}");
    std::env::remove_var("SYNCLONE_DEFAULT_ROOT");
    drop(unregister);
    let _ = std::fs::remove_dir_all(&base);
}

/// Finding 3, recovery: an uninstall left this person's registration behind
/// (`Synclone!<SID>!default` on a folder Windows then could not open: "The
/// cloud file provider is not running"). A start on another folder already
/// replaced it; a first run, which registers nothing until the folder is
/// chosen (finding 2), releases it at once: the files are usable and the
/// cloud-only ones gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_registration_is_released_on_a_first_run() {
    if !supported() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tag = format!("{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("svc{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let account = format!("test-{tag}");
    let unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    // What the uninstall left: a registered folder with a cloud-only file
    // in it, from a service that stopped without releasing it.
    let stale = base.join("old").join("Synclone");
    std::fs::create_dir_all(base.join("cloud")).unwrap();
    std::fs::write(base.join("cloud").join("cloud-only.txt"), b"in the cloud").unwrap();
    std::fs::write(
        base.join("rclone.conf"),
        format!(
            "[cloud]
type = alias
remote = {}
",
            base.join("cloud").display()
        ),
    )
    .unwrap();
    let placeholder = stale.join("cloud").join("cloud-only.txt");
    {
        let old = Daemon::start(config(&base, &stale, &account))
            .await
            .expect("the old service starts");
        let run = tokio::spawn(old.clone().run());
        let t = Instant::now();
        while old.engine.drives().unwrap().is_empty() {
            assert!(t.elapsed() < Duration::from_secs(20));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let t = Instant::now();
        while !placeholder.exists() {
            let _ = ps(&format!(
                "Get-ChildItem -LiteralPath {} | Out-Null",
                q(&stale.join("cloud"))
            ));
            assert!(t.elapsed() < Duration::from_secs(20), "the old folder was never listed");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        old.shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(20), run).await;
    }
    assert!(synclone_provider_windows::is_dehydrated(&placeholder));
    assert_eq!(
        synclone_provider_windows::WindowsProvider::registered_path(&account)
            .unwrap()
            .as_deref(),
        Some(stale.as_path())
    );
    // The old service's records went with what the uninstall deleted.
    std::fs::remove_dir_all(base.join("state")).unwrap();
    // A first run (the uninstall deleted Synclone's data), suggesting the
    // same folder: nothing is registered until the folder step, so the
    // stale registration must not wait for it.
    let mut c = config(&base, &stale, &account);
    c.first_run = true;
    let d = Daemon::start(c).await.expect("the service starts");
    assert_eq!(
        synclone_provider_windows::WindowsProvider::registered_path(&account).unwrap(),
        None,
        "the stale registration is removed at once"
    );
    // Listed as a person would see it: the old folder opens, and the drive
    // folder that held only a cloud-only file went with it.
    let listing = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "dir", "/b", "/a"])
        .arg(stale.parent().unwrap())
        .output()
        .unwrap();
    assert!(listing.status.success(), "{}", String::from_utf8_lossy(&listing.stderr));
    assert!(!stale.join("cloud").exists(), "the emptied drive folder is removed");
    assert!(
        !synclone_provider_windows::uninstall::is_placeholder(&stale).unwrap_or(false),
        "the stale folder is an ordinary folder"
    );
    d.shutdown();
    d.release();
    drop(unregister);
    let _ = std::fs::remove_dir_all(&base);
}
