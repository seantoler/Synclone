//! Synclone core: domain types, state database, sync engine, conflict
//! rules, trash queue and the `Provider` trait. No OS-specific code.

pub mod compare;
pub mod conflict;
pub mod db;
pub mod engine;
pub mod ignore;
pub mod names;
pub mod oauth;
pub mod provider;
pub mod scope;
pub mod types;

pub use engine::{Clock, Engine, EngineSettings, SystemClock, TestClock};
pub use provider::{DeletedCopy, LocalEntry, NameRules, Provider, ProviderEvent};
pub use types::*;

/// The product name. Change it here and nowhere else.
/// What Synclone's own Trash is called, each time (T3 of the 7 Dec
/// retest: "the trash", "Synclone's trash" and "the Recycle Bin" were
/// mixed up in Recent activity).
pub fn trash_name() -> String {
    format!("{APP_NAME}'s Trash")
}

/// What the operating system's own place for deleted files is called.
pub fn system_bin_name() -> &'static str {
    if cfg!(windows) {
        "the Windows Recycle Bin"
    } else if cfg!(target_os = "macos") {
        "the macOS Trash"
    } else {
        "the system's trash"
    }
}

pub const APP_NAME: &str = "Synclone";
/// Lower-case identifier used for file, directory, socket and pipe names.
pub const APP_ID: &str = "synclone";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The commit this build was made from (its first 12 characters), when the
/// build could tell: the version alone does not change between test builds.
pub const BUILD_COMMIT: Option<&str> = option_env!("SYNCLONE_BUILT_COMMIT");

/// A Recent activity line with its cloud drive's name in front, unless the
/// text names the drive already ("Connected Drime", "Drime: 2 new, ...").
/// Two drives can hold the same folder and file names (N7 of the 6 Dec
/// retest).
pub fn activity_line(drive: Option<&str>, message: &str) -> String {
    match drive {
        Some(d) if !d.is_empty() && !message.contains(d) => format!("{d}: {message}"),
        _ => message.to_string(),
    }
}

/// "Size: 4.67 MB (4,894,645 bytes)", for an activity entry's details.
/// Sizes stay out of the line itself.
pub fn size_line(bytes: i64) -> String {
    let b = bytes.max(0);
    let digits = b.to_string();
    let mut exact = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            exact.push(',');
        }
        exact.push(c);
    }
    let unit = if b == 1 { "byte" } else { "bytes" };
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if b < 1024 {
        return format!("Size: {exact} {unit}");
    }
    let mut v = b as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("Size: {v:.2} {} ({exact} {unit})", UNITS[u])
}

/// A build for users (the release workflow sets `SYNCLONE_DISTRIBUTION=1`,
/// D-036). It ignores every developer and test override in the environment
/// (`SYNCLONE_STATE_DIR`, `SYNCLONE_ROOT`, `SYNCLONE_ONLY_REMOTES`, the
/// test sync-root account, ...), so an installed copy never runs on a
/// trial or test setup, and it never falls back to rclone's shared Google
/// client.
pub const DISTRIBUTION: bool = option_env!("SYNCLONE_BUILT_DISTRIBUTION").is_some();

/// A developer or test override from the environment (`SYNCLONE_*`):
/// unset or empty is `None`, and so is everything in a distribution build.
pub fn dev_env(name: &str) -> Option<String> {
    if DISTRIBUTION {
        return None;
    }
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// [`dev_env`] for paths and other values that need not be UTF-8.
pub fn dev_env_os(name: &str) -> Option<std::ffi::OsString> {
    if DISTRIBUTION {
        return None;
    }
    std::env::var_os(name).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod text_tests {
    /// The commit in a retest report is either absent (a local build) or
    /// twelve hex characters: never a guess.
    #[test]
    fn the_build_commit_is_absent_or_twelve_hex_characters() {
        if let Some(c) = super::BUILD_COMMIT {
            assert_eq!(c.len(), 12, "{c}");
            assert!(c.chars().all(|ch| ch.is_ascii_hexdigit()), "{c}");
        }
    }

    use super::*;

    #[test]
    fn activity_lines_name_their_drive_once() {
        assert_eq!(
            activity_line(Some("Drime"), "Downloaded Deck Photos/a.jpg"),
            "Drime: Downloaded Deck Photos/a.jpg"
        );
        assert_eq!(activity_line(Some("Drime"), "Connected Drime"), "Connected Drime");
        assert_eq!(
            activity_line(
                Some("Drime"),
                "Drime: 0 new, 1 changed, 0 removed, 0 renamed in the cloud"
            ),
            "Drime: 0 new, 1 changed, 0 removed, 0 renamed in the cloud"
        );
        assert_eq!(activity_line(None, "Emptied the Trash"), "Emptied the Trash");
    }

    #[test]
    fn sizes_are_written_for_people_and_exactly() {
        assert_eq!(size_line(0), "Size: 0 bytes");
        assert_eq!(size_line(1), "Size: 1 byte");
        assert_eq!(size_line(1023), "Size: 1,023 bytes");
        assert_eq!(size_line(28_053), "Size: 27.40 KB (28,053 bytes)");
        assert_eq!(size_line(4_894_645), "Size: 4.67 MB (4,894,645 bytes)");
        assert_eq!(size_line(3 * 1024 * 1024 * 1024), "Size: 3.00 GB (3,221,225,472 bytes)");
    }
}
