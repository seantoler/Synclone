//! Layer 3 reproductions of what the 4 Dec retest found (D-044). Real sync
//! root, real rclone, real engine; other programs run as separate
//! processes.
#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use synclone_core::*;
use synclone_provider_windows::is_dehydrated;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

/// A copy of cmd.exe under `name` in the test's folder: a program that
/// Windows reports by that name when it reads a file.
fn program_named(h: &H, name: &str) -> PathBuf {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let dir = h.base.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(name);
    std::fs::copy(Path::new(&sys).join(r"System32\cmd.exe"), &exe).unwrap();
    exe
}

/// What `exe` (a cmd.exe copy) reads from `file` (`type` exits 0 even when
/// the read fails, so its output is what counts).
fn read_with(exe: &Path, file: &Path) -> String {
    let out = std::process::Command::new(exe)
        .args(["/d", "/c", "type"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// Finding 7: files downloaded by themselves after a cloud was connected.
/// Programs that read files in the background (here Windows Search's
/// indexer, by its name) must not download a cloud-only file; a program a
/// person opens a file with must, and the download names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn background_readers_do_not_download_and_downloads_name_who_asked() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("report.txt"), b"quarterly numbers").unwrap();
    })
    .await;
    h.poll().await;
    // Open the drive folder, as Explorer does, so its placeholders appear.
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    let file = h.local("report.txt");
    wait_for("the placeholder", 20, || file.exists()).await;
    assert!(is_dehydrated(&file));

    let indexer = program_named(&h, "SearchProtocolHost.exe");
    let read = read_with(&indexer, &file);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        is_dehydrated(&file),
        "Windows Search's indexer downloaded a cloud-only file (it read {read:?})"
    );
    assert!(!read.contains("quarterly"), "the indexer was given the content");
    let acts = h.eng.db.activity(50).unwrap();
    assert!(
        acts.iter().any(|a| a.message.starts_with("Not downloaded: ")
            && a.message.ends_with(" wanted to read report.txt")
            && a.details.as_deref().unwrap_or("").contains("SearchProtocolHost.exe")),
        "Recent activity says what was refused and who asked: {:?}",
        acts.iter().map(|a| (&a.message, &a.details)).collect::<Vec<_>>()
    );

    // A person opening it with an ordinary program downloads it.
    let notepad_like = program_named(&h, "reader.exe");
    assert_eq!(
        read_with(&notepad_like, &file),
        "quarterly numbers",
        "an ordinary program can read it"
    );
    wait_for("downloaded", 15, || {
        h.item("report.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    assert!(!is_dehydrated(&file));
    wait_for("the download in Recent activity", 10, || {
        h.eng
            .db
            .activity(50)
            .unwrap()
            .iter()
            .any(|a| a.message == "Downloaded report.txt" && a.details.as_deref().unwrap_or("").contains("reader.exe"))
    })
    .await;
}

/// Finding 11: a probe left `Synclone!<SID>!test-exitprobe` registered (and
/// a trial `...!trial`). Tests and probes unregister in a `Drop`; what a
/// killed process leaves (any `test-*` account without a live process) is
/// removed by the next run's sweep.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_leftover_probe_registration_is_swept() {
    require_cloud_files!();
    let h = harness().await;
    let root = h.base.join("probe").join("Synclone");
    std::fs::create_dir_all(&root).unwrap();
    let account = format!("test-probe{}", std::process::id());
    // Removed however this test ends (T6 of the 7 Dec retest).
    let _unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&root);
    cfg.account = account.clone();
    let db = std::sync::Arc::new(synclone_core::db::Db::open(&h.base.join("probe").join("state.db")).unwrap());
    let p = synclone_provider_windows::WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    // The probe "is killed": its connection goes, its registration stays.
    p.disconnect();
    drop(p);
    let registered = || {
        synclone_provider_windows::WindowsProvider::registered_path(&account)
            .ok()
            .flatten()
            .is_some()
    };
    assert!(registered(), "the probe's registration is there to sweep");
    let gone = synclone_provider_windows::testing::sweep_test_registrations();
    assert!(gone.contains(&account), "swept {gone:?}");
    assert!(!registered());
    assert!(
        !gone.contains(&h.account),
        "a running test's own registration is never swept"
    );
}

/// Finding 3: the all-users uninstall ran as an administrator who was not
/// the person whose folder it was, and left that person's registration and
/// an unusable folder ("The cloud file provider is not running"). As
/// administrator, Synclone now releases each person's registered folder
/// itself: usable files stay, cloud-only placeholders go, and Windows'
/// record and the Explorer entry are removed. Here on this user's own
/// registration, through the administrator's path (needs elevation: CI).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_administrator_release_leaves_a_usable_folder_and_no_registration() {
    require_cloud_files!();
    if !synclone_provider_windows::uninstall::is_elevated() {
        eprintln!("SKIPPED: releasing as administrator needs an elevated test run (CI runs elevated)");
        return;
    }
    let mut h = harness_with(|c| {
        std::fs::write(c.join("kept.txt"), b"downloaded").unwrap();
        std::fs::write(c.join("cloud-only.txt"), b"in the cloud").unwrap();
    })
    .await;
    h.poll().await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    assert_eq!(std::fs::read(h.local("kept.txt")).unwrap(), b"downloaded");
    wait_for("downloaded", 15, || {
        h.item("kept.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    h.stop();
    let reg = synclone_provider_windows::uninstall::registrations()
        .into_iter()
        .find(|r| r.account == h.account)
        .expect("the test's registration is listed");
    assert_eq!(reg.path.as_deref(), Some(h.root.as_path()));
    let clsid = reg.namespace_clsid.clone().expect("an Explorer entry");
    let entry = format!(r"HKCU:\Software\Classes\CLSID\{clsid}");
    assert_eq!(ps(&format!("Test-Path '{entry}'")), "True");

    let r = synclone_provider_windows::uninstall::release_as_administrator(&reg);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(std::fs::read(h.local("kept.txt")).unwrap(), b"downloaded");
    assert!(!synclone_provider_windows::uninstall::is_placeholder(&h.local("kept.txt")).unwrap());
    assert!(!h.local("cloud-only.txt").exists());
    assert!(synclone_provider_windows::uninstall::registrations()
        .iter()
        .all(|x| x.id != reg.id));
    assert_eq!(
        ps(&format!("Test-Path '{entry}'")),
        "False",
        "the Explorer entry is gone"
    );
    // The folder is an ordinary folder again: listing it works.
    names_of(&h.local(""));
}

fn names_of(dir: &Path) -> String {
    ps(&format!(
        "((Get-ChildItem -LiteralPath {} -Force).Name | Sort-Object) -join ','",
        q(dir)
    ))
}

/// Finding 4: after installing over a registration an uninstall left
/// behind, Explorer's left pane showed a generic icon: the registration
/// still named the removed program for its icon, and Explorer was not told
/// to redraw. Registering again takes the running program's icon and tells
/// Explorer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn registering_over_a_stale_registration_updates_the_icon_and_tells_explorer() {
    require_cloud_files!();
    let h = harness().await;
    let base = h.base.join("icon");
    let root = base.join("Synclone");
    std::fs::create_dir_all(&root).unwrap();
    let account = format!("test-{}-icon", std::process::id());
    let _unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let db = std::sync::Arc::new(synclone_core::db::Db::open(&base.join("state.db")).unwrap());
    let icon_of = |account: &str| {
        let id = format!(
            "{APP_NAME}!{}!{account}",
            synclone_provider_windows::uninstall::current_user_sid().unwrap()
        );
        ps(&format!(
            r"(Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager\{id}').IconResource"
        ))
    };
    // The earlier install's registration: its program is gone.
    {
        let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&root);
        cfg.account = account.clone();
        cfg.icon = base.join("removed").join("Synclone.exe").display().to_string() + ",0";
        let p =
            synclone_provider_windows::WindowsProvider::start(cfg, db.clone(), h.rclone.endpoint().clone()).unwrap();
        p.disconnect();
    }
    assert!(icon_of(&account).contains("removed"), "{}", icon_of(&account));
    let listener = ShellListener::start(&base);
    let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&root);
    cfg.account = account.clone();
    let p = synclone_provider_windows::WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    let exe = std::env::current_exe().unwrap().display().to_string();
    assert!(
        icon_of(&account).to_lowercase().starts_with(&exe.to_lowercase()),
        "the icon is the running program's: {}",
        icon_of(&account)
    );
    wait_for("Explorer told about the folder", 5, || listener.told(&root)).await;
    p.disconnect();
}

/// Finding 14: a folder made directly in the Synclone folder (not in a
/// drive) showed a status icon for 2 to 3 seconds before it went. It is
/// not synced and never shows one; only a drive folder's rename waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_made_in_the_synclone_folder_shows_no_status_icon() {
    require_cloud_files!();
    let h = harness().await;
    let dir = h.root.join("Not a drive");
    ps(&format!("New-Item -ItemType Directory -Path {} | Out-Null", q(&dir)));
    let t = std::time::Instant::now();
    let mut seen = Vec::new();
    while t.elapsed() < Duration::from_millis(2500) {
        let i = explorer_icon(&dir);
        seen.push((t.elapsed().as_millis(), i));
        if i != Icon::Syncing && t.elapsed() > Duration::from_millis(1200) {
            break;
        }
    }
    // No status (Other(9), as for anything outside a drive) or none at all.
    let late: Vec<_> = seen
        .iter()
        .filter(|(ms, i)| *ms > 1000 && *i == Icon::Syncing)
        .collect();
    assert!(late.is_empty(), "sync arrows after a second: {seen:?}");
    // A drive folder renamed in Explorer still renames the drive.
    let renamed = h.root.join("Cloud renamed");
    ps(&format!(
        "Rename-Item -LiteralPath {} -NewName 'Cloud renamed'",
        q(&h.local(""))
    ));
    wait_for("the drive renamed", 10, || {
        h.eng
            .drive(h.d.id)
            .map(|d| d.display_name == "Cloud renamed")
            .unwrap_or(false)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(
        !synclone_provider_windows::attributes(&renamed).unwrap().excluded(),
        "the renamed drive folder is not marked as not synced"
    );
}

/// Deleting a registered folder (a test's temporary folder; a person who
/// deletes their Synclone folder) makes Windows forget the sync root but
/// leaves its record in HKLM: an orphan, which is how the `test-*` records
/// on the development PC came about. Windows then reports no folder, the
/// record still names the old one, and registering again works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_folder_leaves_an_orphan_record_and_registering_again_works() {
    require_cloud_files!();
    let h = harness().await;
    let base = h.base.join("gone");
    let root = base.join("Synclone");
    std::fs::create_dir_all(&root).unwrap();
    // Named so that the sweep of leftovers knows this process owns it: a
    // name it cannot read a process from counts as nobody's, and another
    // test starting in parallel then unregistered it in the middle of this
    // one (seen in CI on 5 Dec).
    let account = format!("test-{}-gone", std::process::id());
    let _unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    // If this test stops between deleting the folder and registering again,
    // the record it leaves can only be removed by an administrator, or by
    // registering once more (which is how `test-gone13812` stayed on the
    // development PC; F2 of the 5 Dec retest). Declared after the guard
    // above, so it runs first: the folder is put back and registered, and
    // the guard above can then unregister it.
    struct Reregister(String, PathBuf, PathBuf, synclone_rclone::Endpoint);
    impl Drop for Reregister {
        fn drop(&mut self) {
            let orphan = synclone_provider_windows::WindowsProvider::registered_path(&self.0)
                .ok()
                .flatten()
                .is_none()
                && synclone_provider_windows::uninstall::registrations()
                    .iter()
                    .any(|r| r.account == self.0);
            if !orphan || std::fs::create_dir_all(&self.1).is_err() {
                return;
            }
            let Ok(db) = synclone_core::db::Db::open(&self.2) else {
                return;
            };
            let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&self.1);
            cfg.account = self.0.clone();
            if let Ok(p) =
                synclone_provider_windows::WindowsProvider::start(cfg, std::sync::Arc::new(db), self.3.clone())
            {
                p.disconnect();
            }
        }
    }
    let _reregister = Reregister(
        account.clone(),
        root.clone(),
        h.base.join("gone-cleanup.db"),
        h.rclone.endpoint().clone(),
    );
    let db = std::sync::Arc::new(synclone_core::db::Db::open(&h.base.join("gone.db")).unwrap());
    let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&root);
    cfg.account = account.clone();
    let p = synclone_provider_windows::WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    p.disconnect();
    drop(p);
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(
        synclone_provider_windows::WindowsProvider::registered_path(&account).unwrap(),
        None,
        "Windows forgets a sync root whose folder is deleted"
    );
    let r = synclone_provider_windows::uninstall::registrations()
        .into_iter()
        .find(|r| r.account == account)
        .expect("the record stays");
    assert_eq!(r.path, Some(root.clone()));
    // Registering again (a reinstall, a first run) works over the orphan.
    std::fs::create_dir_all(&root).unwrap();
    let db = std::sync::Arc::new(synclone_core::db::Db::open(&h.base.join("gone2.db")).unwrap());
    let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(&root);
    cfg.account = account.clone();
    let p = synclone_provider_windows::WindowsProvider::start(cfg, db, h.rclone.endpoint().clone()).unwrap();
    assert_eq!(
        synclone_provider_windows::WindowsProvider::registered_path(&account).unwrap(),
        Some(root)
    );
    p.disconnect();
}
