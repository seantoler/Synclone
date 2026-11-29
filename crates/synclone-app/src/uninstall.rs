//! `Synclone --uninstall`: what the Windows uninstaller runs before it
//! removes the program files (D-036). It never starts rclone, so it cannot
//! write to or delete anything in a cloud.
//!
//! 1. Stop the running service, if any (the tray app is closed by the
//!    uninstaller itself).
//! 2. Release the Synclone folder: files with content on this computer
//!    stay as ordinary files, cloud-only placeholders go, and the folder's
//!    registration with Windows is removed (`uninstall::release_sync_root`).
//! 3. Delete Synclone's own state (database, download staging, logs), but
//!    keep the Recovered folder.
//!
//! The rclone config file is not touched: your sign-ins stay usable by the
//! rclone command line and by a later install.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::Client;

/// What was done, for the uninstall log and tests.
#[derive(Debug, Default)]
pub struct Outcome {
    pub service_stopped: bool,
    pub files_kept: usize,
    pub placeholders_removed: usize,
    pub problems: Vec<String>,
}

/// Run the uninstall steps. Never fails: the uninstaller goes on regardless,
/// and anything that went wrong is in `problems` (and the returned text).
pub async fn run(config: &synclone_daemon::Config) -> Outcome {
    let mut out = Outcome::default();
    let client = Client::new(config.socket.clone());
    if crate::daemon::is_running(&client).await {
        crate::daemon::stop(&client).await;
        let t = Instant::now();
        while crate::daemon::is_running(&client).await && t.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        out.service_stopped = !crate::daemon::is_running(&client).await;
        if !out.service_stopped {
            out.problems.push("the Synclone service did not stop".into());
        }
        // Let the process exit and Windows drop its connection to the folder.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // The service stops answering before its process has exited and let go
    // of the folder: retry the release while that fails (up to 30 s).
    let t = Instant::now();
    loop {
        let mut attempt = Outcome::default();
        release(config, &mut attempt);
        if attempt.problems.is_empty() || t.elapsed() > Duration::from_secs(30) {
            out.files_kept = attempt.files_kept;
            out.placeholders_removed += attempt.placeholders_removed;
            out.problems.extend(attempt.problems);
            break;
        }
        out.placeholders_removed += attempt.placeholders_removed;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // The same for Synclone's own files: the service stops answering before its process has exited and let go
    // of the database: retry while files are still in use (up to 30 s).
    let t = Instant::now();
    loop {
        let mut attempt = Outcome::default();
        clean_state_dir(&config.state_dir, &mut attempt);
        if attempt.problems.is_empty() || t.elapsed() > Duration::from_secs(30) {
            out.problems.extend(attempt.problems);
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // The uninstaller hides this program's output: leave a log where a
    // person can find it.
    let _ = std::fs::write(
        std::env::temp_dir().join(format!("{} uninstall.log", synclone_core::APP_NAME)),
        format!(
            "{out:#?}
"
        ),
    );
    out
}

#[cfg(windows)]
fn release(config: &synclone_daemon::Config, out: &mut Outcome) {
    use synclone_provider_windows::uninstall::release_sync_root;
    match release_sync_root(&config.sync_root, &config.sync_root_account) {
        Ok(r) => {
            out.files_kept = r.kept.len();
            out.placeholders_removed = r.placeholders_removed;
            for (p, why) in r.left_alone {
                out.problems.push(format!("left as it was: {} ({why})", p.display()));
            }
            if !r.kept.is_empty() {
                let note = config
                    .sync_root
                    .join(format!("Read me - {} was removed.txt", synclone_core::APP_NAME));
                let _ = std::fs::write(
                    note,
                    format!(
                        "{app} was uninstalled.\r\n\r\nThe files in this folder had content on this computer (files you \
                         downloaded, or saved here), so they were kept as ordinary files. They no longer sync. Files \
                         that were only in the cloud were removed from this folder; they are still in the cloud.\r\n\r\n\
                         Nothing was deleted from any cloud. Files you had deleted here but not yet removed with \
                         \"Empty trash\" are still in the cloud too.\r\n\r\nCopy anything you need, then you can \
                         delete this folder.\r\n",
                        app = synclone_core::APP_NAME
                    ),
                );
            }
        }
        Err(e) => out.problems.push(format!("releasing the Synclone folder: {e:#}")),
    }
}

#[cfg(not(windows))]
fn release(_config: &synclone_daemon::Config, out: &mut Outcome) {
    out.problems
        .push("there is no installed folder to release on this OS".into());
}

/// Delete everything in the state folder except `Recovered`.
fn clean_state_dir(dir: &Path, out: &mut Outcome) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().eq_ignore_ascii_case("Recovered") {
            continue;
        }
        // The installer's own files live here too (same folder by default,
        // D-036); it removes those itself.
        if is_program_file(&p) {
            continue;
        }
        let r = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        if let Err(err) = r {
            out.problems.push(format!("removing {}: {err}", p.display()));
        }
    }
}

/// Files the installer put next to the app (it deletes them itself).
fn is_program_file(p: &Path) -> bool {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    name.ends_with(".exe")
        || name.ends_with(".dll")
        || name.starts_with("license")
        || name.starts_with("third-party")
        || name.starts_with("rclone-copying")
        || name == "licenses"
}
