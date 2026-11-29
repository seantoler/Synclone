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
pub const APP_NAME: &str = "Synclone";
/// Lower-case identifier used for file, directory, socket and pipe names.
pub const APP_ID: &str = "synclone";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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
