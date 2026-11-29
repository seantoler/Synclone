//! Bug 5 of the alpha.1 trial: a terminal window opened with Synclone,
//! came back when closed, and appeared at login. No console window may
//! ever exist for the service, rclone or any helper (D-037).
#![cfg(windows)]

use std::time::{Duration, Instant};

/// Console window handles of every process whose command line contains
/// `marker`, as `name pid window` lines. `window` is 0 when the process has
/// no console window. A separate PowerShell process asks Windows, by
/// attaching to each process's console in turn.
fn console_windows(marker: &str) -> String {
    let script = format!(
        r#"Add-Type -Name K -Namespace W -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool FreeConsole(); [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint p); [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();'
$out = [Console]::Out
$procs = @(Get-CimInstance Win32_Process | Where-Object {{ $_.CommandLine -like '*{marker}*' -and $_.Name -ne 'powershell.exe' }})
$lines = @()
foreach ($p in $procs) {{
  [W.K]::FreeConsole() | Out-Null
  $h = 0
  if ([W.K]::AttachConsole([uint32]$p.ProcessId)) {{ $h = [W.K]::GetConsoleWindow().ToInt64() }}
  $lines += "$($p.Name) $($p.ProcessId) $h"
}}
$out.WriteLine(($lines -join "`n"))"#
    );
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .expect("powershell runs");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_service_and_rclone_have_no_console_window() {
    let tmp = tempfile::tempdir().unwrap();
    // The rclone config path is on rclone's command line: it finds our processes.
    let marker = format!("nocon-{}", std::process::id());
    let conf = tmp.path().join(format!("{marker}.conf"));
    std::fs::write(&conf, "").unwrap();
    let socket = format!(r"\\.\pipe\synclone-app-{marker}");
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_Synclone"));
    cmd.arg("--service")
        .arg(format!("--marker={marker}"))
        .env("SYNCLONE_SOCKET", &socket)
        .env("SYNCLONE_STATE_DIR", tmp.path().join("state"))
        .env("SYNCLONE_ROOT", tmp.path().join("root"))
        .env("SYNCLONE_RCLONE_CONFIG", &conf)
        .env("RCLONE_CONFIG", &conf)
        .env("SYNCLONE_RCLONE", synclone_rclone::locate::find_rclone().unwrap())
        .env("SYNCLONE_PROVIDER", "stub");
    let c = synclone_app::Client::new(socket);
    let logs = tmp.path().join("state").join("logs");
    // Exactly how the app starts its service (no console of its own).
    synclone_app::daemon::ensure_running_with(&c, cmd, &logs).await.unwrap();
    let t = Instant::now();
    let mut seen = String::new();
    while t.elapsed() < Duration::from_secs(20) {
        seen = console_windows(&marker);
        if seen.contains("rclone.exe") && seen.contains("Synclone.exe") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    synclone_app::daemon::stop(&c).await;
    assert!(
        seen.contains("rclone.exe") && seen.contains("Synclone.exe"),
        "found the processes: {seen:?}"
    );
    for line in seen.lines() {
        let window = line.rsplit(' ').next().unwrap_or("");
        assert_eq!(window, "0", "a console window exists: {line}\nall: {seen}");
    }
}
