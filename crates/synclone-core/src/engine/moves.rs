//! Moving out is copying (the owner's rule of 29 Nov, item 13 of the
//! alpha.1 trial list; D-037). A file or folder moved out of a cloud
//! drive, to an ordinary folder or to another cloud drive, keeps its cloud
//! original: it shows again as a placeholder where it was, and nothing
//! goes into Synclone's trash. A move inside one drive stays a move.
//! Deleting still goes to the trash.

use anyhow::{anyhow, Result};

use super::sync::Outcome;
use super::Engine;
use crate::db::Item;
use crate::types::*;

impl Engine {
    /// Whether a "moved out" op is waiting for `p` (or a folder above it):
    /// then its absence here is not a delete.
    pub(crate) fn pending_move_out_covering(&self, d: DriveId, p: &RelPath) -> Result<bool> {
        Ok(self
            .db
            .ops_for(d)?
            .iter()
            .any(|o| o.kind == "movedout" && o.state != "failed" && p.starts_with(&o.path)))
    }

    /// Whether `p` (or a folder above it) came into `d` from another
    /// drive and has not been renamed, moved or deleted since.
    pub(crate) fn came_from_another_drive(&self, d: DriveId, p: &RelPath) -> bool {
        let g = self.came_in.lock().unwrap();
        g.iter()
            .any(|(id, at)| *id == d && RelPath::new(at).map(|at| p.starts_with(&at)).unwrap_or(false))
    }

    pub(crate) fn note_came_in(&self, d: DriveId, p: &RelPath) {
        self.came_in.lock().unwrap().insert((d, p.as_str().to_string()));
    }

    /// The name is no longer the one that came in.
    pub(crate) fn forget_came_in(&self, d: DriveId, p: &RelPath) {
        self.came_in.lock().unwrap().remove(&(d, p.as_str().to_string()));
    }

    /// `p` left drive `d`. Its cloud original stays; show it as a
    /// placeholder again. Makes no remote calls.
    pub(crate) fn moved_out(&self, d: &Drive, p: &RelPath) -> Result<Outcome> {
        if self.provider.local_status(d, p)? != LocalStatus::Absent {
            // Still here: the move did not happen (or was undone).
            self.enqueue_reconcile(d.id, p, 0)?;
            return Ok(Outcome::Done);
        }
        let mut rows = self.db.subtree(d.id, p)?;
        if let Some(it) = self.db.item(d.id, p)? {
            if !rows.iter().any(|r| r.path == it.path) {
                rows.push(it);
            }
        }
        rows.sort_by_key(|r| r.path.depth());
        let mut kept = 0;
        for mut r in rows {
            if r.local_state == LocalState::Trashed {
                continue;
            }
            if r.remote.is_none() {
                // Never in the cloud: it simply lives elsewhere now.
                self.db.delete_item(d.id, &r.path)?;
                continue;
            }
            if !r.is_dir {
                r.local_state = LocalState::Placeholder;
                r.local_base = None;
                r.dirty = false;
                kept += 1;
            }
            // The copy that left took "Always keep on this device" with it.
            r.pinned = false;
            self.db.upsert_item(&r)?;
            let parent = r.path.parent().unwrap_or_default();
            if self.provider.is_populated(d, &parent) && self.provider.local_status(d, &r.path)? == LocalStatus::Absent
            {
                self.provider.upsert_placeholders(d, &parent, &[r.meta()])?;
            }
        }
        if kept > 0 || self.db.item(d.id, p)?.is_some() {
            self.db.log_activity(
                Some(d.id),
                Some(p),
                "move",
                &format!(
                    "{p} was moved out of {}; it stays in the cloud and shows here as a placeholder",
                    d.display_name
                ),
                false,
            );
        }
        Ok(Outcome::Done)
    }

    /// `to` in drive `d` arrived from `from` in drive `from_drive`. Files
    /// with content here are uploaded as new files by the usual reconcile;
    /// what was only in the other cloud (placeholders, and folders Windows
    /// never filled) is copied cloud to cloud. Nothing in `d`'s cloud is
    /// ever overwritten: a name that exists there is left to the conflict
    /// rules (keep both).
    pub(crate) async fn copy_in(
        &self,
        d: &Drive,
        to: &RelPath,
        from_drive: DriveId,
        from: &RelPath,
    ) -> Result<Outcome> {
        let src = self.drive(from_drive)?;
        if src.state != DriveState::Connected {
            return self.reconcile_tree(d, to);
        }
        let here = self.provider.local_status(d, to)?;
        if here == LocalStatus::Absent {
            return Ok(Outcome::Done);
        }
        let src_item = self.db.item(src.id, from)?;
        let is_dir = here == LocalStatus::Dir || src_item.as_ref().map(|i| i.is_dir).unwrap_or(false);
        let rows: Vec<Item> = if is_dir {
            // Folders not browsed are not indexed yet: list them all.
            let mut queue = vec![from.clone()];
            while let Some(dir) = queue.pop() {
                self.index_dir(&src, &dir).await?;
                for c in self.db.children(src.id, &dir)? {
                    if c.is_dir {
                        queue.push(c.path.clone());
                    }
                }
            }
            self.db.subtree(src.id, from)?
        } else {
            src_item.into_iter().collect()
        };
        let mut copied = 0;
        for r in rows {
            if r.is_dir || r.unsyncable.is_some() {
                continue;
            }
            if r.remote.is_none() {
                continue;
            }
            let Some(dest) = r.path.rebase(from, to) else { continue };
            let local = self.provider.local_status(d, &dest)?;
            let parent = dest.parent().unwrap_or_default();
            let parent_populated = self.provider.is_populated(d, &parent);
            // A placeholder, or nothing on disk yet (inside a folder Windows
            // had not filled when it moved).
            let only_in_cloud = matches!(local, LocalStatus::Placeholder | LocalStatus::Absent);
            if !only_in_cloud {
                continue;
            }
            if self.stat_remote(d, &dest).await?.is_some() {
                // Never overwrite: the conflict rules decide (keep both).
                self.enqueue_reconcile(d.id, &dest, 0)?;
                continue;
            }
            self.cloud(&src)
                .copy_to(&r.path, &self.cloud(d), &dest)
                .await
                .map_err(|e| {
                    anyhow!(
                        "copying {} from {} to {}: {e}",
                        r.path,
                        src.display_name,
                        d.display_name
                    )
                })?;
            let m = self
                .stat_remote(d, &dest)
                .await?
                .ok_or_else(|| anyhow!("{dest} is not in {} after copying it", d.display_name))?;
            let it = Item::new_remote(d.id, dest.clone(), m);
            self.db.upsert_item(&it)?;
            if local == LocalStatus::Placeholder || parent_populated {
                self.provider.upsert_placeholders(d, &parent, &[it.meta()])?;
                self.provider.refresh_in_sync(d, &dest)?;
            }
            copied += 1;
        }
        if copied > 0 && is_dir {
            // The copied folders are this drive's now: index them, so the
            // folder shows them when Windows asks.
            let mut queue = vec![to.clone()];
            while let Some(dir) = queue.pop() {
                self.index_dir(d, &dir).await?;
                for c in self.db.children(d.id, &dir)? {
                    if c.is_dir {
                        queue.push(c.path.clone());
                    }
                }
            }
        }
        if copied > 0 {
            self.db.log_activity(
                Some(d.id),
                Some(to),
                "move",
                &format!(
                    "Copied {copied} file{} of {from} from {} to {}",
                    if copied == 1 { "" } else { "s" },
                    src.display_name,
                    d.display_name
                ),
                false,
            );
        }
        self.reconcile_tree(d, to)
    }

    /// Queue a reconcile for `p` and everything on disk beneath it.
    fn reconcile_tree(&self, d: &Drive, p: &RelPath) -> Result<Outcome> {
        self.enqueue_reconcile(d.id, p, 0)?;
        for e in self.provider.scan(d)? {
            if e.path.starts_with(p) && &e.path != p {
                self.enqueue_reconcile(d.id, &e.path, 0)?;
            }
        }
        Ok(Outcome::Done)
    }
}
