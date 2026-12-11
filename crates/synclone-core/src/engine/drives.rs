//! Drive management: import existing remotes, add new ones through the
//! sign-in flow, disconnect without touching remote data (PLAN.md §1.1, §6.5).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{Map, Value};
use synclone_rclone::config_flow::{self, Answer, FlowEvent, FlowSettings};
use synclone_rclone::ConfigQuestion;

use super::Engine;
use crate::scope;
use crate::types::*;

/// Friendly names for the backends people are most likely to connect.
/// What separates the plain sentence of a failed sign-in from its
/// technical text. The wizard shows what follows under "Details".
pub const DETAILS_MARK: &str = "\n\nDetails: ";

/// A failed sign-in in one short paragraph: what happened and what to try
/// (O2 of the 10 Dec round, D-052). No codes, addresses or rclone words;
/// those stay in the technical text.
pub fn plain_sign_in_failure(kind: &str, technical: &str) -> String {
    let service = service_name(kind);
    let t = technical.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["sign-in timed out"]) {
        format!("The sign-in to {service} was not finished in time. Nothing was connected. Try again, and finish signing in in the browser.")
    } else if has(&["cancelled", "canceled", "access_denied"]) {
        format!("The sign-in to {service} was cancelled or did not finish. Nothing was connected. Try again when you are ready.")
    } else if kind == "onedrive"
        && has(&[
            "failed to query root",
            "failed to query available drives",
            "no drives found",
        ])
    {
        "You are signed in, but Microsoft would not let Synclone open this account's OneDrive. Nothing was connected. \
         Open OneDrive in your browser once, wait a few minutes, then try again."
            .into()
    } else if has(&[
        "no such host",
        "dial tcp",
        "connection refused",
        "network is unreachable",
        "timeout",
        "timed out",
        "tls handshake",
        "error sending request",
    ]) {
        format!("Synclone could not reach {service}. Nothing was connected. Check your internet connection, then try again.")
    } else if has(&[
        "401",
        "unauthorized",
        "invalid_grant",
        "invalid token",
        "bad token",
        "access token",
        "forbidden",
        "403",
    ]) {
        format!(
            "The sign-in was not accepted by {service}. Nothing was connected. Check what you entered, then try again."
        )
    } else {
        format!("Synclone could not connect to {service}. Nothing was connected. Wait a few minutes, then try again.")
    }
}

pub fn service_name(kind: &str) -> &str {
    match kind {
        "drive" => "Google Drive",
        "onedrive" => "OneDrive",
        "drime" => "Drime",
        "dropbox" => "Dropbox",
        "box" => "Box",
        "pcloud" => "pCloud",
        "mega" => "MEGA",
        "protondrive" => "Proton Drive",
        "s3" => "S3",
        "sftp" => "SFTP",
        "webdav" => "WebDAV",
        other => other,
    }
}

/// How long a missing drive folder must stay missing to count as removed.
pub const ROOT_CHECK_DELAY_MS: i64 = 2_000;

/// rclone types that show another remote (or a folder of it) under a new
/// name. The overlap check looks through them to the storage underneath.
const WRAPPERS: &[&str] = &["alias", "crypt", "chunker", "compress", "hasher"];

/// Where a folder of a remote really is, underneath any wrappers: a remote
/// that stores data itself (`gdrive:`), or a local folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Underlying {
    pub storage: String,
    pub path: String,
}

/// A signed-in account the wizard can use again (D-034).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Account {
    /// rclone remote name.
    pub remote: String,
    /// Names of the drives that already use it.
    pub drives: Vec<String>,
}

/// What the wizard learns about a folder before connecting it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FolderCheck {
    /// Normalised folder path ("" for the whole cloud).
    pub root_path: String,
    /// rclone form, `remote:Folder/Subfolder`.
    pub location: String,
    /// Default drive name: the folder's name (or the service's), made unique.
    pub suggested_name: String,
}

/// What a disconnect would leave behind.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PendingWork {
    /// Files with local changes not yet uploaded.
    pub unsynced: Vec<RelPath>,
}

impl Engine {
    pub fn drives(&self) -> Result<Vec<Drive>> {
        Ok(self.db.drives()?)
    }

    pub fn drive(&self, id: DriveId) -> Result<Drive> {
        self.db.drive(id)?.ok_or_else(|| anyhow!("no cloud drive with id {id}"))
    }

    pub fn drive_by_name(&self, name: &str) -> Result<Drive> {
        let all = self.db.drives()?;
        all.iter()
            .find(|d| d.display_name.eq_ignore_ascii_case(name))
            .or_else(|| all.iter().find(|d| d.remote_name == name))
            .cloned()
            .ok_or_else(|| anyhow!("no cloud drive named \"{name}\""))
    }

    /// A display name not used by another drive: `base`, `base 2`, ...
    pub fn unique_display_name(&self, base: &str) -> Result<String> {
        let taken: Vec<String> = self
            .db
            .drives()?
            .into_iter()
            .map(|d| d.display_name.to_lowercase())
            .collect();
        let base = sanitize_folder_name(base);
        if !taken.contains(&base.to_lowercase()) {
            return Ok(base);
        }
        for n in 2.. {
            let c = format!("{base} {n}");
            if !taken.contains(&c.to_lowercase()) {
                return Ok(c);
            }
        }
        unreachable!()
    }

    /// A remote name not in rclone's config: `base`, `base2`, ...
    pub async fn unique_remote_name(&self, base: &str) -> Result<String> {
        let existing = self.api.list_remotes().await?;
        let base: String = base
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        // One-letter names read as drive letters on Windows ("C:").
        let base = match base.len() {
            0 => "cloud".to_string(),
            1 => format!("{base}-cloud"),
            _ => base,
        };
        if !existing.contains(&base) {
            return Ok(base);
        }
        for n in 2.. {
            let c = format!("{base}{n}");
            if !existing.contains(&c) {
                return Ok(c);
            }
        }
        unreachable!()
    }

    /// How this drive tells a changed file from an unchanged one (D-050).
    pub fn compare_method(&self, d: &Drive) -> crate::compare::CompareMethod {
        self.rules(d).method()
    }

    /// Say in the log how a drive that was just connected compares files,
    /// with the facts behind it; returns the sentence for a person.
    fn note_compare_method(&self, d: &Drive) -> String {
        let m = self.compare_method(d);
        tracing::info!(
            "{} ({}): changes are told by {} (hash: {}, keeps file times: {}, time tolerance: {} ms)",
            d.display_name,
            d.provider_type,
            m.key(),
            d.hash_type.as_deref().unwrap_or("none"),
            d.keeps_mod_times,
            d.time_tolerance_ns / 1_000_000
        );
        format!("How changes are told: {}", m.describe())
    }

    /// Ask the remote what it can do and store the comparison rules.
    pub async fn probe_drive(&self, drive: &mut Drive) -> Result<()> {
        let info = self.cloud(drive).fsinfo().await?;
        drive.hash_type = info.preferred_hash();
        drive.keeps_mod_times = info.keeps_mod_times();
        drive.time_tolerance_ns = info.time_tolerance_ns();
        // OneDrive for Business / SharePoint may rewrite Office files on
        // upload, changing their hash: compare by size and time there.
        if drive.provider_type == "onedrive" {
            let cfg = self.api.config_get(&drive.remote_name).await.unwrap_or_default();
            let t = cfg.get("drive_type").and_then(Value::as_str).unwrap_or("");
            if t == "business" || t == "documentLibrary" {
                drive.hash_type = None;
            }
        }
        self.db.update_drive(drive)?;
        Ok(())
    }

    fn new_drive(&self, remote: &str, kind: &str, display: String, imported: bool) -> Drive {
        Drive {
            id: 0,
            remote_name: remote.to_string(),
            display_name: display,
            root_path: String::new(),
            provider_type: kind.to_string(),
            added_at: self.now(),
            paused: false,
            state: DriveState::Connected,
            imported,
            hash_type: None,
            time_tolerance_ns: 1_000_000_000,
            keeps_mod_times: true,
            poll_interval_secs: self.settings.default_poll_secs,
            attention: None,
        }
    }

    async fn insert_and_register(&self, mut d: Drive) -> Result<Drive> {
        d.id = self.db.insert_drive(&d)?;
        self.db.ensure_root(d.id)?;
        if let Err(e) = self.probe_drive(&mut d).await {
            tracing::warn!("could not read capabilities of {}: {e}", d.remote_name);
        }
        if d.state == DriveState::Connected {
            self.provider.register_drive(&d)?;
        }
        let how = self.note_compare_method(&d);
        self.db.log_activity_with(
            Some(d.id),
            None,
            "drive",
            &format!("Connected {}", d.display_name),
            Some(&how),
            false,
        );
        Ok(d)
    }

    /// Remotes in the rclone config that are not drives yet become drives
    /// (PLAN.md §1.1). Returns the new drives.
    pub async fn import_remotes(&self) -> Result<Vec<Drive>> {
        if self.db.setting("import_remotes")?.as_deref() == Some("false") {
            return Ok(Vec::new());
        }
        let remotes = self.api.list_remotes().await?;
        let hidden: Vec<String> = self
            .db
            .setting("hidden_remotes")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut added = Vec::new();
        for r in remotes {
            let left_out = self
                .settings
                .only_remotes
                .as_ref()
                .map(|only| !only.contains(&r))
                .unwrap_or(false);
            if left_out || hidden.contains(&r) || self.db.drive_by_remote(&r)?.is_some() {
                continue;
            }
            let cfg = self.api.config_get(&r).await.unwrap_or_default();
            let kind = cfg.get("type").and_then(Value::as_str).unwrap_or("").to_string();
            // The live-test aliases (PLAN.md §7 layer 4) are test fixtures:
            // only a trial that names them in SYNCLONE_ONLY_REMOTES gets them.
            let named = self.settings.only_remotes.as_ref().is_some_and(|o| o.contains(&r));
            if !named && is_test_alias(&cfg) {
                continue;
            }
            // Never two drives on the same files (D-034).
            if let Some(other) = self.overlapping_drive(&r, "", None).await? {
                tracing::info!(
                    "not importing {r}: its files are already synced by {}",
                    other.display_name
                );
                self.db.log_activity(
                    None,
                    None,
                    "drive",
                    &format!(
                        "Did not add \u{201c}{r}\u{201d}: its files are already synced by \u{201c}{}\u{201d}",
                        other.display_name
                    ),
                    false,
                );
                continue;
            }
            let display = self.unique_display_name(&r)?;
            let d = self.new_drive(&r, &kind, display, true);
            let d = self.insert_and_register(d).await?;
            let _ = self.refresh_account(&d).await;
            added.push(d);
        }
        Ok(added)
    }

    /// The "Add cloud storage" flow in one step: sign in, then connect the
    /// whole cloud (`root_path` "") or one folder of it.
    pub async fn add_drive(
        &self,
        kind: &str,
        display_name: Option<&str>,
        parameters: Map<String, Value>,
        root_path: &str,
        ask: &mut (dyn FnMut(&ConfigQuestion) -> Answer + Send),
        events: &mut (dyn FnMut(FlowEvent) + Send),
    ) -> Result<Drive> {
        let root = scope::normalize_root(root_path)?;
        if let Some(n) = display_name {
            // Refuse a clashing name before anyone signs in.
            self.unique_display_name(n)?;
        }
        let remote = self
            .sign_in(
                kind,
                display_name.unwrap_or(service_name(kind)),
                parameters,
                ask,
                events,
            )
            .await?;
        let display = display_name
            .map(str::to_string)
            .or_else(|| scope::folder_name(&root))
            .unwrap_or_else(|| service_name(kind).to_string());
        self.connect_folder(&remote, &root, Some(&display))
            .await
            .with_context(|| format!("signed in to {} (saved as {remote})", service_name(kind)))
    }

    /// Sign in to a service: create its rclone remote (browser sign-in,
    /// token or form) without connecting a drive yet. Returns the remote's
    /// name, made from `name_hint`. The remote is not imported as a
    /// whole-cloud drive by itself: the wizard connects it, whole or one
    /// folder (D-034).
    pub async fn sign_in(
        &self,
        kind: &str,
        name_hint: &str,
        parameters: Map<String, Value>,
        ask: &mut (dyn FnMut(&ConfigQuestion) -> Answer + Send),
        events: &mut (dyn FnMut(FlowEvent) + Send),
    ) -> Result<String> {
        if kind == "drive" && !self.google_available() && !crate::oauth::has_own_client(&parameters) {
            bail!("{}", crate::oauth::GOOGLE_UNAVAILABLE);
        }
        let remote = self.unique_remote_name(name_hint).await?;
        let mut parameters = parameters;
        let client = self.settings.google_client.as_ref();
        crate::oauth::apply_google_client(kind, &mut parameters, client);
        config_flow::create_remote(
            self.api.as_ref(),
            &remote,
            kind,
            parameters,
            ask,
            events,
            &FlowSettings::default(),
        )
        .await
        .map_err(|e| {
            let technical = format!(
                "could not set up {}: {}",
                service_name(kind),
                crate::oauth::redact(&e.to_string(), client)
            );
            anyhow::anyhow!("{}{DETAILS_MARK}{technical}", plain_sign_in_failure(kind, &technical))
        })?;
        self.keep_from_import(&remote)?;
        self.note_created_remote(&remote)?;
        Ok(remote)
    }

    /// Sign in again for a drive whose sign-in the service no longer
    /// accepts (D-056): the usual sign-in in the browser, then the drive,
    /// and every other drive on the same sign-in, is reached through the
    /// new one. Nothing in the cloud or on this computer is touched. A
    /// sign-in to another account is refused and changes nothing: the
    /// drive's records would otherwise be compared with a stranger's files.
    pub async fn sign_in_again(
        &self,
        id: DriveId,
        ask: &mut (dyn FnMut(&ConfigQuestion) -> Answer + Send),
        events: &mut (dyn FnMut(FlowEvent) + Send),
    ) -> Result<Drive> {
        let d = self.drive(id)?;
        let service = service_name(&d.provider_type);
        let old = d.remote_name.clone();
        // The user's own app registration, if the old sign-in had one.
        let mut params = Map::new();
        if let Ok(cfg) = self.api.config_get(&old).await {
            for k in ["client_id", "client_secret"] {
                if let Some(v) = cfg.get(k).filter(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
                    params.insert(k.to_string(), v.clone());
                }
            }
        }
        let new = self.sign_in(&d.provider_type, service, params, ask, events).await?;
        let drives = self.db.drives_on_remote(&old)?;
        let mut same = true;
        for dr in &drives {
            match self.same_account(dr, &new).await {
                Ok(true) => {}
                Ok(false) => same = false,
                Err(e) => {
                    let _ = self.api.config_delete(&new).await;
                    let _ = self.forget_created_remote(&new);
                    return Err(e.context(format!(
                        "could not check the new sign-in to {service}; nothing was changed"
                    )));
                }
            }
        }
        if !same {
            let _ = self.api.config_delete(&new).await;
            let _ = self.forget_created_remote(&new);
            bail!(
                "That sign-in is to a different {service} account than the one {} belongs to. Nothing was changed.                  Sign in again with the account this folder was connected with.",
                d.display_name
            );
        }
        for dr in &drives {
            self.db.set_drive_remote(dr.id, &new)?;
            self.hold_is_over(dr.id);
            self.db.run_drive_ops_now(dr.id)?;
            self.db.log_activity(
                Some(dr.id),
                None,
                "drive",
                &format!("{}: signed in to {service} again; syncing again", dr.display_name),
                false,
            );
        }
        tracing::info!("drives on {old} are now on the new sign-in {new}");
        // The old sign-in is of no use any more; only Synclone's own
        // record of it is removed.
        if let Err(e) = self.api.config_delete(&old).await {
            tracing::warn!("could not remove the old sign-in {old}: {e}");
        }
        let _ = self.forget_created_remote(&old);
        let d = self.drive(id)?;
        let _ = self.refresh_account(&d).await;
        Ok(d)
    }

    /// Whether the sign-in `remote` reaches the account `d` belongs to:
    /// something the drive knows by the service's own ID is there under
    /// the same ID. A drive that knows nothing yet is taken on trust,
    /// except that its folder must exist.
    async fn same_account(&self, d: &Drive, remote: &str) -> Result<bool> {
        let fs = format!("{remote}:");
        let mut asked = 0;
        for it in self.db.children(d.id, &RelPath::root())? {
            let Some(want) = it.remote.as_ref().and_then(|r| r.id.clone()) else {
                continue;
            };
            asked += 1;
            let found = self
                .api
                .stat(&fs, &d.remote_path(&it.path), &synclone_rclone::ListOpts::default())
                .await?;
            if found.and_then(|e| e.id) == Some(want) {
                return Ok(true);
            }
            if asked >= 5 {
                break;
            }
        }
        if asked > 0 {
            return Ok(false);
        }
        if d.root_path.is_empty() {
            return Ok(true);
        }
        Ok(self
            .api
            .stat(&fs, &d.root_path, &synclone_rclone::ListOpts::default())
            .await?
            .is_some())
    }

    /// Google Drive can be added without the user's own client.
    pub fn google_available(&self) -> bool {
        self.settings.google_client.is_some() || !self.settings.google_needs_own_client
    }

    pub(crate) fn keep_from_import(&self, remote: &str) -> Result<()> {
        let mut hidden: Vec<String> = self
            .db
            .setting("hidden_remotes")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if !hidden.iter().any(|h| h == remote) {
            hidden.push(remote.to_string());
            self.db
                .set_setting("hidden_remotes", &serde_json::to_string(&hidden)?)?;
        }
        Ok(())
    }

    /// Connect an existing remote, whole (CLI / tests).
    pub async fn connect_remote(&self, remote: &str, display_name: Option<&str>) -> Result<Drive> {
        self.connect_folder(remote, "", display_name).await
    }

    /// Connect a remote, whole (`root` "") or one folder of it, as a drive.
    /// The same remote can back several drives, one per folder, as long as
    /// no two of them overlap (D-034). Connecting the same folder again
    /// reconnects its drive.
    pub async fn connect_folder(&self, remote: &str, root: &str, display_name: Option<&str>) -> Result<Drive> {
        let root = scope::normalize_root(root)?;
        if let Some(d) = self.db.drive_by_location(remote, &root)? {
            return self.reconnect(d.id).await;
        }
        if !self.api.list_remotes().await?.iter().any(|r| r == remote) {
            bail!("rclone has no remote named \"{remote}\"");
        }
        let check = self.check_folder(remote, &root).await?;
        let cfg = self.api.config_get(remote).await.unwrap_or_default();
        let kind = cfg.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        let display = match display_name {
            Some(n) => self.unique_display_name(n)?,
            None if root.is_empty() => self.unique_display_name(remote)?,
            None => check.suggested_name,
        };
        let mut d = self.new_drive(remote, &kind, display, false);
        d.root_path = root;
        let d = self.insert_and_register(d).await?;
        if d.is_folder_drive() {
            tracing::info!("{} shows {}", d.display_name, d.location());
        }
        let _ = self.refresh_account(&d).await;
        Ok(d)
    }

    /// Connect a disconnected drive again: the same account and the same
    /// cloud folder it had, never more (bug 1 of the alpha.1 trial: the
    /// tray reconnected by account name and got the whole cloud). A
    /// connected drive is returned as it is.
    pub async fn reconnect(&self, id: DriveId) -> Result<Drive> {
        let mut d = self.drive(id)?;
        if d.state == DriveState::Connected {
            return Ok(d);
        }
        let root = d.root_path.clone();
        if let Some(other) = self.overlapping_drive(&d.remote_name, &root, Some(d.id)).await? {
            bail!("{}", overlap_message(&other, &root));
        }
        if d.is_folder_drive() && !self.root_present(&d).await? {
            bail!("There is no folder \u{201c}{root}\u{201d} in this cloud any more.");
        }
        // The folder disconnecting left behind is gone too: start afresh
        // (otherwise every file in the records would look deleted here).
        let fresh = self.provider.local_status(&d, &RelPath::root())? == LocalStatus::Absent;
        if fresh {
            self.db.clear_drive_state(d.id)?;
        }
        d.state = DriveState::Connected;
        d.attention = None;
        self.db.update_drive(&d)?;
        self.db.ensure_root(d.id)?;
        self.provider.register_drive(&d)?;
        if !fresh {
            self.resume(&d)?;
        }
        self.request_full_poll(d.id)?;
        let how = self.note_compare_method(&d);
        self.db.log_activity_with(
            Some(d.id),
            None,
            "drive",
            &format!("Connected {} again", d.display_name),
            Some(&how),
            false,
        );
        Ok(d)
    }

    /// After a reconnect: bring the folder back in line with the records
    /// kept at disconnect (item 12). Placeholders that disconnecting
    /// removed come back; downloads still exactly as recorded are shown in
    /// sync again; everything else (edited here, deleted here, new here) is
    /// reconciled by the usual rules, and the full poll that follows brings
    /// in what changed in the cloud. Unchanged files are never copied.
    fn resume(&self, d: &Drive) -> Result<()> {
        let mut rows = self.db.subtree(d.id, &RelPath::root())?;
        rows.sort_by_key(|r| r.path.depth());
        for r in rows {
            if r.local_state == LocalState::Trashed || r.unsyncable.is_some() {
                continue;
            }
            let st = self.provider.local_status(d, &r.path)?;
            let parent = r.path.parent().unwrap_or_default();
            if r.is_dir {
                match st {
                    LocalStatus::Absent if r.remote.is_some() && r.local_state == LocalState::Placeholder => {
                        if self.provider.is_populated(d, &parent) {
                            self.provider.upsert_placeholders(d, &parent, &[r.meta()])?;
                        }
                    }
                    _ => self.enqueue_reconcile(d.id, &r.path, 0)?,
                }
                continue;
            }
            match (r.local_state, st) {
                (LocalState::Placeholder, LocalStatus::Absent) if r.remote.is_some() => {
                    if self.provider.is_populated(d, &parent) {
                        self.provider.upsert_placeholders(d, &parent, &[r.meta()])?;
                    }
                }
                (LocalState::Downloaded, LocalStatus::File(fp)) if r.synced.is_some() && r.local_base == Some(fp) => {
                    self.provider.set_state(d, &r.path, LocalState::Downloaded)?;
                }
                _ => self.enqueue_reconcile(d.id, &r.path, 0)?,
            }
        }
        // New files made here while disconnected.
        self.scan_drive(d.id)?;
        Ok(())
    }

    /// Before connecting `root` of `remote`: it must be a folder there, and
    /// no connected drive may already sync it, part of it, or a folder
    /// around it. Returns the default name for the drive.
    pub async fn check_folder(&self, remote: &str, root: &str) -> Result<FolderCheck> {
        let root = scope::normalize_root(root)?;
        if let Some(other) = self.overlapping_drive(remote, &root, None).await? {
            bail!("{}", overlap_message(&other, &root));
        }
        if !root.is_empty() {
            match self.api.stat(&format!("{remote}:"), &root, &Default::default()).await {
                Ok(Some(e)) if e.is_dir => {}
                Ok(Some(_)) => bail!("\u{201c}{root}\u{201d} is a file, not a folder."),
                Ok(None) => bail!("There is no folder \u{201c}{root}\u{201d} in this cloud."),
                Err(e) if e.is_not_found() => bail!("There is no folder \u{201c}{root}\u{201d} in this cloud."),
                Err(e) => return Err(e.into()),
            }
        }
        let kind = self
            .api
            .config_get(remote)
            .await
            .ok()
            .and_then(|c| c.get("type").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default();
        let base = scope::folder_name(&root).unwrap_or_else(|| service_name(&kind).to_string());
        Ok(FolderCheck {
            location: scope::location(remote, &root),
            suggested_name: self.unique_display_name(&base)?,
            root_path: root,
        })
    }

    /// Subfolders of `path` in `remote`, for the wizard's folder picker.
    /// This reads names only, before any drive exists for them.
    pub async fn list_folders(&self, remote: &str, path: &str) -> Result<Vec<String>> {
        let path = scope::normalize_root(path)?;
        let opts = synclone_rclone::ListOpts {
            dirs_only: true,
            no_mod_time: true,
            ..Default::default()
        };
        let entries = match self.api.list(&format!("{remote}:"), &path, &opts).await {
            Ok(e) => e,
            Err(e) if e.is_not_found() => bail!("There is no folder \u{201c}{path}\u{201d} in this cloud."),
            Err(e) => return Err(e.into()),
        };
        let mut names: Vec<String> = entries.into_iter().filter(|e| e.is_dir).map(|e| e.name).collect();
        names.sort_by_key(|n| n.to_lowercase());
        Ok(names)
    }

    /// Accounts already signed in for a service (rclone remotes of that
    /// type), so a second folder needs no new sign-in.
    pub async fn accounts(&self, kind: &str) -> Result<Vec<Account>> {
        let mut out = Vec::new();
        for r in self.api.list_remotes().await? {
            let cfg = self.api.config_get(&r).await.unwrap_or_default();
            if cfg.get("type").and_then(Value::as_str) != Some(kind) || is_test_alias(&cfg) {
                continue;
            }
            let drives = self
                .db
                .drives_on_remote(&r)?
                .into_iter()
                .map(|d| d.display_name)
                .collect();
            out.push(Account { remote: r, drives });
        }
        Ok(out)
    }

    /// Where a folder of a remote really is, looking through aliases and
    /// other wrappers. A wrapper that changes names (crypt) is taken to
    /// cover the whole folder it wraps, which can only make the overlap
    /// check stricter.
    pub async fn underlying(&self, remote: &str, root: &str) -> Underlying {
        let mut name = remote.to_string();
        let mut path = root.trim_matches('/').to_string();
        for _ in 0..8 {
            let Ok(cfg) = self.api.config_get(&name).await else {
                break;
            };
            let kind = cfg.get("type").and_then(Value::as_str).unwrap_or("");
            if !WRAPPERS.contains(&kind) {
                break;
            }
            let target = cfg.get("remote").and_then(Value::as_str).unwrap_or("");
            let (fs, tpath) = synclone_rclone::split_remote(target);
            if kind != "alias" {
                path.clear();
            }
            path = synclone_rclone::join_remote(&tpath, &path);
            if !fs.ends_with(':') {
                // A local folder (`C:\...`, `/...`). All local folders are one
                // storage, so that `C:\x` and `C:\x\y` are seen to overlap.
                let local = fs.replace('\\', "/").to_lowercase();
                return Underlying {
                    storage: "local:".into(),
                    path: synclone_rclone::join_remote(&local, &path.to_lowercase()),
                };
            }
            name = fs.trim_end_matches(':').to_string();
        }
        Underlying {
            storage: format!("{name}:"),
            path,
        }
    }

    /// A connected drive (other than `except`) that already syncs `root`
    /// of `remote`, part of it, or a folder around it.
    pub async fn overlapping_drive(&self, remote: &str, root: &str, except: Option<DriveId>) -> Result<Option<Drive>> {
        let mine = self.underlying(remote, root).await;
        for d in self.db.drives()? {
            if Some(d.id) == except || d.state != DriveState::Connected {
                continue;
            }
            let same_remote = d.remote_name == remote && scope::paths_overlap(&d.root_path, root);
            let theirs = self.underlying(&d.remote_name, &d.root_path).await;
            if same_remote || (theirs.storage == mine.storage && scope::paths_overlap(&theirs.path, &mine.path)) {
                return Ok(Some(d));
            }
        }
        Ok(None)
    }

    /// Whether a folder drive's folder is still in the cloud (always true
    /// for a whole-cloud drive). A listing error other than "not found"
    /// is passed on: an outage is not a deleted folder.
    pub async fn root_present(&self, d: &Drive) -> Result<bool> {
        if !d.is_folder_drive() {
            return Ok(true);
        }
        match self.cloud(d).stat(&RelPath::root(), &Default::default()).await {
            Ok(Some(e)) => Ok(e.is_dir),
            Ok(None) => Ok(false),
            Err(e) if e.is_not_found() => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Check a folder drive's folder and hold or release the drive: while
    /// the folder is gone, nothing on the drive syncs and nothing local is
    /// removed (D-034). Returns whether the folder is there.
    pub async fn check_root(&self, id: DriveId) -> Result<bool> {
        let d = self.drive(id)?;
        let present = self.root_present(&d).await?;
        if !present && d.attention.is_none() {
            let why = format!(
                "The folder \u{201c}{}\u{201d} can no longer be found in the cloud. It may have been renamed, moved or deleted there. \
                 Synclone has stopped syncing \u{201c}{}\u{201d} and has not changed or removed anything on this computer. \
                 If the folder comes back under the same name, syncing starts again by itself. \
                 If you renamed or moved it, disconnect \u{201c}{}\u{201d} and add the folder again; \
                 files you downloaded are kept in a Recovered folder when you disconnect.",
                d.root_path,
                d.display_name,
                d.display_name
            );
            self.db.set_attention(id, Some(&why))?;
            tracing::warn!("{}: {} is gone; holding the drive", d.display_name, d.location());
            self.db.log_activity(
                Some(id),
                None,
                "drive",
                &format!(
                    "{}: the folder \u{201c}{}\u{201d} is gone from the cloud; syncing stopped",
                    d.display_name, d.root_path
                ),
                true,
            );
        } else if present && d.attention.is_some() {
            self.db.set_attention(id, None)?;
            tracing::info!("{}: {} is back; syncing again", d.display_name, d.location());
            self.db.log_activity(
                Some(id),
                None,
                "drive",
                &format!("{}: the folder is back; syncing again", d.display_name),
                false,
            );
        }
        Ok(present)
    }

    /// Local work that would be lost by disconnecting now.
    pub fn pending_work(&self, id: DriveId) -> Result<PendingWork> {
        let mut unsynced: Vec<RelPath> = self.db.dirty_items(id)?.into_iter().map(|i| i.path).collect();
        for op in self.db.ops_for(id)? {
            if op.kind == "reconcile" || op.kind == "move" {
                if let Ok(LocalStatus::File(_)) = self.provider.local_status(&self.drive(id)?, &op.path) {
                    if !unsynced.contains(&op.path) && self.local_is_dirty(id, &op.path).unwrap_or(true) {
                        unsynced.push(op.path.clone());
                    }
                }
            }
        }
        unsynced.sort();
        Ok(PendingWork { unsynced })
    }

    fn local_is_dirty(&self, id: DriveId, path: &RelPath) -> Result<bool> {
        let d = self.drive(id)?;
        let st = self.provider.local_status(&d, path)?;
        let it = self.db.item(id, path)?;
        Ok(match (st, it) {
            (LocalStatus::File(fp), Some(it)) => it.local_base != Some(fp) || it.synced.is_none(),
            (LocalStatus::File(_), None) => true,
            _ => false,
        })
    }

    /// Disconnect (the owner's rule of 29 Nov, item 12; D-037). What is on
    /// this computer stays, in place: the drive's folder keeps its location
    /// and name, downloaded files and unsynced edits stay as ordinary,
    /// usable files, and cloud-only placeholders are removed. The sign-in
    /// and the drive's sync records stay (its folder limit, the last-synced
    /// state of every file, pending trash entries), so connecting it again
    /// resumes with the usual three-way rules. Issues zero remote calls
    /// (PLAN.md §9 rule 8). `_recover` is accepted for older callers; it is
    /// no longer needed, since nothing is removed.
    pub async fn disconnect(&self, id: DriveId, _recover: bool) -> Result<Option<PathBuf>> {
        let mut d = self.drive(id)?;
        // No new work starts on the drive; let what is running finish, so
        // nothing writes into the folder while it is released.
        d.state = DriveState::Disconnected;
        self.db.update_drive(&d)?;
        let t = std::time::Instant::now();
        while self.busy.lock().unwrap().iter().any(|(drive, _)| *drive == id)
            && t.elapsed() < std::time::Duration::from_secs(60)
        {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        self.provider.release_drive(&d)?;
        // The records now say what is on disk: anything gone from it was a
        // cloud-only placeholder, and comes back as one on reconnect.
        for mut it in self.db.subtree(id, &RelPath::root())? {
            if it.local_state == LocalState::Trashed {
                continue;
            }
            if self.provider.local_status(&d, &it.path)? == LocalStatus::Absent
                && it.local_state != LocalState::Placeholder
            {
                if it.remote.is_none() && it.synced.is_none() {
                    self.db.delete_item(id, &it.path)?;
                    continue;
                }
                it.local_state = LocalState::Placeholder;
                it.local_base = None;
                it.dirty = false;
                self.db.upsert_item(&it)?;
            }
        }
        // Queued work is re-derived on reconnect (a scan and a full poll).
        self.db.clear_ops(id)?;
        self.db.log_activity(
            Some(id),
            None,
            "drive",
            &format!(
                "Disconnected {}; the files on this computer stay in its folder",
                d.display_name
            ),
            false,
        );
        Ok(None)
    }

    /// The drive's folder looks gone. Check again in a moment, by the
    /// drive's name at that time, before treating it as a disconnect: a
    /// rename of the folder (in Explorer, or from the app, which updates
    /// the DB and the folder one after the other) looks the same for an
    /// instant (D-027).
    pub fn drive_folder_missing(&self, id: DriveId) -> Result<()> {
        // A check already waiting keeps its time. Queued again, it would
        // be put off by every step that finds the folder gone, and with a
        // few of those waiting out of step it never ran: the drive stayed
        // connected to a folder that no longer exists (the layer 3 test
        // that timed out in CI three times by 8 Dec and on #29; D-056).
        if self
            .db
            .ops_for(id)?
            .iter()
            .any(|o| o.kind == "rootcheck" && o.state == "pending")
        {
            return Ok(());
        }
        self.db.enqueue_op(
            "rootcheck",
            id,
            &RelPath::root(),
            &serde_json::json!({}),
            self.now() + ROOT_CHECK_DELAY_MS,
        )?;
        Ok(())
    }

    /// The drive's folder was deleted by the user: disconnect, no remote
    /// calls, nothing into the trash queue (PLAN.md §3.1).
    pub fn drive_root_removed(&self, id: DriveId) -> Result<()> {
        let mut d = self.drive(id)?;
        self.db.clear_drive_state(id)?;
        let _ = self.provider.unregister_drive(&d);
        d.state = DriveState::Disconnected;
        self.db.update_drive(&d)?;
        self.db.log_activity(
            Some(id),
            None,
            "drive",
            &format!("{} folder was removed; disconnected", d.display_name),
            false,
        );
        Ok(())
    }

    /// Rename a drive's folder (display name only).
    pub fn rename_drive(&self, id: DriveId, new_name: &str) -> Result<Drive> {
        let mut d = self.drive(id)?;
        let name = sanitize_folder_name(new_name);
        if self
            .db
            .drives()?
            .iter()
            .any(|o| o.id != id && o.display_name.eq_ignore_ascii_case(&name))
        {
            bail!("another cloud drive is already called \"{name}\"");
        }
        d.display_name = name;
        self.db.update_drive(&d)?;
        Ok(d)
    }

    /// Disconnect and forget a drive. With `sign_out` also delete its rclone
    /// remote (a config change only: nothing in the cloud is touched).
    pub async fn forget_drive(&self, id: DriveId, sign_out: bool) -> Result<()> {
        let d = self.drive(id)?;
        if sign_out {
            let others: Vec<String> = self
                .db
                .drives_on_remote(&d.remote_name)?
                .into_iter()
                .filter(|o| o.id != id)
                .map(|o| o.display_name)
                .collect();
            if !others.is_empty() {
                bail!(
                    "{} uses the same sign-in as {}; disconnect without signing out, or remove those first",
                    d.display_name,
                    others.join(", ")
                );
            }
        }
        if d.state == DriveState::Connected {
            self.disconnect(id, false).await?;
        }
        self.db.delete_drive(id)?;
        if sign_out {
            self.api.config_delete(&d.remote_name).await?;
        } else if d.imported {
            // Keep it from being imported again at the next start.
            let mut hidden: Vec<String> = self
                .db
                .setting("hidden_remotes")?
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default();
            hidden.push(d.remote_name.clone());
            self.db
                .set_setting("hidden_remotes", &serde_json::to_string(&hidden)?)?;
        }
        Ok(())
    }

    /// Pause or resume a drive. While paused nothing moves for it, either
    /// way (retest item 3): local changes are only recorded (as ops that
    /// wait). Resuming runs them at once, and a scan catches anything the
    /// OS did not report meanwhile; the usual three-way rules then apply,
    /// so a file changed on both sides gets a conflict copy.
    pub fn set_paused(&self, id: DriveId, paused: bool) -> Result<()> {
        self.db.set_paused(id, paused)?;
        if !paused {
            self.db.run_drive_ops_now(id)?;
            if self.drive(id)?.state == DriveState::Connected {
                self.scan_drive(id)?;
            }
        }
        Ok(())
    }

    pub fn arc(self: &Arc<Self>) -> Arc<Self> {
        self.clone()
    }
}

/// The text shown when a folder would be synced by two drives.
pub fn overlap_message(other: &Drive, root: &str) -> String {
    let root = root.trim_matches('/');
    let theirs = other.root_path.trim_matches('/');
    let n = &other.display_name;
    let what = if theirs.is_empty() {
        format!("\u{201c}{n}\u{201d} already syncs all of this cloud")
    } else if theirs.eq_ignore_ascii_case(root) {
        format!("\u{201c}{n}\u{201d} already syncs this folder")
    } else if root.is_empty() || scope::within_root(&root.to_lowercase(), &theirs.to_lowercase()) {
        format!("\u{201c}{n}\u{201d} already syncs the folder \u{201c}{theirs}\u{201d}, which is inside it")
    } else {
        format!(
            "\u{201c}{n}\u{201d} already syncs the folder \u{201c}{theirs}\u{201d}, and this folder is inside that one"
        )
    };
    format!(
        "{what}. Synclone never syncs the same files from two cloud drives. Pick a folder outside \u{201c}{n}\u{201d}, or disconnect \u{201c}{n}\u{201d} first."
    )
}

/// An alias into a `_synclone-test` folder: a live-test fixture (§7 layer 4).
fn is_test_alias(cfg: &Map<String, Value>) -> bool {
    cfg.get("type").and_then(Value::as_str) == Some("alias")
        && cfg
            .get("remote")
            .and_then(Value::as_str)
            .map(|t| t.split([':', '/', '\\']).any(|seg| seg == "_synclone-test"))
            .unwrap_or(false)
}

/// Make a string safe as a folder name on Windows and macOS.
pub fn sanitize_folder_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32 {
                '-'
            } else {
                c
            }
        })
        .collect();
    let t = cleaned.trim().trim_end_matches('.').trim().to_string();
    if t.is_empty() {
        "Cloud".into()
    } else {
        t
    }
}

/// Setting: drives an uninstall released while keeping Synclone's data
/// (finding 1 of the 4 Dec retest); the next start connects them again.
pub const RESUME_AFTER_UNINSTALL: &str = "resume_after_uninstall";

/// What an uninstall that keeps Synclone's data records (no engine, no
/// rclone: the service is stopped). Every connected drive becomes
/// disconnected, as Disconnect leaves it: queued work is dropped (it is
/// re-derived on reconnect) and the files the uninstall removed (cloud-only
/// placeholders, `removed`, inside the Synclone folder `root`) are recorded
/// as cloud-only. The drives are listed for [`Engine::resume_after_uninstall`].
pub fn mark_released_by_uninstall(
    db: &crate::db::Db,
    root: &std::path::Path,
    removed: &[PathBuf],
) -> Result<Vec<DriveId>> {
    let mut ids = Vec::new();
    for mut d in db.drives()? {
        if d.state != DriveState::Connected {
            continue;
        }
        let folder = root.join(&d.display_name);
        for p in removed {
            let Ok(rel) = p.strip_prefix(&folder) else { continue };
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            let Some(rel) = RelPath::new(&rel) else { continue };
            if let Some(mut it) = db.item(d.id, &rel)? {
                if it.local_state != LocalState::Placeholder && it.local_state != LocalState::Trashed {
                    it.local_state = LocalState::Placeholder;
                    it.local_base = None;
                    it.dirty = false;
                    db.upsert_item(&it)?;
                }
            }
        }
        d.state = DriveState::Disconnected;
        db.update_drive(&d)?;
        db.clear_ops(d.id)?;
        ids.push(d.id);
    }
    let mut all: Vec<DriveId> = db
        .setting(RESUME_AFTER_UNINSTALL)?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    all.extend(ids.iter().copied());
    all.sort();
    all.dedup();
    db.set_setting(RESUME_AFTER_UNINSTALL, &serde_json::to_string(&all)?)?;
    Ok(ids)
}

impl Engine {
    /// After an uninstall that kept Synclone's data, and a new install:
    /// connect the drives it released again, resuming each with the usual
    /// rules (placeholders come back; downloads still as recorded are in
    /// sync again). A drive that cannot be connected now stays
    /// disconnected, with a note in Recent activity.
    pub async fn resume_after_uninstall(&self) -> Result<Vec<Drive>> {
        let ids: Vec<DriveId> = self
            .db
            .setting(RESUME_AFTER_UNINSTALL)?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        tracing::info!("connecting {} drive(s) released by an uninstall again", ids.len());
        let mut done = Vec::new();
        for id in ids {
            match self.reconnect(id).await {
                Ok(d) => done.push(d),
                Err(e) => {
                    tracing::warn!("connecting drive {id} again after an uninstall: {e:#}");
                    self.db.log_activity(
                        Some(id),
                        None,
                        "drive",
                        &format!("Could not connect this drive again after reinstalling: {e}"),
                        true,
                    );
                }
            }
        }
        self.db.set_setting(RESUME_AFTER_UNINSTALL, "[]")?;
        Ok(done)
    }
}
