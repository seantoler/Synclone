//! Layer 3 reproductions of what the 7 Dec retest found (D-047). Real sync
//! root, real rclone, real engine; other programs run as separate
//! processes.
#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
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
