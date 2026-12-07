//! What uninstalling does to the Synclone folder (D-036, D-044). No rclone,
//! no network: nothing here can reach the cloud, so uninstalling issues
//! zero remote calls by construction.
//!
//! - Only a folder Windows has registered for Synclone is touched, found
//!   from Windows' own record for that person; a folder that merely sits
//!   where Synclone's folder would be is never touched (finding 3 of the
//!   4 Dec retest: an uninstall run as an administrator walked that
//!   administrator's `%USERPROFILE%\Synclone`, which was not Synclone's).
//! - Files with content on this computer (downloaded, kept, or new and not
//!   uploaded yet) stay, turned back into ordinary files.
//! - Cloud-only placeholders hold no data (the cloud has it) and are
//!   removed, as are placeholder folders left empty.
//! - The sync root's registration is removed, so Explorer's navigation pane
//!   entry goes and Windows no longer calls Synclone for the folder.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use synclone_core::APP_NAME;

use crate::provider::WindowsProvider;
use crate::reg;
use crate::win;

/// What [`release_sync_root`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReleaseReport {
    /// Files kept, with content, as ordinary files.
    pub kept: Vec<PathBuf>,
    /// Cloud-only placeholders removed (no data was on this computer).
    pub placeholders_removed: usize,
    /// Which ones, so kept records can say they are cloud-only.
    pub removed: Vec<PathBuf>,
    /// Items that could not be handled and were left exactly as they were.
    pub left_alone: Vec<(PathBuf, String)>,
    /// The folder itself was removed because nothing was left in it.
    pub root_removed: bool,
}

/// Where Windows keeps its record of sync roots (all users).
pub const SYNC_ROOT_MANAGER: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager";

/// One of this app's sync root registrations, as Windows records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// `Synclone!<SID>!<account>`.
    pub id: String,
    /// The person it belongs to.
    pub sid: String,
    pub account: String,
    /// Their Synclone folder.
    pub path: Option<PathBuf>,
    /// The Explorer navigation pane entry Windows made for it, in that
    /// person's own registry.
    pub namespace_clsid: Option<String>,
}

/// Every registration of this app on this computer, for every person.
pub fn registrations() -> Vec<Registration> {
    let prefix = format!("{APP_NAME}!");
    reg::subkeys(reg::HKEY_LOCAL_MACHINE, SYNC_ROOT_MANAGER)
        .into_iter()
        .filter(|k| k.starts_with(&prefix))
        .filter_map(|id| {
            let mut parts = id.splitn(3, '!');
            let (_, sid, account) = (parts.next()?, parts.next()?.to_string(), parts.next()?.to_string());
            let key = format!(r"{SYNC_ROOT_MANAGER}\{id}");
            Some(Registration {
                path: reg::string(reg::HKEY_LOCAL_MACHINE, &format!(r"{key}\UserSyncRoots"), &sid).map(PathBuf::from),
                namespace_clsid: reg::string(reg::HKEY_LOCAL_MACHINE, &key, "NamespaceCLSID"),
                id,
                sid,
                account,
            })
        })
        .collect()
}

/// The current user's SID (`S-1-5-21-…`).
pub fn current_user_sid() -> Result<String> {
    crate::recycle_bin::current_user_sid()
}

/// Whether this process runs with administrator rights (elevated).
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut e as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && e.TokenIsElevated != 0
    }
}

/// A program stopped by [`stop_programs_in`], or one that could not be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub pid: u32,
    pub exe: PathBuf,
    /// It has exited (and let go of its program file).
    pub gone: bool,
}

/// Stop every process whose program file is one of `names` in `dir`,
/// whoever runs it, and wait up to `wait` for each to exit. Never this
/// process. Returns what it found.
///
/// For the uninstaller (N6 of the 6 Dec retest): a copy installed for
/// everyone was uninstalled from another account while a person's Synclone
/// was running. Only the uninstalling person's own service was asked to
/// stop; the other one and its rclone were still exiting when the program
/// files were deleted, so `rclone.exe` and its folder stayed behind, and
/// the database's `-shm` and `-wal` files with them.
pub fn stop_programs_in(dir: &Path, names: &[&str], wait: std::time::Duration) -> Vec<Stopped> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    };
    let key = |p: &Path| {
        let s = p.to_string_lossy().to_lowercase();
        s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
    };
    let wanted: Vec<String> = names.iter().map(|n| key(&dir.join(n))).collect();
    let mut pids = vec![0u32; 16384];
    let mut bytes = 0u32;
    if unsafe { EnumProcesses(pids.as_mut_ptr(), (pids.len() * 4) as u32, &mut bytes) }.is_err() {
        return Vec::new();
    }
    pids.truncate(bytes as usize / 4);
    let me = std::process::id();
    let mut found = Vec::new();
    for pid in pids {
        if pid == 0 || pid == me {
            continue;
        }
        let Ok(q) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
            continue;
        };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let named = unsafe { QueryFullProcessImageNameW(q, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
        let _ = unsafe { CloseHandle(q) };
        if named.is_err() {
            continue;
        }
        let exe = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
        if !wanted.contains(&key(&exe)) {
            continue;
        }
        let mut gone = false;
        match unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) } {
            Ok(h) => {
                // An error here is usually "it has exited already".
                let _ = unsafe { TerminateProcess(h, 1) };
                gone = unsafe { WaitForSingleObject(h, wait.as_millis() as u32) } == WAIT_OBJECT_0;
                let _ = unsafe { CloseHandle(h) };
            }
            Err(e) => tracing::warn!("uninstall: cannot stop {} (process {pid}): {e}", exe.display()),
        }
        tracing::info!(
            "uninstall: stopped {} (process {pid}); it has {}",
            exe.display(),
            if gone { "exited" } else { "not exited" }
        );
        found.push(Stopped { pid, exe, gone });
    }
    found
}

/// Release the current user's Synclone folder for `account`: the folder
/// Windows has registered for them, wherever it is. With nothing
/// registered, nothing is touched and `None` is returned. Call with
/// Synclone stopped.
pub fn release_own(account: &str) -> Result<Option<(PathBuf, ReleaseReport)>> {
    let Some(path) = WindowsProvider::registered_path(account)? else {
        tracing::info!("uninstall: no Synclone folder is registered for this user ({account}); nothing to release");
        return Ok(None);
    };
    tracing::info!("uninstall: releasing {} ({account})", path.display());
    let r = release_sync_root(&path, account)?;
    tracing::info!(
        "uninstall: released {}: {} file(s) kept, {} cloud-only placeholder(s) removed, {} item(s) left as they were",
        path.display(),
        r.kept.len(),
        r.placeholders_removed,
        r.left_alone.len()
    );
    Ok(Some((path, r)))
}

/// Release `root` from the Cloud Files API and unregister sync root
/// `account` (`"default"` for the app). Call with Synclone stopped, and
/// only with the folder Windows has registered ([`release_own`]).
pub fn release_sync_root(root: &Path, account: &str) -> Result<ReleaseReport> {
    let mut report = ReleaseReport::default();
    if root.is_dir() {
        walk(root, &mut report);
    }
    WindowsProvider::unregister_account(account)?;
    remove_if_empty(root, &mut report);
    Ok(report)
}

fn remove_if_empty(root: &Path, report: &mut ReleaseReport) {
    if root.is_dir() && std::fs::read_dir(root).map(|mut d| d.next().is_none()).unwrap_or(false) {
        report.root_removed = std::fs::remove_dir(root).is_ok();
    }
}

/// What releasing another person's folder as administrator did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OtherRelease {
    pub report: ReleaseReport,
    /// Steps that could not be done, in plain words.
    pub problems: Vec<String>,
}

/// Release another person's registered Synclone folder, as an
/// administrator (an all-users uninstall; finding 3 of the 4 Dec retest).
/// Windows has no way for an uninstaller to act as a person who is not the
/// one running it, so this does what their own release would do, on their
/// registered folder: the same walk; the filter's own mark on the folder
/// (`CfUnregisterSyncRoot`); their Explorer entry (in their registry,
/// loaded for the moment if they are not signed in); and Windows' record.
/// Each step is attempted even if an earlier one failed, so the folder is
/// usable whatever happens; what could not be done is in `problems`.
pub fn release_as_administrator(r: &Registration) -> OtherRelease {
    let mut out = OtherRelease::default();
    tracing::info!("uninstall: releasing {} as administrator ({:?})", r.id, r.path);
    if let Some(path) = &r.path {
        if path.is_dir() {
            walk(path, &mut out.report);
            // The folder itself: no longer a sync root for the filter.
            let res = unsafe {
                windows::Win32::Storage::CloudFilters::CfUnregisterSyncRoot(&windows::core::HSTRING::from(
                    path.as_os_str(),
                ))
            };
            if let Err(e) = res {
                // Already released by the filter: nothing to do.
                if crate::win::attributes(path).map(|a| a.reparse()).unwrap_or(false) {
                    out.problems.push(format!(
                        "{} is still marked as a Synclone folder: {}",
                        path.display(),
                        e.message()
                    ));
                }
            }
            remove_if_empty(path, &mut out.report);
        }
    }
    if let Some(ns) = &r.namespace_clsid {
        if let Err(e) = remove_explorer_entry(&r.sid, ns) {
            out.problems.push(format!(
                "removing the Synclone entry from Explorer for {}: {e:#}",
                r.sid
            ));
        }
    }
    if let Err(e) = reg::delete_tree(reg::HKEY_LOCAL_MACHINE, &format!(r"{SYNC_ROOT_MANAGER}\{}", r.id)) {
        out.problems
            .push(format!("removing Windows' record of {}: {e:#}", r.id));
    }
    tracing::info!(
        "uninstall: {}: {} file(s) kept, {} cloud-only placeholder(s) removed, {} item(s) left as they were, problems: {:?}",
        r.id,
        out.report.kept.len(),
        out.report.placeholders_removed,
        out.report.left_alone.len(),
        out.problems
    );
    out
}

/// Remove the navigation pane entry Windows made for a sync root from the
/// registry of person `sid`, loading their registry for the moment if they
/// are not signed in.
fn remove_explorer_entry(sid: &str, clsid: &str) -> Result<()> {
    let loaded = reg::subkeys(reg::HKEY_USERS, "")
        .iter()
        .any(|k| k.eq_ignore_ascii_case(sid));
    let mut hive = sid.to_string();
    let mut classes = format!("{sid}_Classes");
    let mut mounted = Vec::new();
    if !loaded {
        let profile = reg::string(
            reg::HKEY_LOCAL_MACHINE,
            &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"),
            "ProfileImagePath",
        )
        .with_context(|| format!("no profile is recorded for {sid}"))?;
        let profile = PathBuf::from(expand_env(&profile));
        hive = format!("{APP_NAME}-uninstall-{sid}");
        classes = format!("{hive}_Classes");
        reg_exe(&[
            "load",
            &format!(r"HKU\{hive}"),
            &profile.join("NTUSER.DAT").display().to_string(),
        ])?;
        mounted.push(hive.clone());
        let usr = profile.join(r"AppData\Local\Microsoft\Windows\UsrClass.dat");
        if usr.exists() && reg_exe(&["load", &format!(r"HKU\{classes}"), &usr.display().to_string()]).is_ok() {
            mounted.push(classes.clone());
        }
    }
    let mut result = Ok(());
    for (root, key) in [
        (&classes, format!(r"CLSID\{clsid}")),
        (&classes, format!(r"Wow6432Node\CLSID\{clsid}")),
        (
            &hive,
            format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace\{clsid}"),
        ),
    ] {
        if let Err(e) = reg::delete_tree(reg::HKEY_USERS, &format!(r"{root}\{key}")) {
            result = Err(e);
        }
    }
    if let Err(e) = reg::delete_value(
        reg::HKEY_USERS,
        &format!(r"{hive}\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel"),
        clsid,
    ) {
        result = Err(e);
    }
    for m in mounted.iter().rev() {
        let _ = reg_exe(&["unload", &format!(r"HKU\{m}")]);
    }
    result
}

fn reg_exe(args: &[&str]) -> Result<()> {
    let out = std::process::Command::new("reg.exe")
        .args(args)
        .output()
        .context("running reg.exe")?;
    if !out.status.success() {
        anyhow::bail!(
            "reg {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// `%SystemDrive%\Users\x` → `C:\Users\x`.
fn expand_env(s: &str) -> String {
    let mut out = s.to_string();
    while let Some(a) = out.find('%') {
        let Some(len) = out[a + 1..].find('%') else { break };
        let name = &out[a + 1..a + 1 + len];
        let v = std::env::var(name).unwrap_or_default();
        out.replace_range(a..a + len + 2, &v);
        if v.is_empty() {
            break;
        }
    }
    out
}

/// Whether `path` is still a Cloud Files placeholder (tests, diagnostics).
pub fn is_placeholder(path: &Path) -> Result<bool> {
    use cloud_filter::placeholder::Placeholder;
    let state = Placeholder::open(path)
        .map_err(|e| anyhow::anyhow!("opening {}: {e}", path.display()))?
        .info();
    Ok(state.map(|i| i.is_some()).unwrap_or(false))
}

/// Release one drive's folder (Disconnect, item 12 of the alpha.1 trial
/// list): the same as uninstalling does to it, but the folder itself stays,
/// with its name, as an ordinary folder.
pub fn release_folder(dir: &Path) -> ReleaseReport {
    let mut report = ReleaseReport::default();
    if dir.is_dir() {
        walk(dir, &mut report);
        if let Err(e) = win::revert_if_placeholder(dir) {
            report.left_alone.push((dir.to_path_buf(), format!("{e:#}")));
        }
    }
    report
}

pub(crate) fn walk(dir: &Path, report: &mut ReleaseReport) {
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect::<Vec<_>>(),
        Err(e) => {
            report.left_alone.push((dir.to_path_buf(), e.to_string()));
            return;
        }
    };
    for p in entries {
        let Some(a) = win::attributes(&p) else { continue };
        let is_dir = std::fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            let was_placeholder = is_placeholder(&p).unwrap_or(false);
            walk(&p, report);
            // An empty placeholder folder held only cloud files; a folder
            // with files left in it becomes an ordinary folder. Ordinary
            // folders are never removed, empty or not.
            if was_placeholder && std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false) {
                let _ = std::fs::remove_dir(&p);
            } else if let Err(e) = win::revert_if_placeholder(&p) {
                report.left_alone.push((p.clone(), format!("{e:#}")));
            }
            continue;
        }
        if a.dehydrated() {
            // Cloud-only (or only partly read): the cloud holds the content.
            match std::fs::remove_file(&p) {
                Ok(()) => {
                    report.placeholders_removed += 1;
                    report.removed.push(p.clone());
                }
                Err(e) => report.left_alone.push((p.clone(), e.to_string())),
            }
            continue;
        }
        if let Err(e) = win::revert_if_placeholder(&p) {
            report.left_alone.push((p.clone(), format!("{e:#}")));
            continue;
        }
        report.kept.push(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_names_in_profile_paths_are_expanded() {
        let sd = std::env::var("SystemDrive").unwrap();
        assert_eq!(expand_env(r"%SystemDrive%\Users\x"), format!(r"{sd}\Users\x"));
        assert_eq!(expand_env(r"C:\Users\x"), r"C:\Users\x");
    }

    #[test]
    fn this_users_registrations_are_listed_with_their_folders() {
        let me = current_user_sid().unwrap();
        for r in registrations() {
            // Printed first: CI saw this test end in an access violation
            // (elevated runner, records left by earlier test binaries).
            eprintln!("registration {} {:?}", r.id, r.path);
            assert!(r.id.starts_with(&format!("{APP_NAME}!")));
            assert_eq!(r.id, format!("{APP_NAME}!{}!{}", r.sid, r.account));
            if r.sid == me {
                let known = WindowsProvider::registered_path(&r.account).unwrap();
                eprintln!("  Windows says {known:?}");
                // Windows knows it: the same folder. Or the record is an
                // orphan Windows no longer lists (a killed test service's;
                // only an administrator can remove it, HUMAN_TODO 4): then
                // it is not among Windows' sync roots at all.
                if known.is_some() {
                    assert_eq!(known, r.path, "{}", r.id);
                } else {
                    let listed = cloud_filter::root::active_roots()
                        .unwrap()
                        .iter()
                        .any(|x| x.id().to_os_string().to_string_lossy() == r.id);
                    assert!(!listed, "{} is a sync root, yet has no folder", r.id);
                }
            }
        }
    }
}
