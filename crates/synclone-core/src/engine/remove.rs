//! Remove a drive (the owner's batch 1 after alpha.1, D-061). Unlike
//! Disconnect, which keeps the drive, its folder and its sign-in so it can
//! be connected again, Remove takes the drive away for good:
//!
//! - Nothing in the cloud is deleted or changed: not one remote write or
//!   delete call (PLAN.md §9 rule 8, as for unregistering).
//! - Files with changes not uploaded yet block it, until they are uploaded
//!   or the user chooses to keep them in a Recovered folder (PLAN.md §6.5).
//! - Downloaded files go to the Recycle Bin, never a permanent delete; the
//!   cloud-only placeholders go; then the drive's folder goes.
//! - Its entries in Synclone's Trash are dropped; the cloud keeps those
//!   files.
//! - Its records go, so its name is free again.
//! - The sign-in is deleted only if Synclone made it and no other drive
//!   uses it; otherwise it is kept from coming back as a drive by itself.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::drives::service_name;
use super::Engine;
use crate::types::*;

/// What removing a drive will do, for its confirmation.
#[derive(Debug, Clone, Serialize)]
pub struct RemovePreview {
    pub name: String,
    pub service: String,
    pub folder_files: usize,
    /// Files with changes not uploaded yet (and new files never uploaded).
    pub unsynced: Vec<RelPath>,
    /// The drive's entries waiting in Synclone's Trash.
    pub trash: usize,
    /// Whether the sign-in is deleted too (Synclone made it and nothing
    /// else uses it).
    pub deletes_sign_in: bool,
}

/// What removing did.
#[derive(Debug, Clone, Serialize)]
pub struct RemoveReport {
    pub name: String,
    pub recycled: usize,
    pub recovered: Option<PathBuf>,
    pub kept_in_recovered: usize,
    pub trash_dropped: usize,
    pub deleted_sign_in: bool,
}

const CREATED: &str = "created_remotes";

impl Engine {
    /// Sign-ins Synclone made itself (recorded from 0.1.0-alpha.2 on; one
    /// made before is treated as the user's own and never deleted).
    pub(crate) fn note_created_remote(&self, remote: &str) -> Result<()> {
        let mut v = self.created_remotes()?;
        if !v.iter().any(|r| r == remote) {
            v.push(remote.to_string());
            self.db.set_setting(CREATED, &serde_json::to_string(&v)?)?;
        }
        Ok(())
    }

    fn created_remotes(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .setting(CREATED)?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub(crate) fn forget_created_remote(&self, remote: &str) -> Result<()> {
        let v: Vec<String> = self.created_remotes()?.into_iter().filter(|r| r != remote).collect();
        self.db.set_setting(CREATED, &serde_json::to_string(&v)?)?;
        let hidden: Vec<String> = self
            .db
            .setting("hidden_remotes")?
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r != remote)
            .collect();
        self.db
            .set_setting("hidden_remotes", &serde_json::to_string(&hidden)?)?;
        Ok(())
    }

    fn deletes_sign_in(&self, d: &Drive) -> Result<bool> {
        let others = self
            .db
            .drives_on_remote(&d.remote_name)?
            .into_iter()
            .any(|o| o.id != d.id);
        Ok(!others && !d.imported && self.created_remotes()?.contains(&d.remote_name))
    }

    /// Files in the drive's folder whose content is not in the cloud: an
    /// edit not uploaded, a new file, an upload still waiting. Names that
    /// are never synced (temporary files) are not counted: they never
    /// would be uploaded, and they go to the Recycle Bin like the rest.
    fn unsynced_files(&self, d: &Drive) -> Result<Vec<RelPath>> {
        let mut out = self.pending_work(d.id)?.unsynced;
        for e in self.provider.scan(d)? {
            let LocalStatus::File(fp) = e.status else { continue };
            if self.is_ignored_path(&e.path) || out.contains(&e.path) {
                continue;
            }
            let synced = match self.db.item(d.id, &e.path)? {
                Some(it) => it.synced.is_some() && it.local_base == Some(fp) && !it.dirty,
                None => false,
            };
            if !synced {
                out.push(e.path);
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    pub fn remove_preview(&self, id: DriveId) -> Result<RemovePreview> {
        let d = self.drive(id)?;
        let folder_files = self
            .provider
            .scan(&d)?
            .iter()
            .filter(|e| matches!(e.status, LocalStatus::File(_)))
            .count();
        Ok(RemovePreview {
            name: d.display_name.clone(),
            service: service_name(&d.provider_type).to_string(),
            folder_files,
            unsynced: self.unsynced_files(&d)?,
            trash: self
                .db
                .trash(Some("pending"))?
                .iter()
                .filter(|t| t.drive_id == id)
                .count(),
            deletes_sign_in: self.deletes_sign_in(&d)?,
        })
    }

    /// Remove the drive for good. With files not uploaded yet, refused
    /// unless `keep_unsynced`: then each is copied into
    /// `Recovered\<name> <date>` first, under its path in the drive.
    pub async fn remove_drive(&self, id: DriveId, keep_unsynced: bool) -> Result<RemoveReport> {
        let mut d = self.drive(id)?;
        // No new work starts on it; what runs is let finish, so nothing
        // writes into the folder while it is taken apart.
        let was = d.state;
        d.state = DriveState::Disconnected;
        self.db.update_drive(&d)?;
        let t = std::time::Instant::now();
        while self.busy.lock().unwrap().iter().any(|(drive, _)| *drive == id)
            && t.elapsed() < std::time::Duration::from_secs(60)
        {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let unsynced = self.unsynced_files(&d)?;
        if !unsynced.is_empty() && !keep_unsynced {
            // Nothing changed: the drive carries on as it was.
            d.state = was;
            self.db.update_drive(&d)?;
            bail!(
                "{} file{} in {} {} changes that are not uploaded yet: {}. Wait until they are uploaded, or keep them in a Recovered folder on this computer.",
                unsynced.len(),
                if unsynced.len() == 1 { "" } else { "s" },
                d.display_name,
                if unsynced.len() == 1 { "has" } else { "have" },
                unsynced.iter().take(5).map(|p| p.to_string()).collect::<Vec<_>>().join(", ")
            );
        }
        let mut recovered = None;
        if !unsynced.is_empty() {
            let when = chrono::DateTime::from_timestamp_millis(self.now())
                .unwrap_or_default()
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H.%M");
            let dest = self.recovered_dir.join(format!(
                "{} {when}",
                super::drives::sanitize_folder_name(&d.display_name)
            ));
            for p in &unsynced {
                let from = self.provider.content_path(&d, p);
                let to = dest.join(p.as_str());
                std::fs::create_dir_all(to.parent().unwrap_or(&dest))?;
                std::fs::copy(&from, &to).with_context(|| format!("keeping {p} in {}", dest.display()))?;
                let (a, b) = (std::fs::metadata(&from)?.len(), std::fs::metadata(&to)?.len());
                if a != b {
                    bail!("keeping {p}: the copy has {b} bytes of {a}; nothing was removed");
                }
            }
            recovered = Some(dest);
        }
        // Cloud-only placeholders go; everything with content stays, as an
        // ordinary file (as Disconnect does); then it all goes to the
        // Recycle Bin, files first.
        if was == DriveState::Connected {
            self.provider.release_drive(&d)?;
        }
        let entries = self.provider.scan(&d)?;
        let mut recycled = 0;
        for e in &entries {
            if let LocalStatus::File(_) = e.status {
                self.provider
                    .remove_local(&d, &e.path)
                    .with_context(|| format!("moving {} to the Recycle Bin", e.path))?;
                recycled += 1;
            }
        }
        for e in &entries {
            if e.status == LocalStatus::Dir && e.path.parent().map(|p| p.is_root()).unwrap_or(true) {
                self.provider.remove_local(&d, &e.path)?;
            }
        }
        // Nothing with content may be left when the folder itself goes.
        let root = self.provider.content_path(&d, &RelPath::root());
        if let Some(left) = first_file(&root) {
            bail!(
                "{} is still in {}'s folder and could not be moved to the Recycle Bin; the folder was kept",
                left.display(),
                d.display_name
            );
        }
        self.provider.unregister_drive(&d)?;
        let trash_dropped = self
            .db
            .trash(Some("pending"))?
            .iter()
            .filter(|t| t.drive_id == id)
            .count();
        let deleted_sign_in = self.deletes_sign_in(&d)?;
        self.db.clear_drive_state(id)?;
        self.db.delete_drive(id)?;
        // Drive numbers are used again by the next drive added: nothing
        // kept under this one may carry over to it.
        self.db.set_setting(&super::account::emptied_key(id), "")?;
        self.hold_is_over(id);
        self.forget_account_of(&d)?;
        if deleted_sign_in {
            // A change to rclone's configuration on this computer only.
            self.api.config_delete(&d.remote_name).await?;
            self.forget_created_remote(&d.remote_name)?;
        } else {
            // Kept, and kept from coming back as a whole-cloud drive at the
            // next start; it can be chosen again in Add cloud storage.
            self.keep_from_import(&d.remote_name)?;
        }
        let service = service_name(&d.provider_type);
        self.db.log_activity(
            None,
            None,
            "drive",
            &format!(
                "Removed {}: its folder is gone from this computer{}{}. Nothing was deleted from {service}.",
                d.display_name,
                if recycled > 0 {
                    format!(
                        ", {recycled} downloaded file{} to the Recycle Bin",
                        if recycled == 1 { "" } else { "s" }
                    )
                } else {
                    String::new()
                },
                match &recovered {
                    Some(p) => format!(", {} kept in {}", unsynced.len(), p.display()),
                    None => String::new(),
                },
            ),
            false,
        );
        Ok(RemoveReport {
            name: d.display_name,
            recycled,
            recovered,
            kept_in_recovered: unsynced.len(),
            trash_dropped,
            deleted_sign_in,
        })
    }
}

fn first_file(dir: &std::path::Path) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = first_file(&p) {
                return Some(f);
            }
        } else {
            return Some(p);
        }
    }
    None
}
