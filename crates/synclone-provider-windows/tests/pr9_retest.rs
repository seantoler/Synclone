//! Layer 3 reproductions of what the retest of PR #9 found (1 Dec, D-039).
//! Real sync root, real rclone, real engine; user actions run in a
//! separate PowerShell process. Icons are read the way Explorer reads them
//! ([`explorer_icon`]); what Explorer is told is read with a Shell change
//! listener ([`ShellListener`]).
#![cfg(windows)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::*;
use synclone_core::*;
use synclone_provider_windows::{is_dehydrated, is_pinned, WindowsProvider, WindowsProviderConfig};

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

fn names(dir: &Path) -> String {
    ps(&format!(
        "((Get-ChildItem -LiteralPath {} -Force).Name | Sort-Object) -join ','",
        q(dir)
    ))
}

async fn wait_icon(what: &str, p: &Path, want: Icon, secs: u64) {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let now = explorer_icon(p);
        if now == want {
            return;
        }
        if std::time::Instant::now() > until {
            panic!(
                "{what}: Explorer shows {now:?} for {}, expected {want:?} (attributes {:?})",
                p.display(),
                synclone_provider_windows::attributes(p).map(|a| format!("{:#x}", a.0)),
            );
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Explorer's drag and drop (the Shell's copy engine), from another process.
fn copy_here(src: &Path, dest_dir: &Path, done: &Path) {
    let r = ps(&format!(
        "$sh = New-Object -ComObject Shell.Application; $f = $sh.NameSpace({}); $f.CopyHere({}, 1556); \
         $t = [DateTime]::Now; while (-not (Test-Path -LiteralPath {}) -and ([DateTime]::Now - $t).TotalSeconds -lt 30) {{ Start-Sleep -Milliseconds 200 }}; \
         Start-Sleep -Milliseconds 1500; Test-Path -LiteralPath {}",
        q(dest_dir),
        q(src),
        q(done),
        q(done)
    ));
    assert_eq!(r, "True", "copying {}", src.display());
}

/// Retest item 4: files added to a drive ended up "Always keep on this
/// device" (solid tick) after they uploaded. Windows copies a file's pin
/// attribute along with it: a file from a folder kept on the device (a
/// OneDrive-backed Desktop or Documents, say) arrives pinned, and one from
/// a freed folder arrives marked "Free up space". Synclone kept whatever
/// came. A file added to a drive is an ordinary download.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_added_from_a_kept_or_freed_folder_are_ordinary_downloads() {
    require_cloud_files!();
    let h = harness().await;
    names(&h.local(""));
    std::fs::create_dir_all(h.local("Docs")).unwrap();
    let outside = h.base.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("kept.txt"), b"from a folder kept on this device").unwrap();
    std::fs::write(outside.join("freed.txt"), b"from a freed folder").unwrap();
    std::fs::write(outside.join("moved.txt"), b"moved in").unwrap();
    ps(&format!(
        "attrib +P {}; attrib +U {}; attrib +P {}",
        q(&outside.join("kept.txt")),
        q(&outside.join("freed.txt")),
        q(&outside.join("moved.txt"))
    ));
    // Dragged in (copied by the Shell), and moved in.
    copy_here(&outside.join("kept.txt"), &h.local("Docs"), &h.local("Docs/kept.txt"));
    copy_here(&outside.join("freed.txt"), &h.local("Docs"), &h.local("Docs/freed.txt"));
    ps(&format!(
        "Move-Item -LiteralPath {} -Destination {}",
        q(&outside.join("moved.txt")),
        q(&h.local("moved.txt"))
    ));
    wait_for("uploaded", 30, || {
        h.cloud_file("Docs/kept.txt").is_some()
            && h.cloud_file("Docs/freed.txt").is_some()
            && h.cloud_file("moved.txt").is_some()
    })
    .await;
    for p in ["Docs/kept.txt", "Docs/freed.txt", "moved.txt"] {
        wait_icon("an added file after uploading", &h.local(p), Icon::Tick, 20).await;
        assert!(!is_pinned(&h.local(p)), "{p} is pinned");
        assert!(!is_dehydrated(&h.local(p)), "{p} was freed");
    }
    wait_icon("its folder", &h.local("Docs"), Icon::Tick, 20).await;
    // In a folder the user keeps on this device ("Always keep on this
    // device" sets the folder and everything in it), new files are kept too.
    ps(&format!(
        "attrib -U +P {} /S /D; attrib -U +P {}",
        q(&h.local("Docs").join("*")),
        q(&h.local("Docs"))
    ));
    wait_icon("kept folder", &h.local("Docs"), Icon::Pinned, 20).await;
    std::fs::write(outside.join("plain.txt"), b"plain").unwrap();
    copy_here(&outside.join("plain.txt"), &h.local("Docs"), &h.local("Docs/plain.txt"));
    wait_for("uploaded", 30, || h.cloud_file("Docs/plain.txt").is_some()).await;
    wait_icon(
        "a new file in a kept folder",
        &h.local("Docs/plain.txt"),
        Icon::Pinned,
        20,
    )
    .await;
}

/// Retest item 2: choosing the Synclone folder on first run failed with
/// "moving the Synclone folder: The cloud operation is invalid
/// (0x8007017C)". Windows refuses to move the registration while another
/// process is still connected to the old folder. The service stopping for
/// the move dropped its pipe at once but kept the folder for about two
/// seconds more (measured: 90 ms and 1.8 s), and the app started the new
/// one after 0.5 s. Starting must wait for the old one to let go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_folder_is_taken_over_once_the_old_service_lets_go() {
    require_cloud_files!();
    let h = harness().await;
    let account = format!("{}-moved", h.account);
    // Removed however this test ends (T6 of the 7 Dec retest).
    let _unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let start = |root: &Path| {
        let mut cfg = WindowsProviderConfig::new(root);
        cfg.account = account.clone();
        cfg.display_name = format!("Synclone test {account}");
        WindowsProvider::start(
            cfg,
            Arc::new(synclone_core::db::Db::open_in_memory().unwrap()),
            h.rclone.endpoint().clone(),
        )
    };
    let old_root = h.base.join("C-drive").join("Synclone");
    let new_root = h.base.join("D-drive").join("Synclone");
    // The old service, still connected for two more seconds.
    let old = Arc::new(start(&old_root).unwrap());
    let o = old.clone();
    let letting_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        synclone_core::Provider::disconnect(o.as_ref());
    });
    let new = start(&new_root);
    letting_go.join().unwrap();
    let new = new.unwrap_or_else(|e| panic!("the new folder could not be set up: {e:#}"));
    let at = cloud_filter::root::active_roots()
        .unwrap()
        .into_iter()
        .find(|r| {
            r.id()
                .to_os_string()
                .to_string_lossy()
                .ends_with(&format!("!{account}"))
        })
        .map(|r| r.path());
    assert_eq!(at.as_deref(), Some(new_root.as_path()));
    new.unregister().unwrap();
}

/// Whether `f` holds within `secs` seconds.
async fn within(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        if std::time::Instant::now() > until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    true
}

// ------------------------------------------------------------------
// What Explorer is told (retest item 5)
// ------------------------------------------------------------------

/// Retest item 5: status icons changed only after F5. A folder made
/// directly in the Synclone folder kept its sync arrows, a disconnected
/// drive's folder its old icon, and a reconnected drive's folder showed
/// none. Windows does not tell Explorer when a provider changes a pin or
/// in-sync state; the provider must.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explorer_is_told_about_every_status_change() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("kept.txt"), b"kept").unwrap();
    })
    .await;
    names(&h.local(""));
    let listener = ShellListener::start(&h.root);

    // A folder made directly in the Synclone folder: no cloud.
    ps(&format!(
        "New-Item -ItemType Directory -Path {} | Out-Null",
        q(&h.root.join("Mine"))
    ));
    wait_icon("a folder in no cloud", &h.root.join("Mine"), Icon::Other(9), 15).await;
    assert!(
        within(10, || listener.told(&h.root.join("Mine"))).await,
        "Explorer told about the folder in no cloud: not told; heard {}",
        listener.dump()
    );

    // A new file, once uploaded.
    std::fs::write(h.base.join("new.txt"), b"new").unwrap();
    ps(&format!(
        "Copy-Item -LiteralPath {} -Destination {}",
        q(&h.base.join("new.txt")),
        q(&h.local("new.txt"))
    ));
    wait_for("uploaded", 20, || h.cloud_file("new.txt").is_some()).await;
    wait_icon("uploaded", &h.local("new.txt"), Icon::Tick, 15).await;
    assert!(
        within(10, || listener.told(&h.local("new.txt"))).await,
        "Explorer told about the uploaded file: not told; heard {}",
        listener.dump()
    );

    // Disconnect: the drive's folder and its kept files show no status.
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("kept.txt"))
    ));
    wait_for("downloaded", 10, || {
        h.item("kept.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    listener.seen.lock().unwrap().clear();
    h.eng.disconnect(h.d.id, false).await.unwrap();
    wait_icon("disconnected", &h.local(""), Icon::Other(9), 15).await;
    assert!(
        within(10, || {
            listener.told(&h.local("")) && listener.told(&h.local("kept.txt"))
        })
        .await,
        "Explorer told about the disconnected drive's folder: not told; heard {}",
        listener.dump()
    );

    // Connect again: the folder's icon comes back.
    listener.seen.lock().unwrap().clear();
    h.eng.reconnect(h.d.id).await.unwrap();
    h.poll().await;
    wait_icon("reconnected", &h.local("kept.txt"), Icon::Tick, 20).await;
    assert!(
        within(10, || {
            listener.told(&h.local("")) && listener.told(&h.local("kept.txt"))
        })
        .await,
        "Explorer told about the reconnected drive's folder: not told; heard {}",
        listener.dump()
    );
}
