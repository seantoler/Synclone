//! Layer 3 reproductions of what the 7 Dec retest found (D-047). Real sync
//! root, real rclone, real engine; other programs run as separate
//! processes.
#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use synclone_core::provider::Provider;
use synclone_core::RelPath;
use synclone_provider_windows::is_dehydrated;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

fn activity(h: &H) -> Vec<(String, Option<String>)> {
    h.eng
        .db
        .activity(500)
        .unwrap()
        .into_iter()
        .map(|a| (a.message, a.details))
        .collect()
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

/// What `exe` (a cmd.exe copy) reads from `file`: an ordinary read, as a
/// program does that never asks Windows for the whole file by name.
fn read_with(exe: &Path, file: &Path) -> String {
    let out = std::process::Command::new(exe)
        .args(["/d", "/c", "type"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn explorer_windows_wanted() -> bool {
    if std::env::var("SYNCLONE_EXPLORER_WINDOW_TEST").as_deref() != Ok("1") {
        eprintln!("SKIPPED: set SYNCLONE_EXPLORER_WINDOW_TEST=1 to open Explorer windows for this test");
        return false;
    }
    true
}

/// Close the Explorer window this test opened on `dir`.
fn close_window(dir: &Path) {
    ps(&format!(
        "$sh = New-Object -ComObject Shell.Application; \
         @($sh.Windows() | Where-Object {{ $_.Document.Folder.Self.Path -eq '{}' }}) | ForEach-Object {{ $_.Quit() }}",
        dir.display()
    ));
}

// ------------------------------------------------------------------
// T4: Send to > Compressed (zipped) folder on a cloud-only file
// ------------------------------------------------------------------

/// T4: "Error 0x8007018B: Access to the cloud file is denied" when Test
/// 1.txt (66 bytes, cloud-only) was sent to a compressed folder. Measured
/// here (D-047): that Send to target reads the file with an ordinary read,
/// "priority 5, bytes 0..22", no "explicit": exactly how Explorer's Home
/// page reads a picture for its own display, which PR #18 refuses. What
/// differs is outside the request: the file a person sends somewhere is
/// selected in the Explorer window showing its folder.
///
/// So: with a real Explorer window open on the folder and one file selected
/// in it, a program called explorer.exe that reads that file gets it, and
/// the same read of the file next to it, not selected, is still refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explorer_reading_the_file_a_person_selected_downloads_it() {
    require_cloud_files!();
    if !explorer_windows_wanted() {
        return;
    }
    let h = harness_with(|c| {
        std::fs::write(c.join("Test 1.txt"), b"sixty-six bytes, more or less").unwrap();
        std::fs::write(c.join("other.txt"), b"nobody selected this").unwrap();
    })
    .await;
    h.poll().await;
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    let (file, other) = (dir.join("Test 1.txt"), dir.join("other.txt"));
    wait_for("placeholders", 30, || file.exists() && other.exists()).await;
    assert!(is_dehydrated(&file) && is_dehydrated(&other));

    let out = ps(&format!(
        "Start-Process explorer.exe -ArgumentList '\"{0}\"'; Start-Sleep 5; \
         $sh = New-Object -ComObject Shell.Application; \
         $w = @($sh.Windows() | Where-Object {{ $_.Document.Folder.Self.Path -eq '{0}' }})[0]; \
         if (-not $w) {{ 'no windows'; return }}; \
         $w.Document.SelectItem($w.Document.Folder.ParseName('Test 1.txt'), 1 + 4 + 8); Start-Sleep 1; \
         @($w.Document.SelectedItems()).Count",
        dir.display()
    ));
    if out.trim() == "no windows" {
        eprintln!("SKIPPED: no Explorer window could be opened here (no desktop)");
        return;
    }
    assert_eq!(out.trim(), "1", "one file is selected in the window");

    let explorer = program_named(&h, "explorer.exe");
    let read = read_with(&explorer, &file);
    let read_other = read_with(&explorer, &other);
    std::thread::sleep(Duration::from_millis(500));
    let (got, got_other) = (!is_dehydrated(&file), !is_dehydrated(&other));
    close_window(&dir);

    assert_eq!(
        read,
        "sixty-six bytes, more or less",
        "the selected file was not given to explorer.exe: {:?}",
        activity(&h)
    );
    assert!(got, "the selected file was downloaded");
    assert!(
        !got_other && !read_other.contains("nobody"),
        "the file nobody selected was downloaded for explorer.exe's plain read"
    );
    wait_for("the download in Recent activity, with why it was allowed", 10, || {
        activity(&h).iter().any(|(m, d)| {
            m == "Downloaded Test 1.txt"
                && d.as_deref().unwrap_or("").contains("explorer.exe")
                && d.as_deref()
                    .unwrap_or("")
                    .contains("selected in a File Explorer window")
        })
    })
    .await;
    let acts = activity(&h);
    assert!(
        acts.iter().any(
            |(m, d)| m == "Not downloaded: File Explorer wanted a preview of other.txt"
                && d.as_deref().unwrap_or("").contains("explorer.exe")
        ),
        "T7: the refusal in plain words: {acts:?}"
    );
}

/// T4, the Windows side: the real "Compressed (zipped) folder" Send to
/// target, given a cloud-only file, makes a zip holding its content. The
/// target is driven in a PowerShell process (inside explorer.exe it can
/// only be reached through the menu), so this shows the target working on
/// a Synclone file and the kind of read it makes, not the refusal, which
/// the test above covers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_send_to_zip_target_zips_a_cloud_only_file() {
    require_cloud_files!();
    if !explorer_windows_wanted() {
        return;
    }
    let h = harness_with(|c| {
        std::fs::write(c.join("Test 1.txt"), b"sixty-six bytes, more or less").unwrap();
    })
    .await;
    h.poll().await;
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    let file = dir.join("Test 1.txt");
    wait_for("the placeholder", 30, || file.exists()).await;
    assert!(is_dehydrated(&file));
    let unzipped = h.base.join("unzipped");
    let out = ps(&format!(
        r#"Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @'
using System; using System.Runtime.InteropServices;
using CT = System.Runtime.InteropServices.ComTypes;
[ComImport, Guid("00000122-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IDropTargetX {{
  [PreserveSig] int DragEnter([In, MarshalAs(UnmanagedType.Interface)] CT.IDataObject d, int keys, long pt, ref int effect);
  [PreserveSig] int DragOver(int keys, long pt, ref int effect);
  [PreserveSig] int DragLeave();
  [PreserveSig] int Drop([In, MarshalAs(UnmanagedType.Interface)] CT.IDataObject d, int keys, long pt, ref int effect);
}}
public static class ZipSend {{
  public static string Go(string path) {{
    var o = (IDropTargetX)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("888DCA60-FC0A-11CF-8F0F-00C04FD7D062")));
    var d = new System.Windows.Forms.DataObject();
    var c = new System.Collections.Specialized.StringCollection(); c.Add(path);
    d.SetFileDropList(c);
    int e = 1; int a = o.DragEnter(d, 0, 0, ref e); e = 1; int b = o.Drop(d, 0, 0, ref e);
    return a.ToString("x") + " " + b.ToString("x");
  }}
}}
'@
$r = [ZipSend]::Go({file})
$zip = Join-Path {dir} 'Test 1.zip'
$until = (Get-Date).AddSeconds(20)
while ((Get-Date) -lt $until -and -not ((Test-Path -LiteralPath $zip) -and (Get-Item -LiteralPath $zip).Length -gt 22)) {{ [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 100 }}
Start-Sleep 1
Expand-Archive -LiteralPath $zip -DestinationPath {unzipped} -Force
$r"#,
        file = q(&file),
        dir = q(&dir),
        unzipped = q(&unzipped),
    ));
    assert_eq!(out.trim(), "0 0", "the Send to target took the file");
    assert_eq!(
        std::fs::read(unzipped.join("Test 1.txt")).ok().as_deref(),
        Some(&b"sixty-six bytes, more or less"[..]),
        "the zip holds the file's content: {:?}",
        activity(&h)
    );
    assert!(!is_dehydrated(&file), "zipping it downloaded it");
    assert!(
        activity(&h).iter().any(
            |(m, d)| m == "Downloaded Test 1.txt" && d.as_deref().unwrap_or("").contains("Not an explicit request")
        ),
        "an ordinary read, not an explicit request: {:?}",
        activity(&h)
    );
}

// ------------------------------------------------------------------
// T5: a file restored on the website appears only after a refresh
// ------------------------------------------------------------------

/// The names the Explorer window on `dir` shows right now: its own list,
/// as drawn, read through UI Automation. Not the folder's content.
fn shown_in_window(dir: &Path) -> Vec<String> {
    ps(&format!(
        "Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes; \
         $sh = New-Object -ComObject Shell.Application; \
         $w = @($sh.Windows() | Where-Object {{ $_.Document.Folder.Self.Path -eq '{}' }})[0]; \
         if (-not $w) {{ return }}; \
         $A = [System.Windows.Automation.AutomationElement]; \
         $win = $A::FromHandle([IntPtr]$w.HWND); \
         $list = $win.FindFirst('Descendants', (New-Object System.Windows.Automation.PropertyCondition($A::ClassNameProperty, 'UIItemsView'))); \
         if (-not $list) {{ return }}; \
         $list.FindAll('Children', (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem))) | ForEach-Object {{ $_.Current.Name }}",
        dir.display()
    ))
    .lines()
    .map(|l| l.trim().to_string())
    .filter(|l| !l.is_empty())
    .collect()
}

/// T5: t1b.txt was deleted on OneDrive's website and restored there. The
/// log said "1 new, 0 changed, 0 removed, 0 renamed in the cloud (open
/// folders)", but the open Explorer window showed the file only after a
/// refresh. Here: a real Explorer window on the folder, the same delete
/// and restore in the cloud, and the window's own list is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_restored_in_the_cloud_appears_in_the_open_window() {
    require_cloud_files!();
    if !explorer_windows_wanted() {
        return;
    }
    let h = harness_with(|c| {
        std::fs::write(c.join("t1b.txt"), b"restored on the website").unwrap();
        std::fs::write(c.join("stays.txt"), b"stays").unwrap();
    })
    .await;
    h.poll().await;
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    wait_for("placeholders", 30, || dir.join("t1b.txt").exists()).await;
    let _ = std::process::Command::new("explorer.exe").arg(&dir).status();
    let mut seen = false;
    for _ in 0..40 {
        if h.prov.open_folders(&h.d).contains(&RelPath::root()) {
            seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if !seen {
        eprintln!("SKIPPED: no Explorer window could be opened here (no desktop)");
        return;
    }
    let result = async {
        if !within(15, || shown_in_window(&dir).iter().any(|n| n == "t1b.txt")).await {
            return Err(format!(
                "the window never listed the folder: {:?}",
                shown_in_window(&dir)
            ));
        }
        // Deleted on the website.
        std::fs::remove_file(h.cloud_path("t1b.txt")).unwrap();
        hot_check(&h).await;
        h.eng.run_until_idle(true, 50).await.unwrap();
        if !within(15, || !shown_in_window(&dir).iter().any(|n| n == "t1b.txt")).await {
            return Err("the file deleted in the cloud stayed in the window".into());
        }
        // Restored there.
        h.put_cloud("t1b.txt", b"restored on the website");
        let r = hot_check(&h).await;
        h.eng.run_until_idle(true, 50).await.unwrap();
        if !dir.join("t1b.txt").exists() {
            return Err(format!("no placeholder was made: {r:?}"));
        }
        if !within(10, || shown_in_window(&dir).iter().any(|n| n == "t1b.txt")).await {
            return Err(format!(
                "the restored file is in the folder but the open window does not show it: {:?}",
                shown_in_window(&dir)
            ));
        }
        Ok(())
    }
    .await;
    close_window(&dir);
    if let Err(e) = result {
        panic!("{e}; Recent activity: {:?}", activity(&h));
    }
}

async fn within(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        if std::time::Instant::now() > until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    true
}

/// The check of open folders, once it is due (it paces itself).
async fn hot_check(h: &H) -> synclone_core::engine::hot::HotReport {
    for _ in 0..240 {
        let r = h.eng.poll_hot(h.d.id).await.unwrap();
        if r.folders > 0 {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("the open folder was never checked");
}

/// T5 without a window: what an open window goes by is being told. When a
/// new cloud file gets its placeholder in a folder already listed, the
/// Shell is told about that file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explorer_is_told_about_a_new_cloud_file() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("stays.txt"), b"stays").unwrap();
    })
    .await;
    h.poll().await;
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    wait_for("placeholders", 30, || dir.join("stays.txt").exists()).await;
    let listener = ShellListener::start(&h.root);
    h.put_cloud("t1b.txt", b"restored on the website");
    h.poll().await;
    let file = dir.join("t1b.txt");
    wait_for("the placeholder", 15, || file.exists()).await;
    assert!(is_dehydrated(&file));
    assert!(
        within(10, || listener.told(&file)).await,
        "Explorer was not told about the new file: {}",
        listener.dump()
    );
}
