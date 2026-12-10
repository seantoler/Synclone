//! Which account each drive is signed in to (D-061): asked of the service
//! once when a drive is connected and at each start, kept per sign-in, and
//! shown as plain text in the tray and the drive's details. A failed
//! question keeps the last answer and changes nothing else.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::Engine;
use crate::types::*;

/// What is shown for a sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountShown {
    /// An email address, or the name the service gives the account.
    pub name: String,
    /// "email" or "name".
    pub kind: String,
}

fn key(remote: &str) -> String {
    format!("account:{remote}")
}

impl Engine {
    /// The account last named for the drive's sign-in, if any.
    pub fn account_of(&self, d: &Drive) -> Option<AccountShown> {
        self.db
            .setting(&key(&d.remote_name))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
    }

    /// Ask the service which account the drive's sign-in is for. Read-only.
    pub async fn refresh_account(&self, d: &Drive) -> Result<Option<AccountShown>> {
        match self.api.account(&d.remote_name).await {
            Ok(Some(a)) => {
                let shown = AccountShown {
                    name: a.name,
                    kind: a.kind.to_string(),
                };
                if self.account_of(d).as_ref() != Some(&shown) {
                    tracing::info!("{} is signed in to {}", d.display_name, shown.name);
                }
                self.db
                    .set_setting(&key(&d.remote_name), &serde_json::to_string(&shown)?)?;
                Ok(Some(shown))
            }
            Ok(None) => Ok(self.account_of(d)),
            Err(e) => {
                tracing::info!(
                    "{}: could not ask which account it is signed in to: {e}",
                    d.display_name
                );
                Ok(self.account_of(d))
            }
        }
    }

    /// Every connected drive's account, once per sign-in (at start).
    pub async fn refresh_accounts(&self) {
        let mut asked: Vec<String> = Vec::new();
        for d in self.drives().unwrap_or_default() {
            if d.state != DriveState::Connected || asked.contains(&d.remote_name) {
                continue;
            }
            asked.push(d.remote_name.clone());
            let _ = self.refresh_account(&d).await;
        }
    }

    pub(crate) fn forget_account_of(&self, d: &Drive) -> Result<()> {
        if self.db.drives_on_remote(&d.remote_name)?.is_empty() {
            self.db.set_setting(&key(&d.remote_name), "null")?;
        }
        Ok(())
    }

    /// A drive connected to a cloud that shows nothing at all, and that
    /// holds nothing either, and has never held anything: a sign-in that
    /// works may be for another account than the one the user meant (a
    /// wrong Drime token on 10 Dec showed only an empty folder). Said in
    /// What needs attention, in plain words; syncing goes on. Gone as soon
    /// as there is anything on either side, and for good: a drive that
    /// once had files and is emptied later is the user's doing.
    pub fn shows_nothing(&self, d: &Drive) -> Result<bool> {
        if d.state != DriveState::Connected || d.attention.is_some() {
            return Ok(false);
        }
        let seen = format!("had_files:{}", d.id);
        if self.db.setting(&seen)?.is_some_and(|v| !v.is_empty()) {
            return Ok(false);
        }
        if self.db.listed_at(d.id, &RelPath::root())?.is_none() {
            return Ok(false);
        }
        if !self
            .db
            .subtree(d.id, &RelPath::root())?
            .into_iter()
            .all(|i| i.path.is_root())
        {
            self.db.set_setting(&seen, "1")?;
            return Ok(false);
        }
        Ok(!self.provider.scan(d)?.iter().any(|e| !e.path.is_root()))
    }
}
