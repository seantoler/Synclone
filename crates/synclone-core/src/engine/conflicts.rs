//! The Conflicts list (PLAN.md §5 rules 4 and 9). A conflict stays open
//! while both of its files are there; deleting either one (to Synclone's
//! Trash, or in the cloud) resolves it, and restoring it later does not
//! reopen it (retest bug 2 of 0.1.0-alpha.1).

use anyhow::Result;

use super::Engine;
use crate::db::Conflict;
use crate::types::*;

impl Engine {
    /// Unresolved conflicts, after resolving those whose files are gone.
    pub fn open_conflicts(&self) -> Result<Vec<Conflict>> {
        let mut open = Vec::new();
        for c in self.db.conflicts(false)? {
            if self.conflict_still_there(&c)? {
                open.push(c);
            } else {
                self.db.resolve_conflict(c.id)?;
                tracing::info!("conflict at {} resolved: one of its files is gone", c.path);
            }
        }
        Ok(open)
    }

    fn conflict_still_there(&self, c: &Conflict) -> Result<bool> {
        let Some(d) = self.db.drive(c.drive_id)? else {
            return Ok(false);
        };
        // A disconnected drive's files are left as they are; so is its list.
        if d.state != DriveState::Connected {
            return Ok(true);
        }
        Ok(self.file_there(&d, &c.path)? && self.file_there(&d, &c.conflict_copy_path)?)
    }

    /// Is a file still part of the drive: not in Synclone's Trash, and
    /// either known to the cloud or present here (a copy not uploaded yet).
    fn file_there(&self, d: &Drive, p: &RelPath) -> Result<bool> {
        if self.db.pending_trash_covering(d.id, p)?.is_some() {
            return Ok(false);
        }
        if let Some(it) = self.db.item(d.id, p)? {
            if it.local_state != LocalState::Trashed {
                return Ok(true);
            }
        }
        Ok(self
            .provider
            .local_status(d, p)
            .map(|s| s != LocalStatus::Absent)
            .unwrap_or(true))
    }
}
