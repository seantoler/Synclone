//! Layer 3 reproductions of what the 5 Dec retest found (D-045). Real sync
//! root, real rclone, real engine; other programs run as separate
//! processes.
#![cfg(windows)]

mod common;

use std::path::Path;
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

/// The bytes another program reads from `file` (hex, so that zeros and
/// line ends survive the trip through PowerShell's output).
fn read_from_another_process(file: &Path) -> Vec<u8> {
    let hex = ps(&format!(
        "$b = [IO.File]::ReadAllBytes({}); if ($b.Length) {{ [BitConverter]::ToString($b) -replace '-','' }}",
        q(file)
    ));
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn uploads_of(h: &H, name: &str) -> usize {
    let want = format!("Uploaded {name}");
    h.eng
        .db
        .activity(500)
        .unwrap()
        .iter()
        .filter(|a| a.message == want)
        .count()
}

fn downloads_of(h: &H, name: &str) -> usize {
    let want = format!("Downloaded {name}");
    h.eng
        .db
        .activity(500)
        .unwrap()
        .iter()
        .filter(|a| a.message == want)
        .count()
}

/// F9: a file made on this computer, uploaded, then freed with "Free up
/// space" read back as zeros, with no download, and an "upload" followed.
/// Made as Explorer and Notepad make it: New > Text Document (an empty
/// file), a rename, then the text saved into it.
async fn made_here_freed_and_read_back(name: &str, content: Vec<u8>) {
    let h = harness().await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    let first = h.local("New Text Document.txt");
    let file = h.local(name);
    ps(&format!("New-Item -ItemType File -Path {} | Out-Null", q(&first)));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    ps(&format!("Rename-Item -LiteralPath {} -NewName '{name}'", q(&first)));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    if !content.is_empty() {
        let src = h.base.join("source.bin");
        std::fs::write(&src, &content).unwrap();
        // In place, as Notepad saves: the same file, new bytes.
        ps(&format!(
            "$b = [IO.File]::ReadAllBytes({}); $f = [IO.File]::Open({}, 'Open', 'Write', 'Read'); \
             $f.SetLength(0); $f.Write($b, 0, $b.Length); $f.Close()",
            q(&src),
            q(&file)
        ));
    }
    wait_for("the upload", 30, || {
        h.cloud_file(name).as_deref() == Some(&content[..])
            && h.item(name)
                .map(|i| i.local_state == LocalState::Downloaded && !i.dirty && i.synced.is_some())
                .unwrap_or(false)
    })
    .await;
    wait_for("the outlined tick", 20, || explorer_icon(&file) == Icon::Tick).await;
    // Let anything still queued for the file settle, as a person would.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let uploads_before = uploads_of(&h, name);
    // F10: one save is one upload (the empty file New > Text Document made
    // was renamed before it went up, so it never counted).
    assert!(
        uploads_before <= 2,
        "one save, {uploads_before} uploads: {:?}",
        h.eng
            .db
            .activity(50)
            .unwrap()
            .iter()
            .map(|a| a.message.clone())
            .collect::<Vec<_>>()
    );
    let cloud_before = std::fs::metadata(h.cloud_path(name)).unwrap().modified().unwrap();

    // "Free up space".
    ps(&format!("attrib +U -P {}", q(&file)));
    wait_for("freed", 20, || {
        h.item(name).map(|i| i.local_state) == Some(LocalState::Placeholder)
    })
    .await;
    if !content.is_empty() {
        wait_for("cloud-only on disk", 10, || is_dehydrated(&file)).await;
        wait_for("the cloud icon", 10, || explorer_icon(&file) == Icon::Cloud).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Opened again: the real bytes, through a real download.
    let read = read_from_another_process(&file);
    assert_eq!(read.len(), content.len(), "the size read back");
    assert!(
        read == content,
        "a freed file read back with other bytes than were saved (first bytes read: {:?}, saved: {:?})",
        &read[..read.len().min(18)],
        &content[..content.len().min(18)]
    );
    if !content.is_empty() {
        wait_for("the download in Recent activity", 15, || downloads_of(&h, name) == 1).await;
        wait_for("downloaded on record", 15, || {
            h.item(name).map(|i| i.local_state) == Some(LocalState::Downloaded)
        })
        .await;
    }
    // Reading a freed file is never followed by an upload.
    tokio::time::sleep(Duration::from_secs(4)).await;
    h.eng.scan_drive(h.d.id).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        uploads_of(&h, name),
        uploads_before,
        "an upload followed reading the freed file: {:?}",
        h.eng
            .db
            .activity(50)
            .unwrap()
            .iter()
            .map(|a| a.message.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(h.cloud_file(name).as_deref(), Some(&content[..]), "the cloud copy");
    assert_eq!(
        std::fs::metadata(h.cloud_path(name)).unwrap().modified().unwrap(),
        cloud_before,
        "the cloud copy was written again"
    );
    assert_eq!(std::fs::read(&file).unwrap(), content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_small_file_made_here_and_freed_comes_back_with_its_bytes() {
    require_cloud_files!();
    made_here_freed_and_read_back("tick-test.txt", b"a line of text 123".to_vec()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_empty_file_made_here_and_freed_is_not_uploaded_again() {
    require_cloud_files!();
    made_here_freed_and_read_back("empty.txt", Vec::new()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_file_made_here_and_freed_comes_back_with_its_bytes() {
    require_cloud_files!();
    // 5 MiB that is neither zeros nor one repeated block.
    let mut x: u32 = 0x2545_F491;
    let content: Vec<u8> = (0..5 * 1024 * 1024)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect();
    made_here_freed_and_read_back("big.bin", content).await;
}

/// F6: New > Text Document, then a rename (or a delete) before the first
/// upload, left a red "Failed: uploading New Text Document.txt ... object
/// not found" line and "Attention needed". The file under its old name is
/// simply no longer there: nothing failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rename_or_delete_before_the_first_upload_is_not_an_error() {
    require_cloud_files!();
    let h = harness().await;
    for round in 0..4 {
        let first = h.local("New Text Document.txt");
        let name = format!("renamed {round}.txt");
        ps(&format!(
            "New-Item -ItemType File -Path {} | Out-Null; Start-Sleep -Milliseconds {}; Rename-Item -LiteralPath {} -NewName '{name}'",
            q(&first),
            150 * round,
            q(&first)
        ));
        wait_for("the renamed file in the cloud", 30, || h.cloud_file(&name).is_some()).await;
        // And one deleted before it went up.
        let doomed = h.local("New Bitmap Image.bmp");
        ps(&format!(
            "New-Item -ItemType File -Path {} | Out-Null; Start-Sleep -Milliseconds {}; Remove-Item -LiteralPath {}",
            q(&doomed),
            150 * round,
            q(&doomed)
        ));
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    h.eng.scan_drive(h.d.id).unwrap();
    wait_for("nothing left to do", 30, || {
        h.eng.db.ops(None).unwrap().iter().all(|o| o.state == "failed")
    })
    .await;
    let activity = h.eng.db.activity(500).unwrap();
    let errors: Vec<_> = activity
        .iter()
        .filter(|a| a.is_error)
        .map(|a| a.message.clone())
        .collect();
    assert!(errors.is_empty(), "error lines in Recent activity: {errors:?}");
    let failed: Vec<_> = h
        .eng
        .db
        .ops(Some("failed"))
        .unwrap()
        .iter()
        .map(|o| format!("{} {}", o.kind, o.path))
        .collect();
    assert!(failed.is_empty(), "steps that need attention: {failed:?}");
    assert!(
        h.cloud_file("New Text Document.txt").is_none(),
        "the old name in the cloud"
    );
    assert!(
        h.cloud_file("New Bitmap Image.bmp").is_none(),
        "the deleted file in the cloud"
    );
    for round in 0..4 {
        assert_eq!(explorer_icon(&h.local(&format!("renamed {round}.txt"))), Icon::Tick);
    }
}

/// F8: a folder made directly in the Synclone folder (not in a drive) still
/// showed sync arrows for a moment. Windows draws them for anything new in
/// the folder until Synclone marks it as not synced, which it does as soon
/// as it hears of the folder: within about a quarter of a second here
/// (D-045). Sampled from one program, every 15 ms.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_made_in_the_synclone_folder_loses_its_arrows_at_once() {
    require_cloud_files!();
    let h = harness().await;
    let dir = h.root.join("Not a drive");
    let samples = ps(&format!(
        "$sh = New-Object -ComObject Shell.Application; $f = $sh.NameSpace({});          $sw = [Diagnostics.Stopwatch]::StartNew(); New-Item -ItemType Directory -Path {} | Out-Null; $out = @();          while ($sw.ElapsedMilliseconds -lt 2500) {{ $i = $f.ParseName('Not a drive');          $v = if ($i) {{ $i.ExtendedProperty('System.StorageProviderState') }} else {{ 'x' }};          $out += \"$($sw.ElapsedMilliseconds):$v\"; Start-Sleep -Milliseconds 15 }}; $out -join ' '",
        q(&h.root),
        q(&dir)
    ));
    let late: Vec<&str> = samples
        .split_whitespace()
        .filter(|s| {
            let (ms, v) = s.split_once(':').unwrap();
            ms.parse::<u64>().unwrap() > 500 && matches!(v, "4" | "5" | "6")
        })
        .collect();
    assert!(late.is_empty(), "sync arrows after half a second: {samples}");
    assert!(
        synclone_provider_windows::attributes(&dir).unwrap().excluded(),
        "marked as not synced"
    );
}
