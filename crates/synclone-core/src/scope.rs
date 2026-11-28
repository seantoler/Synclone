//! Folder drives (D-034): a drive can show one folder of a cloud instead of
//! all of it. The folder is the drive's `root_path`; every rclone call for
//! the drive is built as `remote:` + `root_path/<path inside the drive>`.
//!
//! This module holds the path rules. [`check`] is the guard every cloud
//! call of the engine passes through (`engine::cloud`): a path that is not
//! the root or below it is refused before rclone sees it.

use anyhow::{bail, Result};

use crate::types::{Drive, RelPath};

/// A folder path typed or picked by the user, as stored in `root_path`:
/// `/`-separated, no leading or trailing slash; `""` is the whole cloud.
/// Accepts `\` and stray slashes. Refuses `..` and NUL.
pub fn normalize_root(s: &str) -> Result<String> {
    let s = s.trim();
    let Some(p) = RelPath::new(s) else {
        bail!("a folder path cannot contain \"..\"");
    };
    if p.as_str().split('/').any(|seg| seg.trim().is_empty()) && !p.is_root() {
        bail!("a folder name cannot be only spaces");
    }
    Ok(p.as_str().to_string())
}

/// `path` (as passed to rclone, relative to `remote:`) is `root` or inside it.
/// Compared segment by segment, exactly: `Work` does not contain `Workshop`.
pub fn within_root(root: &str, path: &str) -> bool {
    let root = root.trim_matches('/');
    let path = path.trim_matches('/');
    if path.split('/').any(|s| s == ".." || s == ".") || path.contains('\\') || path.contains('\0') {
        return false;
    }
    if root.is_empty() {
        return true;
    }
    path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

/// The guard: refuse a call for drive `d` that would address `path` outside
/// the drive's folder.
pub fn check(d: &Drive, path: &str) -> Result<()> {
    if !within_root(&d.root_path, path) {
        bail!(
            "refused: {:?} is outside the folder {} that {} shows",
            path,
            d.location(),
            d.display_name
        );
    }
    Ok(())
}

/// Two folders of the same storage overlap when one is the other or inside
/// it. Letter case is ignored, so a case-insensitive service (OneDrive)
/// never ends up with one folder in two drives.
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let a = a.trim_matches('/').to_lowercase();
    let b = b.trim_matches('/').to_lowercase();
    within_root(&a, &b) || within_root(&b, &a)
}

/// `remote:` or `remote:Folder/Subfolder`.
pub fn location(remote: &str, root: &str) -> String {
    format!("{}:{}", remote, root.trim_matches('/'))
}

/// Default drive name for a folder: its own name (`Work/Projects` →
/// `Projects`). `None` for the whole cloud.
pub fn folder_name(root: &str) -> Option<String> {
    let r = root.trim_matches('/');
    (!r.is_empty()).then(|| r.rsplit('/').next().unwrap_or(r).to_string())
}

/// Parse the CLI's rclone form: `gdrive:Work/Projects` → (`gdrive`, `Work/Projects`).
/// A plain name is the whole remote.
pub fn parse_location(spec: &str) -> Result<(String, String)> {
    let spec = spec.trim();
    let (remote, path) = match spec.split_once(':') {
        Some((r, p)) => (r, p),
        None => (spec, ""),
    };
    if remote.is_empty() || remote.contains(['/', '\\']) {
        bail!("{spec:?} is not a remote name (expected remote or remote:Folder/Subfolder)");
    }
    Ok((remote.to_string(), normalize_root(path)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DriveState;

    fn drive(root: &str) -> Drive {
        Drive {
            id: 1,
            remote_name: "gdrive".into(),
            display_name: "Projects".into(),
            root_path: root.into(),
            provider_type: "drive".into(),
            added_at: 0,
            paused: false,
            state: DriveState::Connected,
            imported: false,
            hash_type: None,
            time_tolerance_ns: 1,
            keeps_mod_times: true,
            poll_interval_secs: 300,
            attention: None,
        }
    }

    #[test]
    fn roots_are_normalised() {
        assert_eq!(normalize_root("").unwrap(), "");
        assert_eq!(normalize_root("  /  ").unwrap(), "");
        assert_eq!(normalize_root("/Work/Projects/").unwrap(), "Work/Projects");
        assert_eq!(normalize_root("Work\\Projects\\2026").unwrap(), "Work/Projects/2026");
        assert_eq!(normalize_root("Work//./Projects").unwrap(), "Work/Projects");
        assert_eq!(normalize_root("My Files/A b").unwrap(), "My Files/A b");
        assert!(normalize_root("Work/../Other").is_err());
        assert!(normalize_root("..").is_err());
        assert!(normalize_root("Work/   /x").is_err());
    }

    #[test]
    fn within_root_is_by_whole_segments() {
        assert!(within_root("", "anything/at/all"));
        assert!(within_root("", ""));
        assert!(within_root("Work", "Work"));
        assert!(within_root("Work", "Work/a.txt"));
        assert!(within_root("Work/Projects", "Work/Projects/x/y/z"));
        assert!(!within_root("Work", ""));
        assert!(!within_root("Work", "Workshop/a.txt"));
        assert!(!within_root("Work", "Other/Work/a.txt"));
        assert!(!within_root("Work/Projects", "Work"));
        assert!(!within_root("Work/Projects", "Work/Projects2"));
        assert!(!within_root("Work", "Work/../Other"));
        assert!(!within_root("", "../x"));
        assert!(!within_root("Work", "Work\\..\\x"));
        // Exact: a different letter case is a different folder to rclone.
        assert!(!within_root("Work", "work/a.txt"));
    }

    #[test]
    fn the_guard_refuses_paths_outside_the_folder() {
        let d = drive("Work/Projects");
        assert!(check(&d, "Work/Projects/a.txt").is_ok());
        assert!(check(&d, "Work/Projects").is_ok());
        let e = check(&d, "Work/secret.txt").unwrap_err().to_string();
        assert!(e.contains("outside the folder gdrive:Work/Projects"), "{e}");
        assert!(check(&d, "").is_err());
        assert!(check(&d, "Work/Projects/../x").is_err());
        let whole = drive("");
        assert!(check(&whole, "").is_ok());
        assert!(check(&whole, "a/b").is_ok());
        assert!(check(&whole, "a/../../b").is_err());
    }

    #[test]
    fn overlap_is_one_folder_inside_the_other() {
        assert!(paths_overlap("", "Work"));
        assert!(paths_overlap("Work", ""));
        assert!(paths_overlap("Work", "Work"));
        assert!(paths_overlap("Work", "Work/Projects"));
        assert!(paths_overlap("Work/Projects/2026", "Work"));
        assert!(paths_overlap("Work", "work/projects"));
        assert!(!paths_overlap("Work", "Workshop"));
        assert!(!paths_overlap("Work/A", "Work/B"));
        assert!(!paths_overlap("Photos", "Work"));
    }

    #[test]
    fn names_and_locations() {
        assert_eq!(folder_name("Work/Projects"), Some("Projects".into()));
        assert_eq!(folder_name("Work"), Some("Work".into()));
        assert_eq!(folder_name(""), None);
        assert_eq!(location("gdrive", "Work/Projects"), "gdrive:Work/Projects");
        assert_eq!(location("gdrive", ""), "gdrive:");
        assert_eq!(drive("Work").location(), "gdrive:Work");
        assert!(drive("Work").is_folder_drive());
        assert!(!drive("").is_folder_drive());
        assert_eq!(parse_location("gdrive").unwrap(), ("gdrive".into(), "".into()));
        assert_eq!(parse_location("gdrive:").unwrap(), ("gdrive".into(), "".into()));
        assert_eq!(
            parse_location("gdrive:/Work/Projects/").unwrap(),
            ("gdrive".into(), "Work/Projects".into())
        );
        assert!(parse_location(":Work").is_err());
        assert!(parse_location("gdrive:../x").is_err());
    }
}
