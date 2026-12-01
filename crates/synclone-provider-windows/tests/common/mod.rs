//! Layer 3 harness (PLAN.md §7): a real sync root registered with
//! Windows, backed by real `rclone rcd` with an `alias` remote onto a temp
//! "cloud" folder, driven with ordinary file APIs from another process.
//!
//! Everything lives under Cargo's per-target temp dir inside the repo
//! (`target/tmp`): Windows refuses sync roots under %TEMP% (D-021). The
//! rclone config is a fresh file there; the user's real one is never read.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use synclone_core::db::Db;
use synclone_core::*;
use synclone_provider_windows::{recycle_bin, WindowsProvider, WindowsProviderConfig};
use synclone_rclone::{ConfigOpts, DaemonConfig, RcloneApi, RcloneDaemon};

pub struct H {
    pub base: PathBuf,
    /// The fake cloud: what the `alias` remote points at.
    pub cloud: PathBuf,
    /// The Synclone folder (sync root).
    pub root: PathBuf,
    pub rclone: Arc<RcloneDaemon>,
    pub eng: Arc<Engine>,
    pub prov: Arc<WindowsProvider>,
    pub d: Drive,
    /// The test's own sync root account (`test-<pid>-<n>`).
    pub account: String,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

static N: AtomicU32 = AtomicU32::new(0);

pub fn rp(s: &str) -> RelPath {
    RelPath::new(s).unwrap()
}

/// Skip (loudly) where Windows has no Cloud Files API, e.g. some CI images.
pub fn cloud_files_supported() -> bool {
    let ok = cloud_filter::root::is_supported().unwrap_or(false);
    if !ok {
        eprintln!("SKIPPED: the Cloud Files API is not available on this machine");
    }
    ok
}

pub async fn harness() -> H {
    harness_with(|_| {}).await
}

pub async fn harness_with(setup_cloud: impl FnOnce(&Path)) -> H {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .with_test_writer()
        .try_init();
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tag = format!("{}-{n}", std::process::id());
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    if n == 0 {
        sweep_leftovers(&tmp);
    }
    let base = tmp.join(format!("w{tag}"));
    let _ = std::fs::remove_dir_all(&base);
    let cloud = base.join("cloud");
    let root = base.join("Synclone");
    let state = base.join("state");
    for p in [&cloud, &root, &state] {
        std::fs::create_dir_all(p).unwrap();
    }
    setup_cloud(&cloud);

    let conf = base.join("rclone.conf");
    std::fs::write(&conf, "").unwrap();
    let mut rc = DaemonConfig::new(synclone_rclone::locate::find_rclone().expect("rclone: run scripts/fetch-rclone"));
    rc.config_file = Some(conf);
    rc.log_file = Some(base.join("rclone.log"));
    let rclone = RcloneDaemon::start(rc).await.expect("rclone starts");
    let client = rclone.client();
    let mut p = Map::new();
    p.insert("remote".into(), Value::String(cloud.display().to_string()));
    client
        .config_create(
            "cloud",
            "alias",
            p,
            &ConfigOpts {
                non_interactive: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let db = Arc::new(Db::open(&state.join("state.db")).unwrap());
    let mut cfg = WindowsProviderConfig::new(&root);
    cfg.account = format!("test-{tag}");
    let account = cfg.account.clone();
    cfg.display_name = format!("Synclone test {tag}");
    cfg.list_wait = Duration::from_secs(15);
    // One registration at a time across the parallel tests.
    static REGISTER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let prov = {
        let _g = REGISTER.lock().unwrap_or_else(|e| e.into_inner());
        Arc::new(
            WindowsProvider::start(cfg, db.clone(), rclone.endpoint().clone())
                .unwrap_or_else(|e| panic!("sync root registers: {e:#}")),
        )
    };
    let settings = EngineSettings {
        debounce_ms: 300,
        open_retry_ms: 500,
        backoff_base_ms: 300,
        backoff_max_ms: 2_000,
        ..Default::default()
    };
    let eng = Engine::new(
        db,
        client as Arc<dyn RcloneApi>,
        prov.clone() as Arc<dyn synclone_core::Provider>,
        Arc::new(SystemClock),
        settings,
        state,
    );
    let d = eng.connect_remote("cloud", Some("Cloud")).await.unwrap();
    let mut tasks = Vec::new();
    let mut rx = prov.take_events().unwrap();
    let e = eng.clone();
    tasks.push(tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if let Err(err) = e.handle_event(ev.clone()) {
                eprintln!("event {ev:?}: {err:#}");
            }
        }
    }));
    let e = eng.clone();
    tasks.push(tokio::spawn(async move {
        loop {
            match e.run_due().await {
                Ok(r) if r.executed > 0 => continue,
                Ok(_) => {}
                Err(err) => eprintln!("ops: {err:#}"),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }));
    H {
        base,
        cloud,
        root,
        rclone,
        eng,
        prov,
        d,
        account,
        tasks,
    }
}

/// Remove what earlier test processes could not: their directories (files
/// still open when they dropped) and their sync root registrations. Only
/// `w<pid>-<n>` folders in Cargo's temp dir and `Synclone` roots with a
/// `test-<pid>-<n>` account, and only when that process is gone.
fn sweep_leftovers(tmp: &Path) {
    let dead = |pid: u32| pid != std::process::id() && !process_alive(pid);
    let pid_of = |s: &str| s.split('-').next().and_then(|p| p.parse::<u32>().ok());
    if let Ok(roots) = cloud_filter::root::active_roots() {
        for r in roots {
            let id = r.id();
            // `provider!sid!account`; other apps' roots may use any format.
            let s = id.to_os_string().to_string_lossy().to_string();
            let mut parts = s.split('!');
            let (provider, account) = (parts.next().unwrap_or(""), parts.nth(1).unwrap_or(""));
            if provider == APP_NAME {
                if let Some(pid) = account.strip_prefix("test-").and_then(pid_of) {
                    if dead(pid) {
                        let _ = id.unregister();
                    }
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(tmp) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if let Some(pid) = name.strip_prefix('w').and_then(pid_of) {
                if dead(pid) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }
    // Recycle Bin entries earlier runs left: only those that came from a
    // `w<pid>-<n>` folder of a finished run here (the user's own are never
    // matched).
    if let Ok(entries) = recycle_bin::entries_under(tmp) {
        for e in entries {
            // `entries_under` matched the prefix (ignoring case); the first
            // folder below it names the run.
            let o = e.original.display().to_string().replace('/', "\\");
            let t = tmp.display().to_string().replace('/', "\\");
            let below = o.get(t.trim_end_matches('\\').len()..).unwrap_or("");
            let top = below
                .trim_start_matches('\\')
                .split('\\')
                .next()
                .unwrap_or("")
                .to_string();
            if let Some(pid) = top.strip_prefix('w').and_then(pid_of) {
                // A live process with that ID that started after the delete
                // is a reused ID, not the run that made the entry.
                if dead(pid) || (pid != std::process::id() && started_after(pid, e.deleted)) {
                    let _ = recycle_bin::purge(&e);
                }
            }
        }
    }
}

/// Remove this test's own Recycle Bin entries (anything deleted from
/// inside its folder), so test runs leave the bin as they found it.
pub fn purge_own_recycle_bin_entries(base: &Path) {
    match recycle_bin::entries_under(base) {
        Ok(entries) => {
            for e in entries {
                if let Err(err) = recycle_bin::purge(&e) {
                    eprintln!("removing a test's Recycle Bin entry: {err:#}");
                }
            }
        }
        Err(err) => eprintln!("reading the Recycle Bin: {err:#}"),
    }
}

/// Whether process `pid` started after `filetime` (100 ns since 1601).
fn started_after(pid: u32, filetime: i64) -> bool {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok();
        let _ = CloseHandle(h);
        let created = ((c.dwHighDateTime as i64) << 32) | c.dwLowDateTime as i64;
        ok && created > filetime
    }
}

fn process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok();
        let _ = CloseHandle(h);
        ok && code == STILL_ACTIVE.0 as u32
    }
}

impl Drop for H {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        if let Err(e) = self.prov.unregister() {
            eprintln!("unregistering the test sync root: {e:#}");
        }
        purge_own_recycle_bin_entries(&self.base);
        // Inside target/tmp only.
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl H {
    /// Stop the engine's background work and disconnect the provider, as
    /// when the service quits. The registration stays.
    pub fn stop(&mut self) {
        for t in self.tasks.drain(..) {
            t.abort();
        }
        self.prov.disconnect();
    }

    /// A second cloud drive, `name`, on its own fake cloud folder
    /// (`base/cloud-<name>`). Returns the drive and that folder.
    pub async fn add_drive(&self, name: &str) -> (Drive, PathBuf) {
        let cloud = self.base.join(format!("cloud-{name}"));
        std::fs::create_dir_all(&cloud).unwrap();
        let remote = format!("cloud{}", name.to_lowercase());
        let mut p = Map::new();
        p.insert("remote".into(), Value::String(cloud.display().to_string()));
        self.rclone
            .client()
            .config_create(
                &remote,
                "alias",
                p,
                &ConfigOpts {
                    non_interactive: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let d = self.eng.connect_remote(&remote, Some(name)).await.unwrap();
        (d, cloud)
    }

    /// Path of `p` inside drive `d`'s folder.
    pub fn local_in(&self, d: &Drive, p: &str) -> PathBuf {
        let mut x = self.root.join(&d.display_name);
        for s in p.split('/').filter(|s| !s.is_empty()) {
            x.push(s);
        }
        x
    }

    /// Path of `p` inside the drive folder.
    pub fn local(&self, p: &str) -> PathBuf {
        let mut x = self.root.join(&self.d.display_name);
        for s in p.split('/').filter(|s| !s.is_empty()) {
            x.push(s);
        }
        x
    }
    pub fn cloud_path(&self, p: &str) -> PathBuf {
        let mut x = self.cloud.clone();
        for s in p.split('/').filter(|s| !s.is_empty()) {
            x.push(s);
        }
        x
    }
    pub fn put_cloud(&self, p: &str, data: &[u8]) {
        let path = self.cloud_path(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
    }
    pub fn cloud_file(&self, p: &str) -> Option<Vec<u8>> {
        std::fs::read(self.cloud_path(p)).ok()
    }
    pub async fn poll(&self) {
        self.eng.poll_drive(self.d.id).await.unwrap();
    }
    pub fn item(&self, p: &str) -> Option<synclone_core::db::Item> {
        self.eng.db.item(self.d.id, &rp(p)).unwrap()
    }
    pub fn status(&self, p: &str) -> LocalStatus {
        self.prov.local_status(&self.d, &rp(p)).unwrap()
    }
    /// Every file in the fake cloud with its size and mtime.
    pub fn cloud_snapshot(&self) -> Vec<(String, u64, std::time::SystemTime)> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, u64, std::time::SystemTime)>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let m = e.metadata().unwrap();
                let rel = e.path().strip_prefix(base).unwrap().display().to_string();
                if m.is_dir() {
                    out.push((rel + "/", 0, m.modified().unwrap()));
                    walk(&e.path(), base, out);
                } else {
                    out.push((rel, m.len(), m.modified().unwrap()));
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.cloud, &self.cloud, &mut v);
        v.sort();
        v
    }
}

/// Run PowerShell in a separate process, as a user's program would act.
pub fn ps(script: &str) -> String {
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

/// A path quoted for PowerShell.
pub fn q(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "''"))
}

pub async fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(secs);
    while !f() {
        if Instant::now() > until {
            panic!("timed out waiting for: {what}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The status icon Explorer draws for `p`: the Shell's
/// `System.StorageProviderState` ("property for the cloud file state icon",
/// propkey.h), read from another process as Explorer does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// No status icon at all.
    None,
    /// The cloud: available when online.
    Cloud,
    /// Outlined green tick: available on this device.
    Tick,
    /// Solid green tick: always keep on this device.
    Pinned,
    /// Sync arrows (pending upload, download, transferring).
    Syncing,
    Error,
    Other(u32),
}

pub fn explorer_icon(p: &Path) -> Icon {
    // The Shell wants backslashes throughout.
    let p = PathBuf::from(p.display().to_string().replace('/', "\\"));
    let p = p.as_path();
    let parent = p.parent().unwrap();
    let name = p.file_name().unwrap().to_string_lossy().to_string();
    let v = ps(&format!(
        "$sh = New-Object -ComObject Shell.Application; $f = $sh.NameSpace({}); $i = $f.ParseName('{}'); \
         $i.ExtendedProperty('System.StorageProviderState')",
        q(parent),
        name.replace('\'', "''")
    ));
    match v.trim() {
        "" | "0" => Icon::None,
        "1" => Icon::Cloud,
        "2" => Icon::Tick,
        "3" => Icon::Pinned,
        "4" | "5" | "6" => Icon::Syncing,
        "7" => Icon::Error,
        other => Icon::Other(other.parse().unwrap_or(u32::MAX)),
    }
}
