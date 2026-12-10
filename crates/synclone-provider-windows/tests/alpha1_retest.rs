//! Layer 3 reproductions of what the 0.1.0-alpha.1 retest found (1 Dec,
//! D-038). Real sync root, real rclone, real engine; user actions run in a
//! separate PowerShell process. Icons are read the way Explorer reads them:
//! the Shell's `System.StorageProviderState` ([`explorer_icon`]).
#![cfg(windows)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use synclone_core::*;
use synclone_provider_windows::{is_dehydrated, is_pinned, WindowsProvider};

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

async fn wait_icon(what: &str, p: &Path, want: Icon, secs: u64) {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let now = explorer_icon(p);
        if now == want {
            return;
        }
        if std::time::Instant::now() > until {
            panic!(
                "{what}: Explorer shows {now:?} for {}, expected {want:?} (attributes {:?}, in sync {:?})",
                p.display(),
                synclone_provider_windows::attributes(p),
                synclone_provider_windows::in_sync(p)
            );
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// `CfDehydratePlaceholder` from another program, as Storage Sense or a
/// cleanup tool would ask. Returns the HRESULT (0: freed).
fn dehydrate_from_another_process(p: &Path) -> String {
    let script = format!(
        "Add-Type -TypeDefinition @'\n\
using System; using System.Runtime.InteropServices; using Microsoft.Win32.SafeHandles;\n\
public static class Cf {{\n\
  [DllImport(\"cldapi.dll\")] public static extern int CfDehydratePlaceholder(SafeFileHandle h, long off, long len, int flags, IntPtr ov);\n\
  [DllImport(\"kernel32.dll\", SetLastError=true, CharSet=CharSet.Unicode)] public static extern SafeFileHandle CreateFileW(string n, uint a, uint s, IntPtr sa, uint d, uint f, IntPtr t);\n\
}}\n\
'@\n\
$h = [Cf]::CreateFileW({}, [uint32]3221225472, 7, [IntPtr]::Zero, 3, 0x00100000, [IntPtr]::Zero)\n\
if ($h.IsInvalid) {{ 'open failed ' + [Runtime.InteropServices.Marshal]::GetLastWin32Error() }} else {{ '{{0:X8}}' -f [Cf]::CfDehydratePlaceholder($h, 0, -1, 0, [IntPtr]::Zero); $h.Close() }}",
        q(p)
    );
    ps(&script)
}

/// Retest item 5: opening a cloud-only file, or adding a new one, leaves an
/// ordinary download (outlined green tick), not "Always keep on this
/// device". Only the user's own choice pins, and it sticks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opening_or_adding_a_file_leaves_an_ordinary_download() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("docs")).unwrap();
        std::fs::write(c.join("docs/report.txt"), b"the report").unwrap();
        std::fs::write(c.join("docs/kept.txt"), b"kept by the user").unwrap();
    })
    .await;
    names(&h.local("docs"));
    let report = h.local("docs/report.txt");
    wait_icon("cloud-only", &report, Icon::Cloud, 10).await;
    assert_eq!(ps(&format!("[IO.File]::ReadAllText({})", q(&report))), "the report");
    wait_for("recorded as downloaded", 10, || {
        h.item("docs/report.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    wait_icon("opened", &report, Icon::Tick, 10).await;
    assert!(!is_pinned(&report));

    let outside = h.base.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("new.txt"), b"written here").unwrap();
    copy_here(&outside.join("new.txt"), &h.local("docs"), &h.local("docs/new.txt"));
    wait_for("uploaded", 20, || h.cloud_file("docs/new.txt").is_some()).await;
    wait_icon("uploaded", &h.local("docs/new.txt"), Icon::Tick, 15).await;
    assert!(!is_pinned(&h.local("docs/new.txt")));

    // The user's own "Always keep on this device" pins, and stays.
    ps(&format!("attrib +P {}", q(&h.local("docs/kept.txt"))));
    wait_for("kept downloaded", 20, || !is_dehydrated(&h.local("docs/kept.txt"))).await;
    wait_icon("kept", &h.local("docs/kept.txt"), Icon::Pinned, 15).await;
    // A new version from the cloud keeps the user's choice.
    h.put_cloud("docs/kept.txt", b"kept, second version");
    h.poll().await;
    wait_for("new version", 20, || {
        std::fs::read(h.local("docs/kept.txt")).ok().as_deref() == Some(b"kept, second version".as_slice())
    })
    .await;
    wait_icon("kept after an update", &h.local("docs/kept.txt"), Icon::Pinned, 15).await;
}

/// Retest item 5, the other half: downloads that are not pinned are still
/// never freed by Windows on its own (PLAN.md §3.1; D-038). The sync root
/// does not allow automatic dehydration, and a request from another
/// program is refused unless the user chose "Free up space".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_stay_without_being_pinned() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("song.mp3"), vec![5u8; 200_000]).unwrap();
    })
    .await;
    assert!(!WindowsProvider::auto_dehydration_allowed(&h.account).unwrap());
    names(&h.local(""));
    let song = h.local("song.mp3");
    ps(&format!("[IO.File]::ReadAllBytes({}) | Out-Null", q(&song)));
    wait_for("downloaded", 10, || {
        h.item("song.mp3").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    assert!(!is_pinned(&song));
    let r = dehydrate_from_another_process(&song);
    assert_ne!(r, "00000000", "another program freed a download");
    assert!(!is_dehydrated(&song), "{r}");
    // With Synclone not running, nobody can answer Windows' question, and
    // the file must stay as well.
    let mut h = h;
    h.stop();
    let r = dehydrate_from_another_process(&song);
    eprintln!("with Synclone stopped: {r}");
    assert!(!is_dehydrated(&song), "freed while Synclone was stopped: {r}");
}

/// Retest bug 3, folders: after its files uploaded (OneDrive), and after
/// "Free up space", a folder showed no status icon. A file Synclone never
/// syncs (Thumbs.db, desktop.ini) stayed an ordinary file with sync arrows,
/// and Explorer then shows nothing for the folder holding it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folders_show_their_icon_after_uploading_and_freeing() {
    require_cloud_files!();
    let h = harness().await;
    let outside = h.base.join("outside");
    std::fs::create_dir_all(outside.join("Holiday")).unwrap();
    std::fs::write(outside.join("Holiday/beach.jpg"), vec![1u8; 300_000]).unwrap();
    std::fs::write(outside.join("Holiday/song.mp3"), vec![2u8; 100_000]).unwrap();
    std::fs::write(outside.join("Holiday/Thumbs.db"), b"thumbs").unwrap();
    std::fs::write(outside.join("Holiday/desktop.ini"), b"[.ShellClassInfo]").unwrap();
    copy_here(&outside.join("Holiday"), &h.local(""), &h.local("Holiday/song.mp3"));
    wait_for("uploaded", 30, || {
        h.cloud_file("Holiday/beach.jpg").is_some() && h.cloud_file("Holiday/song.mp3").is_some()
    })
    .await;
    assert!(h.cloud_file("Holiday/Thumbs.db").is_none());
    wait_icon("never synced", &h.local("Holiday/Thumbs.db"), Icon::Other(9), 15).await;
    wait_icon("never synced", &h.local("Holiday/desktop.ini"), Icon::Other(9), 15).await;
    wait_icon("uploaded", &h.local("Holiday/beach.jpg"), Icon::Tick, 15).await;
    wait_icon("folder after uploading", &h.local("Holiday"), Icon::Tick, 15).await;
    // "Free up space" on the folder.
    ps(&format!(
        "attrib +U -P {} /S /D; attrib +U -P {}",
        q(&h.local("Holiday").join("*")),
        q(&h.local("Holiday"))
    ));
    wait_for("freed", 20, || {
        is_dehydrated(&h.local("Holiday/beach.jpg")) && is_dehydrated(&h.local("Holiday/song.mp3"))
    })
    .await;
    wait_icon("folder after freeing", &h.local("Holiday"), Icon::Cloud, 20).await;
    assert_eq!(std::fs::read(h.local("Holiday/Thumbs.db")).unwrap(), b"thumbs");
}

/// Retest bug 3, things that belong to no cloud: a folder made at the top
/// of the Synclone folder, and a disconnected drive's kept files, showed
/// sync arrows. They show no sync status; connecting again restores it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn items_outside_any_drive_show_no_sync_status() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("kept.txt"), b"kept").unwrap();
        std::fs::write(c.join("online.txt"), b"online").unwrap();
    })
    .await;
    names(&h.local(""));
    let outside = h.base.join("outside");
    std::fs::create_dir_all(outside.join("My stuff/inner")).unwrap();
    std::fs::write(outside.join("My stuff/a.txt"), b"a").unwrap();
    std::fs::write(outside.join("My stuff/inner/b.txt"), b"b").unwrap();
    std::fs::write(outside.join("loose.txt"), b"loose").unwrap();
    ps(&format!(
        "Move-Item -LiteralPath {} -Destination {}; Copy-Item -LiteralPath {} -Destination {}",
        q(&outside.join("My stuff")),
        q(&h.root.join("My stuff")),
        q(&outside.join("loose.txt")),
        q(&h.root.join("loose.txt"))
    ));
    for p in ["My stuff", "My stuff/a.txt", "My stuff/inner/b.txt", "loose.txt"] {
        wait_icon("outside any drive", &h.root.join(p), Icon::Other(9), 15).await;
    }
    assert_eq!(std::fs::read(h.root.join("My stuff/inner/b.txt")).unwrap(), b"b");

    // A disconnected drive's kept files.
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("kept.txt"))
    ));
    wait_for("downloaded", 10, || {
        h.item("kept.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    h.eng.disconnect(h.d.id, false).await.unwrap();
    assert_eq!(std::fs::read(h.local("kept.txt")).unwrap(), b"kept");
    wait_icon("disconnected, kept", &h.local("kept.txt"), Icon::Other(9), 15).await;
    wait_icon("disconnected folder", &h.local(""), Icon::Other(9), 15).await;
    // Connected again: synced as before.
    h.eng.reconnect(h.d.id).await.unwrap();
    h.poll().await;
    wait_for("cloud-only file back", 20, || h.local("online.txt").exists()).await;
    wait_icon("reconnected", &h.local("kept.txt"), Icon::Tick, 20).await;
    wait_icon("reconnected", &h.local("online.txt"), Icon::Cloud, 20).await;
    assert!(h.eng.trash_list().unwrap().is_empty());
}

/// Found while reproducing bug 3: a folder moved in from elsewhere on the
/// same disk (one rename, as a drag in Explorer is) uploads its contents
/// right away, and shows in sync.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_moved_in_from_the_same_disk_uploads_at_once() {
    require_cloud_files!();
    let h = harness().await;
    names(&h.local(""));
    let outside = h.base.join("outside");
    std::fs::create_dir_all(outside.join("Album/Disc 2")).unwrap();
    std::fs::write(outside.join("Album/one.mp3"), b"one").unwrap();
    std::fs::write(outside.join("Album/Disc 2/two.mp3"), b"two").unwrap();
    ps(&format!(
        "Move-Item -LiteralPath {} -Destination {}",
        q(&outside.join("Album")),
        q(&h.local("Album"))
    ));
    wait_for("uploaded without waiting for a scan", 15, || {
        h.cloud_file("Album/one.mp3").is_some() && h.cloud_file("Album/Disc 2/two.mp3").is_some()
    })
    .await;
    for p in ["Album/one.mp3", "Album/Disc 2/two.mp3", "Album/Disc 2", "Album"] {
        wait_icon("moved in", &h.local(p), Icon::Tick, 15).await;
    }
}

/// Retest bug 3, Drime: after the conflict test the file and its conflict
/// copy stayed on sync arrows. Drime keeps no hashes or times, and Explorer
/// holds files open while it previews them. Both must end in sync.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_conflict_on_a_drime_like_drive_ends_in_sync() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("Test file for Synclone.txt"), b"cloud v1").unwrap();
    })
    .await;
    // Compare as on Drime: no hash, no kept times.
    let mut d = h.eng.drive(h.d.id).unwrap();
    d.hash_type = None;
    d.keeps_mod_times = false;
    h.eng.db.update_drive(&d).unwrap();
    names(&h.local(""));
    let file = h.local("Test file for Synclone.txt");
    ps(&format!("[IO.File]::ReadAllText({}) | Out-Null", q(&file)));
    wait_for("downloaded", 15, || {
        h.item("Test file for Synclone.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    // The two edits must both fall after the last look at the file: a look
    // still waiting from the download that ran between them found the cloud
    // changed and this copy not, and rightly downloaded the cloud's version
    // first, so there was no conflict to see (CI on #29, 10 Dec).
    wait_for("no step waiting", 15, || h.eng.db.ops(None).unwrap().is_empty()).await;
    h.put_cloud("Test file for Synclone.txt", b"cloud v2, edited on the website");
    ps(&format!("[IO.File]::WriteAllText({}, 'edited here')", q(&file)));
    let mut reader = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "$f = [IO.File]::Open({}, 'Open', 'Read', 'ReadWrite'); Start-Sleep -Seconds 6; $f.Close()",
                q(&file)
            ),
        ])
        .spawn()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.poll().await;
    let _ = reader.wait();
    // As `wait_for`, but saying what the engine was doing if it times out
    // (it did once in CI on 5 Dec, with nothing to go on).
    let waiting = std::time::Instant::now();
    while std::fs::read(&file).ok().as_deref() != Some(b"cloud v2, edited on the website".as_slice()) {
        assert!(
            waiting.elapsed() < Duration::from_secs(30),
            "timed out waiting for: the cloud version takes the name. The file holds {:?}; the cloud holds {:?}; steps: {:?}; Recent activity: {:?}",
            std::fs::read(&file).map(|b| String::from_utf8_lossy(&b).to_string()),
            h.cloud_file("Test file for Synclone.txt").map(|b| String::from_utf8_lossy(&b).to_string()),
            h.eng
                .db
                .ops(None)
                .unwrap()
                .iter()
                .map(|o| format!("{} {} {} tries {} {:?}", o.kind, o.path, o.state, o.attempts, o.last_error))
                .collect::<Vec<_>>(),
            h.eng
                .db
                .activity(50)
                .unwrap()
                .iter()
                .rev()
                .map(|a| (a.message.clone(), a.details.clone()))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let copy = std::fs::read_dir(h.local(""))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().contains("(conflict - "))
        .expect("a conflict copy");
    // The daemon's scan runs every minute; run it as it would.
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        h.eng.scan_drive(h.d.id).unwrap();
    }
    wait_icon("the file", &file, Icon::Tick, 20).await;
    wait_icon("its conflict copy", &copy, Icon::Tick, 20).await;
}

/// Retest item 8 (1 Dec): the Synclone folder chosen on first run. The
/// service starts on the new folder: Windows' registration moves there,
/// and the default folder, still empty, goes. A folder with anything in it
/// is never removed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starting_on_a_newly_chosen_folder_moves_the_registration() {
    require_cloud_files!();
    let h = harness().await;
    let account = format!("{}-moved", h.account);
    // Removed however this test ends (T6 of the 7 Dec retest).
    let _unregister = synclone_provider_windows::testing::UnregisterOnDrop(account.clone());
    let registered_at = |account: &str| {
        cloud_filter::root::active_roots()
            .unwrap()
            .into_iter()
            .find(|r| {
                r.id()
                    .to_os_string()
                    .to_string_lossy()
                    .ends_with(&format!("!{account}"))
            })
            .map(|r| r.path())
    };
    let start = |root: &Path| {
        let mut cfg = synclone_provider_windows::WindowsProviderConfig::new(root);
        cfg.account = account.clone();
        cfg.display_name = format!("Synclone test {account}");
        WindowsProvider::start(
            cfg,
            std::sync::Arc::new(synclone_core::db::Db::open_in_memory().unwrap()),
            h.rclone.endpoint().clone(),
        )
        .unwrap()
    };
    let default = h.base.join("default").join("Synclone");
    let chosen = h.base.join("D-drive").join("Synclone");
    let p = start(&default);
    assert_eq!(registered_at(&account).as_deref(), Some(default.as_path()));
    p.disconnect();
    drop(p);
    let p = start(&chosen);
    assert_eq!(registered_at(&account).as_deref(), Some(chosen.as_path()));
    assert!(!default.exists(), "the empty default folder is removed");
    // Moving back with a file in it: the folder stays.
    std::fs::write(chosen.join("note.txt"), b"keep").unwrap();
    p.disconnect();
    drop(p);
    let p = start(&default);
    assert_eq!(registered_at(&account).as_deref(), Some(default.as_path()));
    assert_eq!(std::fs::read(chosen.join("note.txt")).unwrap(), b"keep");
    p.unregister().unwrap();
}
