//! A measuring bench, not a test of behaviour: a real sync root with
//! cloud-only files, handed to a PowerShell script that drives the real
//! File Explorer, so that what Explorer asks Synclone for can be read in
//! the log (D-047). Runs only when asked:
//!
//! ```text
//! $env:SYNCLONE_MEASURE_SCRIPT = 'C:\path\to\script.ps1'
//! $env:RUST_LOG = 'synclone_provider_windows=info'
//! cargo test -p synclone-provider-windows --test measure_explorer -- --nocapture
//! ```
//!
//! The script gets the drive's folder and a scratch folder as arguments.
#![cfg(windows)]

mod common;

use common::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn measure() {
    let Ok(script) = std::env::var("SYNCLONE_MEASURE_SCRIPT") else {
        eprintln!("SKIPPED: set SYNCLONE_MEASURE_SCRIPT to a PowerShell script to run this bench");
        return;
    };
    if !cloud_files_supported() {
        return;
    }
    let h = harness_with(|cloud| {
        for n in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
            std::fs::write(cloud.join(n), format!("the content of {n}\r\n")).unwrap();
        }
        std::fs::write(cloud.join("big.bin"), vec![5u8; 3_000_000]).unwrap();
        // Real pictures, so that anything wanting a thumbnail can make one.
        ps(&format!(
            "Add-Type -AssemblyName System.Drawing; \
             foreach ($n in 'p1','p2','p3','p4') {{ \
               $b = New-Object System.Drawing.Bitmap 1600,1200; \
               $g = [System.Drawing.Graphics]::FromImage($b); \
               $g.Clear([System.Drawing.Color]::FromArgb((Get-Random -Max 255),(Get-Random -Max 255),120)); \
               $g.Dispose(); \
               $b.Save((Join-Path {} \"$n.jpg\"), [System.Drawing.Imaging.ImageFormat]::Jpeg); $b.Dispose() }}",
            q(cloud)
        ));
    })
    .await;
    h.poll().await;
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    wait_for("placeholders", 30, || {
        dir.join("p4.jpg").exists() && dir.join("a.txt").exists()
    })
    .await;
    let scratch = h.base.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    eprintln!("MEASURE drive folder: {}", dir.display());
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script])
        .arg(&dir)
        .arg(&scratch)
        .output()
        .expect("powershell runs");
    eprintln!("MEASURE script stdout:\n{}", String::from_utf8_lossy(&out.stdout));
    eprintln!("MEASURE script stderr:\n{}", String::from_utf8_lossy(&out.stderr));
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    for a in h.eng.db.activity(500).unwrap().into_iter().rev() {
        eprintln!(
            "ACTIVITY {} | {}",
            a.message,
            a.details.unwrap_or_default().replace('\n', " / ")
        );
    }
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        eprintln!(
            "STATE {} dehydrated={}",
            e.file_name().to_string_lossy(),
            synclone_provider_windows::is_dehydrated(&e.path())
        );
    }
}
