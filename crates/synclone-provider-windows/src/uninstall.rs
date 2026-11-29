//! What uninstalling does to the Synclone folder (D-036). No rclone, no
//! network: nothing here can reach the cloud, so uninstalling issues zero
//! remote calls by construction.
//!
//! - Files with content on this computer (downloaded, kept, or new and not
//!   uploaded yet) stay, turned back into ordinary files.
//! - Cloud-only placeholders hold no data (the cloud has it) and are
//!   removed, as are folders left empty.
//! - The sync root's registration is removed, so Explorer's navigation pane
//!   entry goes and Windows no longer calls Synclone for the folder.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::provider::WindowsProvider;
use crate::win;

/// What [`release_sync_root`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReleaseReport {
    /// Files kept, with content, as ordinary files.
    pub kept: Vec<PathBuf>,
    /// Cloud-only placeholders removed (no data was on this computer).
    pub placeholders_removed: usize,
    /// Items that could not be handled and were left exactly as they were.
    pub left_alone: Vec<(PathBuf, String)>,
    /// The folder itself was removed because nothing was left in it.
    pub root_removed: bool,
}

/// Release `root` from the Cloud Files API and unregister sync root
/// `account` (`"default"` for the app). Call with Synclone stopped.
pub fn release_sync_root(root: &Path, account: &str) -> Result<ReleaseReport> {
    let mut report = ReleaseReport::default();
    if root.is_dir() {
        walk(root, &mut report);
    }
    WindowsProvider::unregister_account(account)?;
    if root.is_dir() && std::fs::read_dir(root).map(|mut d| d.next().is_none()).unwrap_or(false) {
        report.root_removed = std::fs::remove_dir(root).is_ok();
    }
    Ok(report)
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
            walk(&p, report);
            // An empty folder holds nothing; a placeholder folder with files
            // left in it becomes an ordinary folder.
            if std::fs::read_dir(&p).map(|mut d| d.next().is_none()).unwrap_or(false) {
                let _ = std::fs::remove_dir(&p);
            } else if let Err(e) = win::revert_if_placeholder(&p) {
                report.left_alone.push((p.clone(), format!("{e:#}")));
            }
            continue;
        }
        if a.dehydrated() {
            // Cloud-only (or only partly read): the cloud holds the content.
            match std::fs::remove_file(&p) {
                Ok(()) => report.placeholders_removed += 1,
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
