//! `Synclone --uninstall [--delete-data] [--all-users]`: what the Windows
//! uninstaller runs before it removes the program files (D-036, D-044). It
//! never starts rclone, so it cannot write to or delete anything in a cloud.
//!
//! 1. Stop the running service, if any (the tray app is closed by the
//!    uninstaller itself).
//! 2. Release the Synclone folder Windows has registered for the person
//!    running it: files with content on this computer stay as ordinary
//!    files, cloud-only placeholders go, and the registration is removed.
//!    Only a registered folder is ever touched (finding 3 of the 4 Dec
//!    retest).
//! 3. `--all-users` (an install for everyone, run as administrator): the
//!    same for every other person's registered folder, as administrator.
//!    What could not be done is said plainly.
//! 4. Synclone's own data (settings, database, logs) is kept, so a later
//!    install carries on with the same drives, unless `--delete-data`
//!    (the uninstaller's checkbox) asks to delete it (finding 1). The
//!    Recovered folder is always kept.
//!
//! The rclone config file is not touched: your sign-ins stay usable by the
//! rclone command line and by a later install.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::Client;

/// What the uninstaller asked for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The uninstaller's "Also delete settings and sync
    /// history" box was ticked.
    pub delete_data: bool,
    /// The copy installed for everyone is being removed (as administrator).
    pub all_users: bool,
}

impl Options {
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut o = Self::default();
        for a in args {
            match a.as_str() {
                "--delete-data" => o.delete_data = true,
                "--all-users" => o.all_users = true,
                _ => {}
            }
        }
        o
    }
}

/// What was done, for the uninstall log and tests.
#[derive(Debug, Default)]
pub struct Outcome {
    pub service_stopped: bool,
    /// Programs still running from the install folder that were stopped
    /// (another person's Synclone and its rclone, in an uninstall of the
    /// copy for everyone).
    pub programs_stopped: Vec<String>,
    /// The folder released for the person running the uninstall.
    pub released: Option<PathBuf>,
    pub files_kept: usize,
    pub placeholders_removed: usize,
    /// Other people's folders released as administrator.
    pub others_released: Vec<PathBuf>,
    pub data_deleted: bool,
    /// Drives a later install connects again (data kept).
    pub drives_to_resume: usize,
    pub problems: Vec<String>,
    /// Plain words for the person, if something needs their attention.
    pub message: Option<String>,
}

/// Run the uninstall steps. Never fails: the uninstaller goes on regardless,
/// and anything that went wrong is in `problems` (and the returned text).
pub async fn run(config: &synclone_daemon::Config, opts: Options) -> Outcome {
    let mut out = Outcome::default();
    tracing::info!("uninstall: starting ({opts:?})");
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
    // Whatever still runs from the install folder is stopped now, and has
    // exited before anything is released or deleted (N6 of the 6 Dec
    // retest): the service of another person who uses this copy, which
    // the request above cannot reach, and every rclone.
    if let Some(dir) = program_dir() {
        stop_programs(&dir, &mut out);
    }
    release_own(config, opts, &mut out).await;
    if opts.all_users {
        release_others(config, opts, &mut out);
    }
    if opts.delete_data {
        // The service stops answering before its process has exited and
        // let go of the database: retry while files are still in use.
        let t = Instant::now();
        loop {
            let mut problems = Vec::new();
            clean_state_dir(&config.state_dir, &mut problems);
            remove_if_empty(&config.state_dir);
            if problems.is_empty() || t.elapsed() > Duration::from_secs(30) {
                out.data_deleted = problems.is_empty();
                out.problems.extend(problems);
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        tracing::info!(
            "uninstall: Synclone's settings and sync history deleted: {}",
            out.data_deleted
        );
    } else {
        tracing::info!(
            "uninstall: Synclone's settings and sync history kept in {}",
            config.state_dir.display()
        );
    }
    let text = format!("{out:#?}\n");
    // The uninstaller hides this program's output: leave a log where a
    // person can find it, and with the kept data.
    let _ = std::fs::write(
        std::env::temp_dir().join(format!("{} uninstall.log", synclone_core::APP_NAME)),
        &text,
    );
    if !out.data_deleted && config.state_dir.is_dir() {
        let logs = config.state_dir.join("logs");
        let _ = std::fs::create_dir_all(&logs);
        let _ = std::fs::write(logs.join("uninstall.log"), &text);
    }
    out
}

/// Release the folder registered for the person running the uninstall.
async fn release_own(config: &synclone_daemon::Config, opts: Options, out: &mut Outcome) {
    // The service stops answering before its process has exited and let go
    // of the folder: retry the release while that fails (up to 30 s).
    let t = Instant::now();
    loop {
        match release_registered(&config.sync_root_account) {
            Ok(None) => return,
            Ok(Some(r)) if r.problems.is_empty() || t.elapsed() > Duration::from_secs(30) => {
                out.files_kept = r.kept.len();
                out.placeholders_removed += r.removed.len();
                out.problems.extend(r.problems);
                if !opts.delete_data {
                    match mark_for_resume(&config.state_dir, &r.root, &r.removed) {
                        Ok(n) => out.drives_to_resume = n,
                        Err(e) => out
                            .problems
                            .push(format!("recording the drives to connect again: {e:#}")),
                    }
                }
                out.released = Some(r.root);
                return;
            }
            Ok(Some(r)) => out.placeholders_removed += r.removed.len(),
            Err(e) if t.elapsed() > Duration::from_secs(30) => {
                out.problems.push(format!("releasing the Synclone folder: {e:#}"));
                return;
            }
            Err(_) => {}
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// One released folder.
struct Released {
    root: PathBuf,
    kept: Vec<PathBuf>,
    removed: Vec<PathBuf>,
    problems: Vec<String>,
}

#[cfg(windows)]
fn release_registered(account: &str) -> anyhow::Result<Option<Released>> {
    let Some((root, r)) = synclone_provider_windows::uninstall::release_own(account)? else {
        return Ok(None);
    };
    if !r.kept.is_empty() {
        write_note(&root);
    }
    Ok(Some(Released {
        problems: r
            .left_alone
            .iter()
            .map(|(p, why)| format!("left as it was: {} ({why})", p.display()))
            .collect(),
        root,
        kept: r.kept,
        removed: r.removed,
    }))
}

#[cfg(not(windows))]
fn release_registered(_account: &str) -> anyhow::Result<Option<Released>> {
    Ok(None)
}

/// Everyone else's registered folders (an all-users uninstall).
#[cfg(windows)]
fn release_others(config: &synclone_daemon::Config, opts: Options, out: &mut Outcome) {
    use synclone_provider_windows::uninstall as u;
    let me = u::current_user_sid().unwrap_or_default();
    let others: Vec<u::Registration> = u::registrations()
        .into_iter()
        .filter(|r| r.account == config.sync_root_account && !r.sid.eq_ignore_ascii_case(&me))
        .collect();
    if others.is_empty() {
        return;
    }
    let who = |r: &u::Registration| {
        r.path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| r.sid.clone())
    };
    if !u::is_elevated() {
        let list: Vec<String> = others.iter().map(who).collect();
        out.problems.push(format!(
            "not run as administrator: other people's Synclone folders were not released: {}",
            list.join(", ")
        ));
        out.message = Some(format!(
            "Synclone could not release the Synclone folders of other people on this computer:\n\n{}\n\n\
             Each of them can sign in and run this in Windows PowerShell to remove theirs:\n\
             [Windows.Storage.Provider.StorageProviderSyncRootManager,Windows.Storage.Provider,ContentType=WindowsRuntime]::Unregister('<id>')\n\
             (see Troubleshooting in Synclone's README).",
            list.join("\n")
        ));
        return;
    }
    let mut failed = Vec::new();
    for r in others {
        let res = u::release_as_administrator(&r);
        if let Some(p) = &r.path {
            if !res.report.kept.is_empty() {
                write_note(p);
            }
            out.others_released.push(p.clone());
        }
        out.placeholders_removed += res.report.removed.len();
        for (p, why) in &res.report.left_alone {
            out.problems.push(format!("left as it was: {} ({why})", p.display()));
        }
        // Their own data: the Synclone folder under their profile.
        if let Some(state) = profile_of(&r.sid).map(|p| p.join(r"AppData\Local").join(synclone_core::APP_NAME)) {
            if opts.delete_data {
                clean_state_dir(&state, &mut out.problems);
                remove_if_empty(&state);
            } else if let Some(root) = &r.path {
                if let Err(e) = mark_for_resume(&state, root, &res.report.removed) {
                    out.problems
                        .push(format!("recording {}'s drives to connect again: {e:#}", who(&r)));
                }
            }
        }
        if !res.problems.is_empty() {
            failed.push(format!("{} ({})", who(&r), r.id));
            out.problems.extend(res.problems);
        }
    }
    if !failed.is_empty() {
        out.message = Some(format!(
            "Synclone could not completely remove these Synclone folders from Windows:\n\n{}\n\n\
             The files in them are usable. To remove what is left, the person it belongs to can sign in and run \
             the command under Troubleshooting in Synclone's README.",
            failed.join("\n")
        ));
    }
}

#[cfg(not(windows))]
fn release_others(_config: &synclone_daemon::Config, _opts: Options, _out: &mut Outcome) {}

/// A person's profile folder, from Windows' list of profiles.
#[cfg(windows)]
fn profile_of(sid: &str) -> Option<PathBuf> {
    let out = std::process::Command::new("reg.exe")
        .args([
            "query",
            &format!(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"),
            "/v",
            "ProfileImagePath",
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.contains("ProfileImagePath"))?;
    let raw = line
        .split("REG_EXPAND_SZ")
        .nth(1)
        .or_else(|| line.split("REG_SZ").nth(1))?
        .trim();
    let mut p = raw.to_string();
    if let Some(rest) = p.strip_prefix("%SystemDrive%") {
        p = format!("{}{rest}", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
    }
    Some(PathBuf::from(p))
}

#[cfg(windows)]
fn write_note(root: &Path) {
    let note = root.join(format!("Read me - {} was removed.txt", synclone_core::APP_NAME));
    let _ = std::fs::write(
        note,
        format!(
            "{app} was uninstalled.\r\n\r\nThe files in this folder had content on this computer (files you \
             downloaded, or saved here), so they were kept as ordinary files. They no longer sync. Files \
             that were only in the cloud were removed from this folder; they are still in the cloud.\r\n\r\n\
             Nothing was deleted from any cloud. Files you had deleted here but not yet removed with \
             \"Empty trash\" are still in the cloud too.\r\n\r\nIf you install {app} again, it carries on \
             with this folder. Otherwise copy anything you need, then you can delete this folder.\r\n",
            app = synclone_core::APP_NAME
        ),
    );
}

/// Record the released drives so the next start connects them again.
/// Returns how many there are.
fn mark_for_resume(state_dir: &Path, root: &Path, removed: &[PathBuf]) -> anyhow::Result<usize> {
    let db_path = state_dir.join("state.db");
    if !db_path.exists() {
        return Ok(0);
    }
    let db = synclone_core::db::Db::open(&db_path)?;
    let ids = synclone_core::engine::drives::mark_released_by_uninstall(&db, root, removed)?;
    tracing::info!(
        "uninstall: {} drive(s) recorded to connect again on the next install",
        ids.len()
    );
    Ok(ids.len())
}

/// Delete everything in the state folder except `Recovered`.
fn clean_state_dir(dir: &Path, problems: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().eq_ignore_ascii_case("Recovered") {
            continue;
        }
        // Installs before 0.1.0-alpha.2 put the program here too (D-036);
        // the installer removes those files itself.
        if is_program_file(&p) {
            continue;
        }
        let r = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        if let Err(err) = r {
            problems.push(format!("removing {}: {err}", p.display()));
        }
    }
}

/// Remove the data folder when nothing is left in it: an empty folder
/// stayed after an uninstall that deleted the settings (N5 of the 6 Dec
/// retest). An empty `Recovered` folder is nothing to keep either. Only
/// ever removes empty folders.
fn remove_if_empty(dir: &Path) {
    let _ = std::fs::remove_dir(dir.join("Recovered"));
    let _ = std::fs::remove_dir(dir);
}

/// The folder Synclone is installed in: where this program is. Developer
/// and test builds run from the build folder, next to programs of other
/// tests, so there it is only what `SYNCLONE_UNINSTALL_PROGRAM_DIR` names.
fn program_dir() -> Option<PathBuf> {
    if synclone_core::DISTRIBUTION {
        return std::env::current_exe().ok()?.parent().map(Path::to_path_buf);
    }
    synclone_core::dev_env_os("SYNCLONE_UNINSTALL_PROGRAM_DIR").map(PathBuf::from)
}

#[cfg(windows)]
fn stop_programs(dir: &Path, out: &mut Outcome) {
    let app = format!("{}.exe", synclone_core::APP_NAME);
    let stopped =
        synclone_provider_windows::uninstall::stop_programs_in(dir, &[&app, "rclone.exe"], Duration::from_secs(20));
    for s in stopped {
        if !s.gone {
            out.problems
                .push(format!("still running: {} (process {})", s.exe.display(), s.pid));
        }
        out.programs_stopped
            .push(format!("{} (process {})", s.exe.display(), s.pid));
    }
}

#[cfg(not(windows))]
fn stop_programs(_dir: &Path, _out: &mut Outcome) {}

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

/// Show `text` to the person (the uninstaller hides this program's
/// output). Not in tests or silent uninstalls.
#[cfg(windows)]
pub fn tell(text: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND};
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(format!("{} uninstall", synclone_core::APP_NAME)),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
pub fn tell(text: &str) {
    eprintln!("{text}");
}
