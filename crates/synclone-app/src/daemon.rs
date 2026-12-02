//! The background service's lifecycle as seen from the app: use the one
//! already running, or start it next to the app's own executable; stop it
//! when the user quits.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde_json::json;

use crate::Client;

/// How to start the service: `SYNCLONE_DAEMON` (a daemon executable) if
/// set, else this app itself with `--service`.
pub fn service_command() -> Result<std::process::Command> {
    if let Some(p) = synclone_core::dev_env_os("SYNCLONE_DAEMON") {
        return Ok(std::process::Command::new(PathBuf::from(p)));
    }
    let mut c = std::process::Command::new(std::env::current_exe()?);
    c.arg("--service");
    Ok(c)
}

/// Whether starting `cmd` needs `CREATE_NO_WINDOW`: only for a console
/// program. The release app is a windowed one (`windows_subsystem`).
#[cfg(windows)]
fn needs_no_window_flag(cmd: &std::process::Command) -> bool {
    is_console_program(std::path::Path::new(cmd.get_program())).unwrap_or(true)
}

/// Reads the PE header's subsystem field: 3 is a console program.
#[cfg(windows)]
pub fn is_console_program(exe: &std::path::Path) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(exe).ok()?;
    let mut dos = [0u8; 64];
    f.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(dos[60..64].try_into().ok()?) as u64;
    // Signature (4) + file header (20); the subsystem is at offset 68 of
    // the optional header, the same for 32- and 64-bit images.
    f.seek(SeekFrom::Start(pe + 4 + 20 + 68)).ok()?;
    let mut sub = [0u8; 2];
    f.read_exact(&mut sub).ok()?;
    Some(u16::from_le_bytes(sub) == 3)
}

pub async fn is_running(c: &Client) -> bool {
    c.call("status", json!({})).await.is_ok()
}

/// Make sure the daemon answers, starting it if needed (up to 30 s).
/// Returns whether this call started it.
pub async fn ensure_running(c: &Client) -> Result<bool> {
    let logs = synclone_daemon::Config::from_env().state_dir.join("logs");
    ensure_running_with(c, service_command()?, &logs).await
}

/// [`ensure_running`] with an explicit command and log folder (tests: the
/// log goes where the command's own state dir is, never the user's).
pub async fn ensure_running_with(c: &Client, mut cmd: std::process::Command, logs: &std::path::Path) -> Result<bool> {
    if is_running(c).await {
        return Ok(false);
    }
    std::fs::create_dir_all(logs)?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("daemon.log"))?;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log);
    // The installed Synclone.exe is a windowed program: Windows gives it
    // no console, so it is started plainly, with no flags that hide
    // windows or detach it (D-039: the Defender detection). A developer
    // build of it, or another service binary, is a console program: there
    // the console window is suppressed as before.
    #[cfg(windows)]
    if needs_no_window_flag(&cmd) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let what = format!("{:?}", cmd.get_program());
    cmd.spawn()
        .with_context(|| format!("starting the Synclone service ({what})"))?;
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) {
        if is_running(c).await {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    Err(anyhow!(
        "the Synclone service did not start; see {}",
        logs.join("daemon.log").display()
    ))
}

/// After `location.set` (first run): the service lets go of the old
/// folder and starts again on `path`, in its own process (D-039). Wait
/// until it answers from there (up to a minute). The error is in plain
/// words for the wizard: why the folder could not be used, as the service
/// recorded it, or that the service did not come back.
pub async fn wait_for_folder(c: &Client, path: &str) -> std::result::Result<(), String> {
    let key = |s: &str| s.trim().trim_end_matches(['\\', '/']).to_lowercase();
    let want = key(path);
    let t = Instant::now();
    let mut started = false;
    while t.elapsed() < Duration::from_secs(60) {
        match c.call("settings.get", json!({})).await {
            Ok(s) => {
                if let Some(err) = s["location_error"].as_str() {
                    return Err(err.to_string());
                }
                if s["sync_root"].as_str().map(key).as_deref() == Some(want.as_str()) {
                    return Ok(());
                }
            }
            // Not answering for a while (it stopped instead of moving):
            // start it again, once.
            Err(_) if !started && t.elapsed() > Duration::from_secs(20) => {
                started = true;
                if let Err(e) = ensure_running(c).await {
                    tracing::error!("{e:#}");
                }
            }
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err("Synclone's background service did not come back after setting up the folder. Try again in a moment.".into())
}

/// Ask the daemon to stop (Quit in the tray menu).
pub async fn stop(c: &Client) {
    let _ = c.call("shutdown", json!({})).await;
}
