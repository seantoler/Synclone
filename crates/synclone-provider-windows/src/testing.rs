//! Clean-up for tests and probes that register sync roots (finding 11 of
//! the 4 Dec retest: a probe and a trial left registrations behind).
//!
//! Every test and probe registers with an account that starts `test-`,
//! normally `test-<pid>-<n>`. Each one unregisters its own when it ends, in
//! a `Drop` (so also when it fails); this sweep removes what a killed
//! process could not: `test-*` registrations of this app whose process is
//! gone, or whose name carries no process ID at all.

use synclone_core::APP_NAME;

/// Unregisters the account when dropped, including when a test panics.
pub struct UnregisterOnDrop(pub String);

impl Drop for UnregisterOnDrop {
    fn drop(&mut self) {
        if let Err(e) = crate::WindowsProvider::unregister_account(&self.0) {
            eprintln!("unregistering test sync root {}: {e:#}", self.0);
        }
    }
}

/// Which leftover test account to remove, given whether a process is alive.
pub fn is_stale_test_account(account: &str, alive: impl Fn(u32) -> bool) -> bool {
    let Some(rest) = account.strip_prefix("test-") else {
        return false;
    };
    match rest.split('-').next().and_then(|p| p.parse::<u32>().ok()) {
        Some(pid) => pid != std::process::id() && !alive(pid),
        // `test-exitprobe` and the like: no process owns it.
        None => true,
    }
}

/// Unregister this app's stale `test-*` registrations (for the current
/// user). Returns the accounts removed.
pub fn sweep_test_registrations() -> Vec<String> {
    let mut gone = Vec::new();
    let Ok(roots) = cloud_filter::root::active_roots() else {
        return gone;
    };
    for r in roots {
        let id = r.id();
        // `provider!sid!account`; other apps' roots may use any format.
        let s = id.to_os_string().to_string_lossy().to_string();
        let mut parts = s.split('!');
        let (provider, account) = (parts.next().unwrap_or(""), parts.nth(1).unwrap_or(""));
        if provider == APP_NAME && is_stale_test_account(account, process_alive) && id.unregister().is_ok() {
            gone.push(account.to_string());
        }
    }
    // Orphans: a registry record Windows no longer lists as a sync root,
    // so `Unregister` cannot reach it (left when a registered folder is
    // deleted before unregistering). Only an administrator can delete the record
    // (CI runs elevated); elsewhere HUMAN_TODO 4 has the command.
    if crate::uninstall::is_elevated() {
        let me = crate::uninstall::current_user_sid().unwrap_or_default();
        for r in crate::uninstall::registrations() {
            if r.sid == me
                && is_stale_test_account(&r.account, process_alive)
                && !gone.contains(&r.account)
                && crate::WindowsProvider::registered_path(&r.account)
                    .ok()
                    .flatten()
                    .is_none()
                && crate::uninstall::release_as_administrator(&r).problems.is_empty()
            {
                gone.push(r.account.clone());
            }
        }
    }
    gone
}

pub fn process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code).is_ok();
        let _ = CloseHandle(h);
        ok && code == STILL_ACTIVE.0 as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_test_accounts_without_a_live_process_are_stale() {
        let me = std::process::id();
        assert!(is_stale_test_account("test-exitprobe", |_| true));
        assert!(is_stale_test_account("test-123-0", |_| false));
        assert!(!is_stale_test_account("test-123-0", |_| true));
        assert!(!is_stale_test_account(&format!("test-{me}-4"), |_| false));
        for keep in ["default", "trial", "Test-1-0", "testing"] {
            assert!(!is_stale_test_account(keep, |_| false), "{keep}");
        }
    }
}
