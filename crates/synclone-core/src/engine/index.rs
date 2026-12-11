//! The remote index: a breadth-first crawler that lists one folder at a
//! time and diffs each listing against the state DB (PLAN.md §4.2, §4.3).
//!
//! Memory stays bounded by the largest single folder plus the queue of
//! folder paths still to list. Deletions are applied only after the whole
//! poll succeeded: a failed listing keeps the cache and deletes nothing.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use synclone_rclone::{ErrorKind, ListOpts, RcloneError, RemoteEntry};

use super::Engine;
use crate::compare::{remote_meta, Verdict, VersionRules};
use crate::db::{Db, Item};
use crate::names::{case_collisions, unsyncable_reason};
use crate::types::*;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollReport {
    pub listed_dirs: usize,
    pub added: usize,
    pub modified: usize,
    pub deleted: usize,
    pub renamed: Vec<(RelPath, RelPath)>,
    pub unsyncable: usize,
}

impl PollReport {
    pub fn changes(&self) -> usize {
        self.added + self.modified + self.deleted + self.renamed.len()
    }
}

/// What happened to one item in a poll; the sync layer decides what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteChange {
    Added,
    Modified,
    Deleted,
    Renamed { from: RelPath },
}

pub(crate) struct DirTask {
    pub(crate) path: RelPath,
    /// The folder or one above it is pinned ("save to device").
    pub(crate) pinned: bool,
}

impl Engine {
    fn list_opts(&self, d: &Drive) -> ListOpts {
        ListOpts {
            hash_types: d.hash_type.iter().cloned().collect(),
            ..Default::default()
        }
    }

    /// Path relative to the drive for an rclone listing entry.
    fn rel_of(&self, d: &Drive, e: &RemoteEntry) -> Option<RelPath> {
        let root = d.root_path.trim_matches('/');
        let p = e.path.trim_matches('/');
        let rel = if root.is_empty() {
            p
        } else {
            p.strip_prefix(root)?.trim_start_matches('/')
        };
        RelPath::new(rel).filter(|r| !r.is_root())
    }

    pub(crate) fn is_pinned_path(&self, d: DriveId, p: &RelPath) -> Result<bool> {
        if let Some(it) = self.db.item(d, p)? {
            if it.pinned {
                return Ok(true);
            }
        }
        for a in p.ancestors() {
            if let Some(it) = self.db.item(d, &a)? {
                if it.pinned {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// List one folder live and update the index (used for folders the
    /// user opens before the crawler gets there). Returns child folders.
    pub async fn index_dir(&self, drive: &Drive, dir: &RelPath) -> Result<PollReport> {
        let mut report = PollReport::default();
        let mut missing = Vec::new();
        let pinned = self.is_pinned_path(drive.id, dir)?;
        self.list_and_diff(
            drive,
            &DirTask {
                path: dir.clone(),
                pinned,
            },
            &mut report,
            &mut missing,
        )
        .await?;
        self.apply_missing(drive, missing, &mut report).await?;
        Ok(report)
    }

    /// Crawl the whole drive and apply every difference (one poll).
    pub async fn poll_drive(&self, drive_id: DriveId) -> Result<PollReport> {
        let drive = self.drive(drive_id)?;
        if drive.state != DriveState::Connected {
            return Ok(PollReport::default());
        }
        // A drive showing one folder: if that folder is gone, hold the
        // drive instead of reading its absence as deleted files (D-034).
        if !self.check_root(drive.id).await? {
            self.db.set_last_poll(drive.id, self.now())?;
            return Ok(PollReport::default());
        }
        let drive = self.drive(drive_id)?;
        self.db.ensure_root(drive.id)?;
        let mut report = PollReport::default();
        let mut missing: Vec<Item> = Vec::new();
        let mut queue = VecDeque::new();
        let root_pinned = self.is_pinned_path(drive.id, &RelPath::root())?;
        queue.push_back(DirTask {
            path: RelPath::root(),
            pinned: root_pinned,
        });
        while let Some(task) = queue.pop_front() {
            let subdirs = self.list_and_diff(&drive, &task, &mut report, &mut missing).await?;
            for (p, pinned) in subdirs {
                queue.push_back(DirTask { path: p, pinned });
            }
        }
        // Files the records held in the cloud that are gone now, those in
        // gone folders included (D-061).
        let mut held = 0u64;
        for m in missing.iter().filter(|m| m.remote.is_some()) {
            held += if m.is_dir {
                self.db.count_files_in_cloud_under(drive.id, &m.path)?.max(0) as u64
            } else {
                1
            };
        }
        self.apply_missing(&drive, missing, &mut report).await?;
        self.note_cloud_contents(&drive, held)?;
        self.db.set_last_poll(drive.id, self.now())?;
        if report.changes() > 0 {
            self.db.log_activity(
                Some(drive.id),
                None,
                "poll",
                &format!(
                    "{}: {} new, {} changed, {} removed, {} renamed in the cloud",
                    drive.display_name,
                    report.added,
                    report.modified,
                    report.deleted,
                    report.renamed.len()
                ),
                false,
            );
        }
        Ok(report)
    }

    /// Whether the folder at `p` is one the cloud would not list, still as
    /// the cloud reported it then and for less than a day: then it is not
    /// listed again. Asks the cloud about the folder itself (one stat,
    /// which the cloud answers for a locked vault).
    async fn still_closed(&self, drive: &Drive, p: &RelPath) -> bool {
        const DAY_MS: i64 = 24 * 3600 * 1000;
        let key = (drive.id, p.as_str().to_string());
        let Some((sign, at)) = self.closed.lock().unwrap().get(&key).copied() else {
            return false;
        };
        let now = match self.cloud(drive).stat(p, &ListOpts::default()).await {
            Ok(Some(e)) => Some(closed_sign(&e)),
            _ => None,
        };
        if now == Some(sign) && self.now() - at < DAY_MS {
            tracing::debug!("{}: {p} is still closed to Synclone; not listed", drive.display_name);
            return true;
        }
        self.closed.lock().unwrap().remove(&key);
        false
    }

    /// List `task.path`, diff it against the DB, write the changes, and
    /// return its subfolders (with inherited pin state). Items missing from
    /// the listing are appended to `missing` (applied at the end).
    pub(crate) async fn list_and_diff(
        &self,
        drive: &Drive,
        task: &DirTask,
        report: &mut PollReport,
        missing: &mut Vec<Item>,
    ) -> Result<Vec<(RelPath, bool)>> {
        if !task.path.is_root() && self.still_closed(drive, &task.path).await {
            return Ok(Vec::new());
        }
        let entries = match self.cloud(drive).list(&task.path, &self.list_opts(drive)).await {
            Ok(e) => e,
            // The folder vanished since its parent was listed: the parent's
            // next listing reports it.
            Err(e) if e.is_not_found() && !task.path.is_root() => return Ok(Vec::new()),
            // One folder the cloud will not list (OneDrive's locked
            // Personal Vault: "ObjectHandle is Invalid", 4 Dec retest
            // logs): check the rest. Nothing under it is compared, so
            // nothing there can be read as deleted. Network trouble and
            // rate limits still stop the check, to be retried as usual.
            Err(e)
                if !task.path.is_root()
                    && matches!(&e, super::cloud::CloudError::Rclone(_))
                    && !matches!(
                        e.kind(),
                        Some(
                            synclone_rclone::ErrorKind::Network
                                | synclone_rclone::ErrorKind::RateLimited
                                | synclone_rclone::ErrorKind::Refused
                        )
                    ) =>
            {
                // A folder that is gone answers like this too on OneDrive
                // (an error, where others say "not there"; D-051): asked
                // about directly, it is plainly not there. That is the
                // case above, not a folder the cloud keeps closed.
                let st = self.cloud(drive).stat(&task.path, &ListOpts::default()).await;
                let gone = match &st {
                    Ok(None) => true,
                    Ok(Some(_)) => false,
                    Err(se) => self.folder_is_gone(drive, &task.path, se).await,
                };
                if gone {
                    tracing::debug!("{}: {} is gone in the cloud: {e:#}", drive.display_name, task.path);
                    return Ok(Vec::new());
                }
                // Not asked again while the cloud reports the folder as it
                // is now: each listing put two errors in rclone's log, at
                // every check (42 in one round's log, 10 Dec; D-066).
                let seen = st.as_ref().ok().and_then(|o| o.as_ref()).map(closed_sign);
                if let Some(sign) = seen {
                    self.closed
                        .lock()
                        .unwrap()
                        .insert((drive.id, task.path.as_str().to_string()), (sign, self.now()));
                }
                // OneDrive reports a folder's total size: an empty vault
                // hides nothing, and nothing is said of it. Where the size
                // is not known (-1), it may hide files.
                let hides = !matches!(seen, Some((0, _)));
                let key = format!("unlistable:{}:{}", drive.id, task.path);
                let said = self.db.setting(&key)?;
                if said.is_none() {
                    tracing::warn!(
                        "{}: could not list {}, passed over until it changes: {e:#}",
                        drive.display_name,
                        task.path
                    );
                } else {
                    tracing::debug!("{}: could not list {}, skipped: {e:#}", drive.display_name, task.path);
                }
                if said.is_none() && !hides {
                    self.db.set_setting(&key, "0")?;
                }
                if hides && said.as_deref() != Some("1") {
                    self.db.set_setting(&key, "1")?;
                    self.db.log_activity(
                        Some(drive.id),
                        Some(&task.path),
                        "poll",
                        &format!(
                            "{}: the cloud did not let Synclone read the folder \u{201c}{}\u{201d}; the rest is checked as usual",
                            drive.display_name, task.path
                        ),
                        false,
                    );
                }
                return Ok(Vec::new());
            }
            Err(e) => return Err(e.into()),
        };
        report.listed_dirs += 1;
        // An upload still being written, by this computer or by another
        // (SFTP, FTP, SMB, a local folder): not a file yet. Left out here,
        // it gets no entry, and one taken in by an earlier listing goes
        // like any file that is no longer in the cloud.
        let entries: Vec<_> = entries
            .into_iter()
            .filter(|e| e.is_dir || !crate::ignore::is_upload_in_progress_name(&e.name))
            .collect();
        let rules = VersionRules::for_drive(drive);
        let name_rules = self.provider.name_rules();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        let collisions: HashSet<String> = if name_rules.case_insensitive {
            case_collisions(names.iter().copied()).into_iter().collect()
        } else {
            HashSet::new()
        };
        let listed_names: HashSet<String> = entries.iter().map(|e| e.name.clone()).collect();

        let mut subdirs = Vec::new();
        let mut placeholders: Vec<ItemMeta> = Vec::new();
        let mut changed: Vec<(RelPath, RemoteChange)> = Vec::new();
        let tags_work = self.tags_work(drive);
        let mut learn: Vec<RelPath> = Vec::new();
        let mut rename_candidates: Vec<(RelPath, crate::types::RemoteMeta, Item)> = Vec::new();
        {
            let mut conn = self.db.lock();
            let tx = conn.transaction()?;
            let known: HashMap<String, Item> = Db::children_on(&tx, drive.id, &task.path)?
                .into_iter()
                .map(|i| (i.path.name().to_string(), i))
                .collect();
            let mut seen: HashSet<String> = HashSet::new();
            for e in &entries {
                let Some(rel) = self.rel_of(drive, e) else { continue };
                if rel.parent().as_ref() != Some(&task.path) {
                    continue;
                }
                let meta = remote_meta(e, drive.hash_type.as_deref());
                let reason = unsyncable_reason(&e.name, name_rules).or_else(|| {
                    collisions
                        .contains(&e.name)
                        .then(|| "another item differs from this name only in letter case".to_string())
                });
                seen.insert(e.name.clone());
                match known.get(&e.name) {
                    Some(k) if k.is_dir == meta.is_dir => {
                        let mut it = k.clone();
                        let was_absent = k.remote.is_none();
                        let verdict = k.remote.as_ref().map(|r| rules.compare(r, &meta));
                        let differs = match &k.remote {
                            Some(r) => verdict == Some(Verdict::Changed) || r.id != meta.id,
                            None => true,
                        };
                        // A new time on the same ID and size (Drime): not
                        // counted as a change, since the service does this
                        // by itself, but a file with content here is
                        // looked at, and its content compared (D-047).
                        let restamped = !differs && verdict == Some(Verdict::Restamped);
                        if restamped {
                            it.remote = Some(meta.clone());
                            Db::upsert_item_on(&tx, &it)?;
                            if it.unsyncable.is_none() {
                                changed.push((rel.clone(), RemoteChange::Modified));
                            }
                        }
                        // In sync, on a service that names its content and
                        // answers (D-048), and the name not on record yet:
                        // a look at the file asks for it, once.
                        if tags_work
                            && verdict == Some(Verdict::Same)
                            && !differs
                            && !meta.is_dir
                            && it.synced.is_some()
                            && it.synced_tag.is_none()
                            && it.local_state == LocalState::Downloaded
                            && it.unsyncable.is_none()
                        {
                            learn.push(rel.clone());
                        }
                        if differs || it.unsyncable != reason {
                            it.remote = Some(meta.clone());
                            it.unsyncable = reason.clone();
                            Db::upsert_item_on(&tx, &it)?;
                            if differs && !meta.is_dir {
                                report.modified += 1;
                                changed.push((
                                    rel.clone(),
                                    if was_absent {
                                        RemoteChange::Added
                                    } else {
                                        RemoteChange::Modified
                                    },
                                ));
                                if it.local_state == LocalState::Placeholder && it.unsyncable.is_none() {
                                    placeholders.push(it.meta());
                                }
                            }
                        }
                        if meta.is_dir && it.unsyncable.is_none() && it.local_state != LocalState::Trashed {
                            subdirs.push((rel.clone(), task.pinned || it.pinned));
                        }
                    }
                    other => {
                        if let Some(k) = other {
                            // File became folder or the other way round.
                            missing.push(k.clone());
                        }
                        // A new path. Maybe a known item moved here (same ID)?
                        if let Some(id) = meta.id.as_deref() {
                            if let Some(old) = Db::item_by_remote_id_on(&tx, drive.id, id)? {
                                if old.path != rel && old.is_dir == meta.is_dir {
                                    rename_candidates.push((rel.clone(), meta.clone(), old));
                                    continue;
                                }
                            }
                        }
                        let mut it = Item::new_remote(drive.id, rel.clone(), meta.clone());
                        it.unsyncable = reason.clone();
                        Db::upsert_item_on(&tx, &it)?;
                        report.added += 1;
                        if reason.is_some() {
                            report.unsyncable += 1;
                        } else {
                            placeholders.push(it.meta());
                            changed.push((rel.clone(), RemoteChange::Added));
                            if meta.is_dir {
                                subdirs.push((rel.clone(), task.pinned));
                            }
                        }
                    }
                }
            }
            for (name, k) in &known {
                if !seen.contains(name) && k.remote.is_some() {
                    missing.push(k.clone());
                }
            }
            Db::set_listed_at_on(&tx, drive.id, &task.path, self.now())?;
            tx.commit()?;
        }

        // Renames by ID: only if the old path is really gone remotely
        // (Drive lets one file have several parents).
        for (new_path, meta, old) in rename_candidates {
            // A rename made here is on its way to the cloud and this
            // listing met it half done: the step that renames keeps the
            // record, and nothing is read from it as a change in the cloud
            // (2d on OneDrive in the round of 10 Dec, D-056).
            if self.own_rename_under_way(drive.id, &old.path, &new_path)? {
                tracing::info!(
                    "{} is listed as {} while a rename made here is under way; left to that rename",
                    old.path,
                    new_path
                );
                missing.retain(|m| m.path != old.path);
                continue;
            }
            let old_parent = old.path.parent().unwrap_or_default();
            let old_gone = if old_parent == task.path {
                !listed_names.contains(old.path.name())
            } else {
                match self.cloud(drive).stat(&old.path, &ListOpts::default()).await {
                    Ok(None) => true,
                    Ok(Some(e)) => e.id.as_deref() != meta.id.as_deref(),
                    Err(e) => return Err(e.into()),
                }
            };
            if old_gone {
                self.db.move_subtree(drive.id, &old.path, &new_path)?;
                let mut it = self.db.item(drive.id, &new_path)?.unwrap_or(old.clone());
                let content_changed = it.remote.as_ref().map(|r| !rules.same(r, &meta)).unwrap_or(true);
                it.remote = Some(meta.clone());
                self.db.upsert_item(&it)?;
                // The old path may already be in `missing` (its folder was listed first).
                missing.retain(|m| {
                    !(m.path == old.path && m.remote.as_ref().and_then(|r| r.id.as_deref()) == meta.id.as_deref())
                });
                report.renamed.push((old.path.clone(), new_path.clone()));
                changed.push((new_path.clone(), RemoteChange::Renamed { from: old.path.clone() }));
                if content_changed && !meta.is_dir {
                    changed.push((new_path.clone(), RemoteChange::Modified));
                }
                if meta.is_dir {
                    subdirs.push((new_path, task.pinned || it.pinned));
                }
            } else {
                let it = Item::new_remote(drive.id, new_path.clone(), meta.clone());
                self.db.upsert_item(&it)?;
                report.added += 1;
                placeholders.push(it.meta());
                changed.push((new_path.clone(), RemoteChange::Added));
                if meta.is_dir {
                    subdirs.push((new_path, task.pinned));
                }
            }
        }

        if !placeholders.is_empty() && self.provider.is_populated(drive, &task.path) {
            if let Err(e) = self.provider.upsert_placeholders(drive, &task.path, &placeholders) {
                tracing::warn!("placeholders in {}: {e}", task.path);
            }
        }
        for p in &learn {
            self.enqueue_reconcile(drive.id, p, 0)?;
        }
        for (p, c) in changed {
            self.on_remote_change(drive, &p, &c, task.pinned)?;
        }
        Ok(subdirs)
    }

    /// Items missing from their folder's listing: deleted remotely.
    pub(crate) async fn apply_missing(&self, drive: &Drive, missing: Vec<Item>, report: &mut PollReport) -> Result<()> {
        // The drive's folder may have gone between listings: then nothing
        // was deleted, the whole drive is missing (D-034).
        if !missing.is_empty() && drive.is_folder_drive() && !self.check_root(drive.id).await? {
            return Ok(());
        }
        for m in missing {
            // Skip if it was renamed away or re-created meanwhile.
            let Some(cur) = self.db.item(drive.id, &m.path)? else {
                continue;
            };
            if cur.remote.is_none()
                || cur.remote.as_ref().and_then(|r| r.id.clone()) != m.remote.as_ref().and_then(|r| r.id.clone())
            {
                continue;
            }
            if cur.remote.as_ref().map(|r| r.is_dir) != m.remote.as_ref().map(|r| r.is_dir) {
                continue;
            }
            report.deleted += 1;
            self.on_remote_deleted(drive, &cur)?;
        }
        Ok(())
    }
}

impl Db {
    pub fn item_by_remote_id_on(c: &rusqlite::Connection, drive: DriveId, id: &str) -> rusqlite::Result<Option<Item>> {
        use rusqlite::OptionalExtension;
        let mut st = c.prepare_cached(
            "SELECT drive_id, path, is_dir, remote_id, remote_size, remote_mtime, remote_hash, local_state, pinned, synced_size, synced_mtime, synced_hash, local_size, local_mtime, dirty, unsyncable, synced_id, synced_sum, synced_tag FROM items INDEXED BY items_remote_id WHERE drive_id = ?1 AND remote_id = ?2 AND remote_size IS NOT NULL LIMIT 1",
        )?;
        st.query_row(rusqlite::params![drive, id], crate::db::item_row)
            .optional()
    }
}

/// Classify a listing error for callers.
pub fn is_rate_limited(e: &anyhow::Error) -> bool {
    e.chain()
        .find_map(|c| c.downcast_ref::<RcloneError>())
        .map(|r| r.kind == ErrorKind::RateLimited)
        .unwrap_or(false)
}

/// What the cloud reports of a folder it will not list: its size (the
/// total of its content on OneDrive, -1 where unknown) and its time.
fn closed_sign(e: &RemoteEntry) -> (i64, Option<i64>) {
    (e.size, e.mod_time.map(|t| t.timestamp_millis()))
}
