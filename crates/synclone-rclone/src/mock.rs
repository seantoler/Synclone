//! In-memory `RcloneApi` for tests.
//!
//! Remotes live in memory; an absolute path as `fs` is the real local file
//! system (so uploads and downloads move real bytes). Every call is logged,
//! faults can be injected per call, and OAuth sign-in is simulated so the
//! drive wizard's state machine can be tested without a browser.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use md5::{Digest, Md5};
use serde_json::{json, Map, Value};

use crate::api::{join_remote, RcloneApi, REMOTE_WRITE_CALLS};
use crate::error::{ErrorKind, RcloneError, Result};
use crate::types::*;

#[derive(Debug, Clone)]
pub struct MockObject {
    pub data: Arc<Vec<u8>>,
    pub mod_time: DateTime<Utc>,
    pub id: String,
}

/// One entry of OneDrive's list of drives, for the sign-in questions.
#[derive(Debug, Clone)]
pub struct MockOneDrive {
    pub id: String,
    pub name: String,
    pub drive_type: String,
    /// Whether asking for the drive's root works.
    pub root_readable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MockStore {
    /// Files by path.
    pub files: BTreeMap<String, MockObject>,
    /// Explicit directories by path (parents of files exist implicitly).
    pub dirs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthOutcome {
    Pending,
    Approved,
    Denied,
}

#[derive(Default)]
struct Inner {
    stores: HashMap<String, MockStore>,
    config: BTreeMap<String, Map<String, Value>>,
    calls: Vec<String>,
    addressed: Vec<Addressed>,
    faults: HashMap<String, VecDeque<RcloneError>>,
    next_id: u64,
    oauth: Option<(String, OAuthOutcome)>,
    bwlimit: String,
    clock_offset_secs: i64,
    latency_ms: u64,
    /// Calls that do their work and then report an error anyway (a
    /// connection lost after the server finished).
    fail_after: HashMap<String, VecDeque<RcloneError>>,
    /// Extra latency for listings of one remote (`fs` → ms).
    list_latency: HashMap<String, u64>,
    /// Folders (`fs`, path) whose listing always fails, like OneDrive's
    /// locked Personal Vault.
    unlistable: HashSet<(String, String)>,
    /// Folders whose size the cloud reports, by path (OneDrive reports the
    /// total size of a folder's content; others report none, -1).
    folder_sizes: HashMap<String, i64>,
    /// Every cloud call fails as a network error (no network).
    offline: bool,
    /// What every call about files is answered with while the service
    /// refuses the account; see [`MockRclone::set_refusing`].
    refusing: Option<String>,
    /// Whether the service answers [`RcloneApi::content_tag`].
    content_tags: bool,
    /// What `account` answers per sign-in name.
    accounts: std::collections::HashMap<String, crate::account::AccountName>,
    /// Content tags handed out, by ID: the tag and the digest of the
    /// content it names.
    tags: HashMap<String, (String, String)>,
    tag_seq: u64,
    /// IDs whose content was saved in place at some point.
    edited: HashSet<String>,
    /// A new file shows in the cloud, empty, from the moment its upload
    /// starts ([`MockRclone::show_uploads_early`]).
    /// OneDrive's list of drives for the sign-in questions, in Microsoft's
    /// order; see [`MockRclone::set_onedrive_drives`].
    onedrive_drives: Vec<MockOneDrive>,
    uploads_show_early: bool,
    /// Extra time every upload to a cloud takes, in ms.
    upload_latency_ms: u64,
    /// Time between a rename being done in the cloud and its answer.
    rename_answer_latency_ms: u64,
    /// The account the next new sign-in reaches (`fs` of a remote).
    next_sign_in_account: Option<String>,
    /// Asking about a path whose folder is gone fails as OneDrive does
    /// ([`MockRclone::fail_under_missing_folders`]).
    missing_folders_fail: bool,
}

/// One location a call named: which call, which fs, which path in it.
/// Tests use these to prove a drive never addressed anything outside its
/// folder (D-034).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addressed {
    pub method: String,
    pub fs: String,
    pub path: String,
}

/// See the module docs.
#[derive(Clone)]
pub struct MockRclone {
    inner: Arc<Mutex<Inner>>,
    /// Whether listings report provider IDs (like Drive / OneDrive).
    pub with_ids: bool,
    pub version: String,
    /// Behave like Drime as measured on 2026-11-29 (D-037): no hashes, no
    /// kept modification times (each upload is stamped with the server's
    /// time, to the second). And as seen in the 6 Dec retest's database
    /// (D-046): a file whose content is replaced gets a new ID, a rename
    /// keeps the ID and stamps the rename's time, and the remote's type
    /// is `drime`. And as seen in the 7 Dec retest: the website's own
    /// editor saves in place, keeping the ID ([`MockRclone::edit_in_place`]).
    pub like_drime: bool,
    /// The service reports no content hash (FTP, SMB, Mega and others;
    /// D-050). Drime mode implies it.
    pub no_hashes: bool,
    /// The service does not keep the time a file is given: an upload is
    /// stamped with the server's own time, to the second, and rclone
    /// reports that times are not supported (Mega, Seafile, Zoho and
    /// others; D-050). Drime mode implies it. Unlike Drime, nothing else
    /// moves a file's time and writing over a file keeps its ID.
    pub own_times: bool,
}

impl Default for MockRclone {
    fn default() -> Self {
        Self::new()
    }
}

fn md5_hex(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn not_found(path: &str, what: &str) -> RcloneError {
    RcloneError {
        kind: ErrorKind::NotFound,
        path: path.into(),
        status: Some(404),
        message: what.into(),
    }
}

fn is_local(fs: &str) -> bool {
    let b = fs.as_bytes();
    fs.starts_with('/')
        || fs.starts_with("\\\\")
        // "C:\\..." or "C:/..." is a local Windows path; "r:" is a remote.
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
}

fn parent_of(p: &str) -> &str {
    p.rfind('/').map(|i| &p[..i]).unwrap_or("")
}

impl MockRclone {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                bwlimit: "off".into(),
                ..Default::default()
            })),
            with_ids: true,
            version: "v1.76.0".into(),
            like_drime: false,
            no_hashes: false,
            own_times: false,
        }
    }

    /// See [`MockRclone::no_hashes`].
    pub fn without_hashes(mut self) -> Self {
        self.no_hashes = true;
        self
    }

    /// See [`MockRclone::own_times`].
    pub fn with_own_times(mut self) -> Self {
        self.own_times = true;
        self
    }

    fn hashless(&self) -> bool {
        self.like_drime || self.no_hashes
    }

    fn stamps_uploads(&self) -> bool {
        self.like_drime || self.own_times
    }

    /// Stamp a cloud file with another time, as a service that sets file
    /// times itself may do at any moment (its own processing, a restore).
    /// The content and the ID stay.
    pub fn restamp(&self, fs: &str, path: &str, secs_later: i64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(o) = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.get_mut(path.trim_matches('/')))
        {
            o.mod_time += chrono::Duration::seconds(secs_later);
        }
    }

    /// Write other content over a cloud file as another device would,
    /// keeping its ID; the time moves by `secs_later` (0: within the same
    /// second as the version before).
    pub fn overwrite(&self, fs: &str, path: &str, data: &[u8], secs_later: i64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(o) = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.get_mut(path.trim_matches('/')))
        {
            o.data = Arc::new(data.to_vec());
            o.mod_time += chrono::Duration::seconds(secs_later);
        }
    }

    /// See [`MockRclone::like_drime`].
    pub fn like_drime(mut self) -> Self {
        self.like_drime = true;
        self
    }

    /// Make the next call to `method` do its work, then fail with `kind`.
    pub fn fail_after_next(&self, method: &str, kind: ErrorKind) {
        let mut g = self.inner.lock().unwrap();
        g.faults_after_push(method, kind);
    }

    fn take_fail_after(&self, method: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        if let Some(e) = g.fail_after.get_mut(method).and_then(|q| q.pop_front()) {
            return Err(e);
        }
        Ok(())
    }

    pub fn without_ids(mut self) -> Self {
        self.with_ids = false;
        self
    }

    /// Add a remote of type `memory` (`drime` in Drime mode) to the mock
    /// config.
    pub fn add_remote(&self, name: &str) {
        let mut g = self.inner.lock().unwrap();
        let mut m = Map::new();
        let kind = if self.like_drime { "drime" } else { "memory" };
        m.insert("type".into(), Value::String(kind.into()));
        g.config.insert(name.to_string(), m);
        g.stores.entry(format!("{name}:")).or_default();
    }

    /// Add a remote with these settings (e.g. an alias:
    /// `{"type": "alias", "remote": "r:Work"}`). It stores nothing itself.
    pub fn add_remote_with(&self, name: &str, settings: Map<String, Value>) {
        self.inner.lock().unwrap().config.insert(name.to_string(), settings);
    }

    // ---- direct access to remote contents (the "other device") ----

    fn new_id(g: &mut Inner) -> String {
        g.next_id += 1;
        format!("id{}", g.next_id)
    }

    fn now(g: &Inner) -> DateTime<Utc> {
        Utc::now() + chrono::Duration::seconds(g.clock_offset_secs)
    }

    /// Write a file directly on the remote, as another device would.
    pub fn put(&self, fs: &str, path: &str, data: &[u8]) {
        let mut g = self.inner.lock().unwrap();
        let now = Self::now(&g);
        Self::put_locked(&mut g, fs, path, data, now, self.like_drime);
    }

    pub fn put_with_time(&self, fs: &str, path: &str, data: &[u8], t: DateTime<Utc>) {
        let mut g = self.inner.lock().unwrap();
        Self::put_locked(&mut g, fs, path, data, t, self.like_drime);
    }

    /// `new_id_on_replace`: writing over a file makes a new object (Drime).
    fn put_locked(g: &mut Inner, fs: &str, path: &str, data: &[u8], t: DateTime<Utc>, new_id_on_replace: bool) {
        let path = path.trim_matches('/').to_string();
        let existing_id = g
            .stores
            .get(fs)
            .and_then(|s| s.files.get(&path))
            .map(|o| o.id.clone())
            .filter(|_| !new_id_on_replace);
        let id = existing_id.unwrap_or_else(|| Self::new_id(g));
        // Make parent directories explicit, with IDs.
        let mut dir = parent_of(&path).to_string();
        let mut missing = Vec::new();
        while !dir.is_empty() {
            if !g.stores.get(fs).map(|s| s.dirs.contains_key(&dir)).unwrap_or(false) {
                missing.push(dir.clone());
            }
            dir = parent_of(&dir).to_string();
        }
        for d in missing {
            let did = Self::new_id(g);
            g.stores.entry(fs.into()).or_default().dirs.insert(d, did);
        }
        g.stores.entry(fs.into()).or_default().files.insert(
            path,
            MockObject {
                data: Arc::new(data.to_vec()),
                mod_time: t,
                id,
            },
        );
    }

    /// Answer [`RcloneApi::content_tag`] as Drime's own API does (measured
    /// 2026-12-08, D-048): each file has a name for its stored content
    /// that is new after every content change, a save in place included,
    /// and the same through renames, moves and new times. Off by default:
    /// a drive without it (the request fails, the remote is a wrapper) is
    /// the case the content comparison of D-047 stays for.
    pub fn with_content_tags(self) -> Self {
        self.inner.lock().unwrap().content_tags = true;
        self
    }

    /// Turn the answers of [`RcloneApi::content_tag`] on or off.
    /// The account the sign-in `remote` is for, as the service would name it.
    pub fn set_account(&self, remote: &str, email: &str) {
        self.inner.lock().unwrap().accounts.insert(
            remote.to_string(),
            crate::account::AccountName {
                name: email.to_string(),
                kind: if email.contains('@') { "email" } else { "name" },
            },
        );
    }

    pub fn set_content_tags(&self, on: bool) {
        self.inner.lock().unwrap().content_tags = on;
    }

    /// The provider ID of the file at `path`.
    pub fn id_of(&self, fs: &str, path: &str) -> Option<String> {
        self.store(fs).files.get(path.trim_matches('/')).map(|o| o.id.clone())
    }

    /// Put a file back under its old ID, as a service's own "restore from
    /// the recycle bin" does (OneDrive, Google Drive).
    pub fn restore_with_id(&self, fs: &str, path: &str, data: &[u8], id: &str) {
        let mut g = self.inner.lock().unwrap();
        let t = Utc::now();
        Self::put_locked(&mut g, fs, path, data, t, false);
        if let Some(o) = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.get_mut(path.trim_matches('/')))
        {
            o.id = id.to_string();
        }
    }

    /// Change a file's content where it is, as the editor built into
    /// Drime's website does (T1 of the 7 Dec retest): the file keeps its
    /// ID, and its time becomes the time of the save, to the second,
    /// `secs_later` after the time it had.
    pub fn edit_in_place(&self, fs: &str, path: &str, data: &[u8], secs_later: i64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(o) = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.get_mut(path.trim_matches('/')))
        {
            o.data = Arc::new(data.to_vec());
            let t = o.mod_time.timestamp() + secs_later.max(1);
            o.mod_time = DateTime::from_timestamp(t, 0).unwrap_or(o.mod_time);
            // Every save stores the content anew, the same bytes too.
            let id = o.id.clone();
            g.tags.remove(&id);
            g.edited.insert(id);
        }
    }

    /// Set a file's modification time (nanoseconds since the epoch).
    pub fn set_mtime(&self, fs: &str, path: &str, mtime_ns: i64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(o) = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.get_mut(path.trim_matches('/')))
        {
            o.mod_time = DateTime::from_timestamp_nanos(mtime_ns);
        }
    }

    pub fn get(&self, fs: &str, path: &str) -> Option<Vec<u8>> {
        let g = self.inner.lock().unwrap();
        g.stores
            .get(fs)?
            .files
            .get(path.trim_matches('/'))
            .map(|o| (*o.data).clone())
    }

    pub fn exists(&self, fs: &str, path: &str) -> bool {
        let g = self.inner.lock().unwrap();
        let p = path.trim_matches('/');
        g.stores
            .get(fs)
            .map(|s| s.files.contains_key(p) || s.dirs.contains_key(p))
            .unwrap_or(false)
    }

    /// Delete directly on the remote (file or directory tree).
    pub fn remove(&self, fs: &str, path: &str) {
        let mut g = self.inner.lock().unwrap();
        let p = path.trim_matches('/').to_string();
        if let Some(s) = g.stores.get_mut(fs) {
            s.files.remove(&p);
            let prefix = format!("{p}/");
            s.files.retain(|k, _| !k.starts_with(&prefix));
            s.dirs.remove(&p);
            s.dirs.retain(|k, _| !k.starts_with(&prefix));
        }
    }

    /// Rename directly on the remote, keeping IDs (a server-side move).
    pub fn rename(&self, fs: &str, from: &str, to: &str) {
        let mut g = self.inner.lock().unwrap();
        Self::rename_locked(&mut g, fs, from, to);
    }

    fn rename_locked(g: &mut Inner, fs: &str, from: &str, to: &str) {
        let from = from.trim_matches('/').to_string();
        let to = to.trim_matches('/').to_string();
        let Some(s) = g.stores.get_mut(fs) else { return };
        if let Some(o) = s.files.remove(&from) {
            s.files.insert(to.clone(), o);
        } else {
            let prefix = format!("{from}/");
            let moved: Vec<_> = s.files.keys().filter(|k| k.starts_with(&prefix)).cloned().collect();
            for k in moved {
                let o = s.files.remove(&k).unwrap();
                s.files.insert(format!("{to}/{}", &k[prefix.len()..]), o);
            }
            let moved: Vec<_> = s
                .dirs
                .keys()
                .filter(|k| k.starts_with(&prefix) || **k == from)
                .cloned()
                .collect();
            for k in moved {
                let id = s.dirs.remove(&k).unwrap();
                let nk = if k == from {
                    to.clone()
                } else {
                    format!("{to}/{}", &k[prefix.len()..])
                };
                s.dirs.insert(nk, id);
            }
        }
        // Make sure the new parents exist.
        let mut dir = parent_of(&to).to_string();
        while !dir.is_empty() {
            if !g.stores.get(fs).unwrap().dirs.contains_key(&dir) {
                let id = Self::new_id(g);
                g.stores.get_mut(fs).unwrap().dirs.insert(dir.clone(), id);
            }
            dir = parent_of(&dir).to_string();
        }
    }

    pub fn list_remotes_sync(&self) -> Vec<String> {
        self.inner.lock().unwrap().config.keys().cloned().collect()
    }

    pub fn store(&self, fs: &str) -> MockStore {
        self.inner.lock().unwrap().stores.get(fs).cloned().unwrap_or_default()
    }

    /// Make the remote's clock run `secs` ahead (clock-skew tests).
    pub fn set_clock_offset(&self, secs: i64) {
        self.inner.lock().unwrap().clock_offset_secs = secs;
    }

    // ---- call log and faults ----

    pub fn calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.clone()
    }

    /// Every location named by a call that takes one (see [`Addressed`]).
    pub fn addressed(&self) -> Vec<Addressed> {
        self.inner.lock().unwrap().addressed.clone()
    }

    fn note(&self, method: &str, fs: &str, path: &str) {
        self.inner.lock().unwrap().addressed.push(Addressed {
            method: method.to_string(),
            fs: fs.to_string(),
            path: path.trim_matches('/').to_string(),
        });
    }

    pub fn clear_calls(&self) {
        self.inner.lock().unwrap().addressed.clear();
        self.inner.lock().unwrap().calls.clear();
    }

    pub fn count(&self, method: &str) -> usize {
        self.inner
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| c.as_str() == method)
            .count()
    }

    /// Number of calls that change remote data.
    pub fn remote_write_calls(&self) -> usize {
        self.inner
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| REMOTE_WRITE_CALLS.contains(&c.as_str()))
            .count()
    }

    /// Make the next call to `method` fail with `kind`.
    pub fn fail_next(&self, method: &str, kind: ErrorKind, times: usize) {
        let mut g = self.inner.lock().unwrap();
        let q = g.faults.entry(method.to_string()).or_default();
        for _ in 0..times {
            let status = match kind {
                ErrorKind::RateLimited => 429,
                ErrorKind::NotFound => 404,
                ErrorKind::BadRequest => 400,
                _ => 500,
            };
            q.push_back(RcloneError {
                kind,
                path: method.into(),
                status: Some(status),
                message: format!("injected {kind:?}"),
            });
        }
    }

    /// Make the next call to `method` fail with this message (as when
    /// rclone echoes parameters back in an error).
    pub fn fail_next_with(&self, method: &str, kind: ErrorKind, message: &str) {
        let mut g = self.inner.lock().unwrap();
        g.faults.entry(method.to_string()).or_default().push_back(RcloneError {
            kind,
            path: method.into(),
            status: Some(400),
            message: message.into(),
        });
    }

    /// Make the next `times` calls to `method` fail with what rclone
    /// passed on from a service, word for word: HTTP `status` from rc and
    /// `message`, sorted into a kind the way a real answer is
    /// ([`RcloneError::from_response`]).
    pub fn answer_next(&self, method: &str, status: u16, message: &str, times: usize) {
        let mut g = self.inner.lock().unwrap();
        let q = g.faults.entry(method.to_string()).or_default();
        for _ in 0..times {
            q.push_back(RcloneError::from_response(method, status, message));
        }
    }

    /// Make every stat and transfer take `ms`, so concurrent operations
    /// really interleave (as they do against a real cloud).
    pub fn set_latency(&self, ms: u64) {
        self.inner.lock().unwrap().latency_ms = ms;
    }

    /// No network: every cloud call fails until this is set back.
    pub fn set_offline(&self, on: bool) {
        self.inner.lock().unwrap().offline = on;
    }

    /// The service refuses the account: until `None` is set, every call
    /// about files is answered with `message` (rc's status 500), as
    /// Microsoft did for some hours on 10 Dec with
    /// "failed to get root: accessDenied: Access denied".
    pub fn set_refusing(&self, message: Option<&str>) {
        self.inner.lock().unwrap().refusing = message.map(str::to_string);
    }

    /// Listing folder `path` of `fs` always fails, as OneDrive's locked
    /// Personal Vault does ("ObjectHandle is Invalid").
    /// The size the cloud reports for the folder at `path`, as OneDrive
    /// does (the total of its content); unset: -1, as most clouds.
    pub fn set_folder_size(&self, path: &str, size: i64) {
        self.inner
            .lock()
            .unwrap()
            .folder_sizes
            .insert(path.trim_matches('/').to_string(), size);
    }

    /// The folder at `path` can be listed again (the vault was unlocked).
    pub fn set_listable(&self, fs: &str, path: &str) {
        self.inner
            .lock()
            .unwrap()
            .unlistable
            .remove(&(fs.to_string(), path.trim_matches('/').to_string()));
    }

    /// How many times the folder at `path` was asked to be listed.
    pub fn listings_of(&self, path: &str) -> usize {
        let p = path.trim_matches('/');
        self.inner
            .lock()
            .unwrap()
            .addressed
            .iter()
            .filter(|a| a.method == "operations/list" && a.path == p)
            .count()
    }

    pub fn set_unlistable(&self, fs: &str, path: &str) {
        self.inner
            .lock()
            .unwrap()
            .unlistable
            .insert((fs.to_string(), path.trim_matches('/').to_string()));
    }

    /// A file being uploaded is in the cloud's listings from the moment
    /// the upload starts, empty, and gets its content when the upload
    /// ends: what a look at the cloud can meet while an upload is still
    /// running (the 8 Dec retest, D-051). Use with [`Self::set_latency`].
    pub fn show_uploads_early(&self, on: bool) {
        self.inner.lock().unwrap().uploads_show_early = on;
    }

    /// Make every upload take `ms` longer than other calls: time in which
    /// other steps can look at the file being uploaded.
    pub fn set_upload_latency(&self, ms: u64) {
        self.inner.lock().unwrap().upload_latency_ms = ms;
    }

    /// The next sign-in that is made reaches the account `fs` is signed
    /// in to: the new remote shows that account's files, IDs included
    /// (signing in again to the same account, D-056). Without this a new
    /// sign-in reaches an empty account.
    pub fn next_sign_in_reaches_account_of(&self, fs: &str) {
        self.inner.lock().unwrap().next_sign_in_account = Some(fs.to_string());
    }

    /// A rename within one cloud is done at once and answered `ms` later:
    /// time in which a look at the cloud finds the file under its new
    /// name while the step that renamed it still waits for its answer
    /// (2d on OneDrive in the round of 10 Dec, D-056).
    pub fn set_rename_answer_latency(&self, ms: u64) {
        self.inner.lock().unwrap().rename_answer_latency_ms = ms;
    }

    /// Asking about a path whose folder no longer exists fails the way
    /// OneDrive did in the 8 Dec retest, for `operations/stat` and
    /// `operations/list` alike: HTTP 500, "couldn't list files:
    /// itemNotFound: The resource could not be found." (rclone asks by the
    /// folder's ID, which it remembers, and the service no longer knows
    /// it). The folder itself, asked about by name in a folder that still
    /// exists, is simply not there.
    pub fn fail_under_missing_folders(&self, on: bool) {
        self.inner.lock().unwrap().missing_folders_fail = on;
    }

    /// The error of [`Self::fail_under_missing_folders`] for `remote`, if
    /// its parent folder (for a listing: the folder itself) is gone.
    fn missing_folder_error(&self, method: &str, fs: &str, folder: &str) -> Option<RcloneError> {
        let g = self.inner.lock().unwrap();
        if !g.missing_folders_fail || folder.is_empty() {
            return None;
        }
        let s = g.stores.get(fs)?;
        let pre = format!("{folder}/");
        let there = s.dirs.contains_key(folder)
            || s.files
                .range(pre.clone()..)
                .next()
                .map(|(k, _)| k.starts_with(&pre))
                .unwrap_or(false);
        (!there).then(|| {
            RcloneError::from_response(
                method,
                500,
                if method == "operations/list" {
                    "error in ListJSON: couldn't list files: itemNotFound: The resource could not be found."
                } else {
                    "couldn't list files: itemNotFound: The resource could not be found."
                },
            )
        })
    }

    /// Make every listing of `fs` take `ms` (a slow or very large cloud).
    pub fn set_list_latency(&self, fs: &str, ms: u64) {
        self.inner.lock().unwrap().list_latency.insert(fs.to_string(), ms);
    }

    async fn pause(&self) {
        let ms = self.inner.lock().unwrap().latency_ms;
        if ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
    }

    fn enter(&self, method: &str) -> Result<()> {
        let mut g = self.inner.lock().unwrap();
        g.calls.push(method.to_string());
        if g.offline && !method.starts_with("config/") && method != "core/version" {
            return Err(RcloneError {
                kind: ErrorKind::Network,
                path: method.into(),
                status: None,
                message: "dial tcp: lookup api: no such host (offline)".into(),
            });
        }
        if let Some(message) = &g.refusing {
            if method.starts_with("operations/") && method != "operations/fsinfo" || method == "sync/move" {
                return Err(RcloneError::from_response(method, 500, message));
            }
        }
        if let Some(q) = g.faults.get_mut(method) {
            if let Some(e) = q.pop_front() {
                return Err(e);
            }
        }
        Ok(())
    }

    // ---- simulated OAuth ----

    /// The pending browser sign-in, if one is waiting.
    /// After a OneDrive sign-in, ask what rclone 1.76 asks: the type of
    /// connection, then which of these drives, then "Drive OK?". Choosing
    /// a drive whose root cannot be read gives rclone's error and goes
    /// back to the type of connection, as rclone does.
    pub fn set_onedrive_drives(&self, drives: Vec<MockOneDrive>) {
        self.inner.lock().unwrap().onedrive_drives = drives;
    }

    fn onedrive_step(&self, name: &str, state: &str, result: &str) -> Option<ConfigStep> {
        let mut g = self.inner.lock().unwrap();
        let drives = g.onedrive_drives.clone();
        if drives.is_empty() || g.config.get(name).and_then(|m| m.get("type")) != Some(&json!("onedrive")) {
            return None;
        }
        let example = |value: &str, help: &str| crate::types::ConfigExample {
            value: value.into(),
            help: help.into(),
        };
        Some(match state {
            "choose_type" => ConfigStep {
                state: "choose_type_done".into(),
                option: Some(ConfigQuestion {
                    name: "config_type".into(),
                    help: "Type of connection".into(),
                    default: json!("onedrive"),
                    examples: Some(vec![
                        example("onedrive", "OneDrive Personal or Business"),
                        example("sharepoint", "Root Sharepoint site"),
                        example("driveid", "Type in driveID (advanced)"),
                    ]),
                    exclusive: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            "choose_type_done" if result == "onedrive" => ConfigStep {
                state: "driveid_final".into(),
                option: Some(ConfigQuestion {
                    name: "config_driveid".into(),
                    help: "Select drive you want to use".into(),
                    default: json!(drives[0].id),
                    examples: Some(
                        drives
                            .iter()
                            .map(|d| example(&d.id, &format!("{} ({})", d.name, d.drive_type)))
                            .collect(),
                    ),
                    required: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            "driveid_final" => match drives.iter().find(|d| d.id == result) {
                Some(d) if d.root_readable => {
                    let m = g.config.get_mut(name).unwrap();
                    m.insert("drive_id".into(), json!(d.id));
                    m.insert("drive_type".into(), json!(d.drive_type));
                    ConfigStep {
                        state: "driveid_final_end".into(),
                        option: Some(ConfigQuestion {
                            name: "config_drive_ok".into(),
                            help: format!("Drive OK?\n\nFound drive \"root\" of type \"{}\"", d.drive_type),
                            default: Value::Bool(true),
                            kind: "bool".into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                }
                _ => ConfigStep {
                    state: "choose_type".into(),
                    error: format!(
                        "Failed to query root for drive \"{result}\": HTTP error 400 (400 Bad Request) returned body: \
                         \"{{\\\"error\\\":{{\\\"code\\\":\\\"invalidRequest\\\",\\\"message\\\":\\\"ObjectHandle is Invalid\\\"}}}}\""
                    ),
                    ..Default::default()
                },
            },
            "driveid_final_end" if result == "true" => ConfigStep::default(),
            _ => return None,
        })
    }

    pub fn oauth_pending(&self) -> Option<String> {
        let g = self.inner.lock().unwrap();
        g.oauth
            .as_ref()
            .filter(|(_, o)| *o == OAuthOutcome::Pending)
            .map(|(u, _)| u.clone())
    }

    /// Finish the pending browser sign-in as the user would.
    pub fn complete_oauth(&self, approve: bool) {
        let mut g = self.inner.lock().unwrap();
        if let Some((_, o)) = g.oauth.as_mut() {
            *o = if approve {
                OAuthOutcome::Approved
            } else {
                OAuthOutcome::Denied
            };
        }
    }

    pub fn bwlimit_value(&self) -> String {
        self.inner.lock().unwrap().bwlimit.clone()
    }

    fn store_for(&self, fs: &str) -> Result<()> {
        let g = self.inner.lock().unwrap();
        let name = fs.trim_end_matches(':');
        if g.stores.contains_key(fs) || g.config.contains_key(name) {
            Ok(())
        } else {
            Err(RcloneError {
                kind: ErrorKind::BadRequest,
                path: String::new(),
                status: Some(400),
                message: format!("didn't find section in config file (\"{name}\")"),
            })
        }
    }

    fn entry_for(&self, path: &str, obj: Option<&MockObject>, dir_id: Option<&str>, opts: &ListOpts) -> RemoteEntry {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        match obj {
            Some(o) => RemoteEntry {
                path: path.to_string(),
                name,
                size: o.data.len() as i64,
                mod_time: if opts.no_mod_time { None } else { Some(o.mod_time) },
                is_dir: false,
                id: self.with_ids.then(|| o.id.clone()),
                hashes: (!self.hashless() && opts.hash_types.iter().any(|h| h == "md5")).then(|| {
                    let mut m = BTreeMap::new();
                    m.insert("md5".to_string(), md5_hex(&o.data));
                    m
                }),
                mime_type: None,
            },
            None => RemoteEntry {
                path: path.to_string(),
                name,
                size: self
                    .inner
                    .lock()
                    .unwrap()
                    .folder_sizes
                    .get(path.trim_matches('/'))
                    .copied()
                    .unwrap_or(-1),
                mod_time: None,
                is_dir: true,
                id: if self.with_ids {
                    dir_id.map(str::to_string)
                } else {
                    None
                },
                hashes: None,
                mime_type: None,
            },
        }
    }

    fn read_any(&self, fs: &str, remote: &str, method: &str) -> Result<(Vec<u8>, DateTime<Utc>)> {
        if is_local(fs) {
            let p = Path::new(fs).join(remote);
            let before = std::fs::metadata(&p).map_err(|_| not_found(method, "object not found"))?;
            let data = std::fs::read(&p).map_err(|e| RcloneError::new(ErrorKind::Other, method, e.to_string()))?;
            let after = std::fs::metadata(&p).map_err(|_| not_found(method, "object not found"))?;
            if before.len() != after.len()
                || before.modified().ok() != after.modified().ok()
                || data.len() as u64 != after.len()
            {
                return Err(RcloneError::new(
                    ErrorKind::SourceChanged,
                    method,
                    "can't copy - source file is being updated",
                ));
            }
            let t: DateTime<Utc> = after
                .modified()
                .map(DateTime::<Utc>::from)
                .unwrap_or_else(|_| Utc::now());
            Ok((data, t))
        } else {
            self.store_for(fs)?;
            let g = self.inner.lock().unwrap();
            let o = g
                .stores
                .get(fs)
                .and_then(|s| s.files.get(remote.trim_matches('/')))
                .ok_or_else(|| not_found(method, "object not found"))?;
            Ok(((*o.data).clone(), o.mod_time))
        }
    }

    fn write_any(&self, fs: &str, remote: &str, data: &[u8], t: DateTime<Utc>, method: &str) -> Result<()> {
        if is_local(fs) {
            let p: PathBuf = Path::new(fs).join(remote);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| RcloneError::new(ErrorKind::Other, method, e.to_string()))?;
            }
            // Write to a temp name and rename, as rclone does (--inplace off).
            let tmp = p.with_extension("partial-mock");
            std::fs::write(&tmp, data).map_err(|e| RcloneError::new(ErrorKind::Other, method, e.to_string()))?;
            std::fs::rename(&tmp, &p).map_err(|e| RcloneError::new(ErrorKind::Other, method, e.to_string()))?;
            Ok(())
        } else {
            self.store_for(fs)?;
            let mut g = self.inner.lock().unwrap();
            Self::put_locked(&mut g, fs, remote, data, t, self.like_drime);
            Ok(())
        }
    }
}

impl Inner {
    fn faults_after_push(&mut self, method: &str, kind: ErrorKind) {
        self.fail_after
            .entry(method.to_string())
            .or_default()
            .push_back(RcloneError {
                kind,
                path: method.into(),
                status: None,
                message: format!("injected failure after {method} finished"),
            });
    }
}

#[async_trait]
impl RcloneApi for MockRclone {
    async fn version(&self) -> Result<VersionInfo> {
        self.enter("core/version")?;
        let (a, b, c) = parse_version(&self.version).unwrap_or((0, 0, 0));
        Ok(VersionInfo {
            version: self.version.clone(),
            decomposed: vec![a, b, c],
            os: "mock".into(),
            arch: "mock".into(),
            go_version: String::new(),
        })
    }

    async fn bwlimit(&self, rate: &str) -> Result<()> {
        self.enter("core/bwlimit")?;
        self.inner.lock().unwrap().bwlimit = rate.to_string();
        Ok(())
    }

    async fn stats(&self, _group: Option<&str>) -> Result<Stats> {
        self.enter("core/stats")?;
        Ok(Stats::default())
    }

    async fn list_remotes(&self) -> Result<Vec<String>> {
        self.enter("config/listremotes")?;
        Ok(self.inner.lock().unwrap().config.keys().cloned().collect())
    }

    async fn config_get(&self, name: &str) -> Result<Map<String, Value>> {
        self.enter("config/get")?;
        Ok(self.inner.lock().unwrap().config.get(name).cloned().unwrap_or_default())
    }

    async fn config_create(
        &self,
        name: &str,
        kind: &str,
        parameters: Map<String, Value>,
        opts: &ConfigOpts,
    ) -> Result<ConfigStep> {
        self.enter("config/create")?;
        {
            let mut g = self.inner.lock().unwrap();
            // Like rclone: `config_` settings steer the flow and are never stored.
            let mut m: Map<String, Value> = parameters
                .iter()
                .filter(|(k, _)| !k.starts_with("config_"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            m.insert("type".into(), Value::String(kind.into()));
            g.config.insert(name.to_string(), m);
            match g.next_sign_in_account.take().and_then(|fs| g.stores.get(&fs).cloned()) {
                Some(same) => {
                    g.stores.insert(format!("{name}:"), same);
                }
                None => {
                    g.stores.entry(format!("{name}:")).or_default();
                }
            }
        }
        if matches!(kind, "drive" | "onedrive") && opts.non_interactive {
            return Ok(ConfigStep {
                state: "*oauth-islocal,oauth,".into(),
                option: Some(ConfigQuestion {
                    name: "config_is_local".into(),
                    help: "Use web browser to automatically authenticate rclone with remote?".into(),
                    default: Value::Bool(true),
                    kind: "bool".into(),
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
        Ok(ConfigStep::default())
    }

    async fn config_update(&self, name: &str, parameters: Map<String, Value>, opts: &ConfigOpts) -> Result<ConfigStep> {
        self.enter("config/update")?;
        {
            let mut g = self.inner.lock().unwrap();
            let Some(m) = g.config.get_mut(name) else {
                return Err(RcloneError::new(
                    ErrorKind::BadRequest,
                    "config/update",
                    "remote not found",
                ));
            };
            for (k, v) in parameters.into_iter().filter(|(k, _)| !k.starts_with("config_")) {
                m.insert(k, v);
            }
        }
        if let Some((state, result)) = &opts.continue_with {
            if state.starts_with("*oauth-islocal") && result == "true" {
                // Start the "browser" flow and block until the test completes it,
                // as rclone's config/update does.
                {
                    let mut g = self.inner.lock().unwrap();
                    g.oauth = Some((
                        format!("http://127.0.0.1:53682/auth?state=mock-{name}"),
                        OAuthOutcome::Pending,
                    ));
                }
                loop {
                    let outcome = self.inner.lock().unwrap().oauth.as_ref().map(|(_, o)| *o);
                    match outcome {
                        Some(OAuthOutcome::Pending) => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
                        Some(OAuthOutcome::Approved) => {
                            let mut g = self.inner.lock().unwrap();
                            g.oauth = None;
                            if let Some(m) = g.config.get_mut(name) {
                                m.insert("token".into(), json!("{\"access_token\":\"mock\"}"));
                            }
                            drop(g);
                            return Ok(self.onedrive_step(name, "choose_type", "").unwrap_or_default());
                        }
                        Some(OAuthOutcome::Denied) | None => {
                            self.inner.lock().unwrap().oauth = None;
                            return Err(RcloneError::new(
                                ErrorKind::Other,
                                "config/update",
                                "config failed to refresh token: oauth authentication was cancelled",
                            ));
                        }
                    }
                }
            }
            if let Some(step) = self.onedrive_step(name, state, result) {
                return Ok(step);
            }
        }
        Ok(ConfigStep::default())
    }

    async fn config_delete(&self, name: &str) -> Result<()> {
        self.enter("config/delete")?;
        let mut g = self.inner.lock().unwrap();
        g.config.remove(name);
        Ok(())
    }

    async fn config_providers(&self) -> Result<Vec<ProviderInfo>> {
        self.enter("config/providers")?;
        let opt = |name: &str, required: bool, advanced: bool, sensitive: bool| ProviderOption {
            name: name.into(),
            help: format!("{name} option"),
            default: Value::String(String::new()),
            required,
            advanced,
            is_password: false,
            sensitive,
            hide: 0,
            kind: "string".into(),
            examples: None,
        };
        let p = |name: &str, desc: &str, options: Vec<ProviderOption>| ProviderInfo {
            name: name.into(),
            description: desc.into(),
            prefix: name.into(),
            options,
            hide: false,
        };
        Ok(vec![
            p(
                "drive",
                "Google Drive",
                vec![
                    opt("client_id", false, false, true),
                    opt("use_trash", false, true, false),
                ],
            ),
            p(
                "onedrive",
                "Microsoft OneDrive",
                vec![
                    opt("client_id", false, false, true),
                    opt("hard_delete", false, true, false),
                ],
            ),
            p(
                "drime",
                "Drime",
                vec![
                    opt("access_token", false, false, true),
                    opt("hard_delete", false, true, false),
                ],
            ),
            p("local", "Local Disk", vec![]),
            p("memory", "In memory object storage system.", vec![]),
            p(
                "alias",
                "Alias for an existing remote",
                vec![opt("remote", true, false, false)],
            ),
            p(
                "sftp",
                "SSH/SFTP",
                vec![
                    opt("host", true, false, false),
                    opt("user", false, false, false),
                    opt("port", false, true, false),
                ],
            ),
        ])
    }

    async fn config_paths(&self) -> Result<ConfigPaths> {
        self.enter("config/paths")?;
        Ok(ConfigPaths {
            config: "/mock/rclone.conf".into(),
            ..Default::default()
        })
    }

    async fn oauth_status(&self) -> Result<OAuthStatus> {
        self.enter("config/oauthstatus")?;
        let g = self.inner.lock().unwrap();
        Ok(match g.oauth.as_ref().filter(|(_, o)| *o == OAuthOutcome::Pending) {
            Some((u, _)) => OAuthStatus {
                status: "running".into(),
                auth_url: Some(u.clone()),
            },
            None => OAuthStatus {
                status: "stopped".into(),
                auth_url: None,
            },
        })
    }

    async fn oauth_stop(&self) -> Result<()> {
        self.enter("config/oauthstop")?;
        let mut g = self.inner.lock().unwrap();
        match g.oauth.as_mut() {
            Some((_, o)) if *o == OAuthOutcome::Pending => {
                *o = OAuthOutcome::Denied;
                Ok(())
            }
            _ => Err(RcloneError::new(
                ErrorKind::Other,
                "config/oauthstop",
                "no OAuth authentication in progress",
            )),
        }
    }

    async fn list(&self, fs: &str, remote: &str, opts: &ListOpts) -> Result<Vec<RemoteEntry>> {
        self.note("operations/list", fs, remote);
        self.enter("operations/list")?;
        let slow = self.inner.lock().unwrap().list_latency.get(fs).copied().unwrap_or(0);
        if slow > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(slow)).await;
        }
        if is_local(fs) {
            return Err(RcloneError::new(
                ErrorKind::BadRequest,
                "operations/list",
                "mock lists remotes only",
            ));
        }
        self.store_for(fs)?;
        if let Some(e) = self.missing_folder_error("operations/list", fs, remote.trim_matches('/')) {
            return Err(e);
        }
        let g = self.inner.lock().unwrap();
        if g.unlistable
            .contains(&(fs.to_string(), remote.trim_matches('/').to_string()))
        {
            return Err(RcloneError {
                kind: ErrorKind::Other,
                path: "operations/list".into(),
                status: Some(500),
                message:
                    "error in ListJSON: couldn't list files: invalidRequest: invalidResourceId: ObjectHandle is Invalid"
                        .into(),
            });
        }
        let empty = MockStore::default();
        let s = g.stores.get(fs).unwrap_or(&empty);
        let base = remote.trim_matches('/');
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base}/")
        };
        // Range queries over the sorted maps: listing one folder costs its
        // size, not the whole store (the 100k-item index test relies on it).
        // Parents are always explicit (put/mkdir/rename create them).
        fn under<V>(m: &BTreeMap<String, V>, prefix: &str) -> bool {
            m.range(prefix.to_string()..)
                .next()
                .map(|(k, _)| k.starts_with(prefix))
                .unwrap_or(false)
        }
        if !base.is_empty() && !s.dirs.contains_key(base) && !under(&s.files, &prefix) && !under(&s.dirs, &prefix) {
            return Err(not_found("operations/list", "directory not found"));
        }
        let direct = |p: &str| -> bool { p.len() > prefix.len() && (opts.recurse || !p[prefix.len()..].contains('/')) };
        let mut dir_entries = Vec::new();
        let mut file_entries = Vec::new();
        if !opts.files_only {
            for (d, id) in s
                .dirs
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
            {
                if direct(d) {
                    dir_entries.push((d.clone(), id.clone()));
                }
            }
        }
        if !opts.dirs_only {
            for (k, o) in s
                .files
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
            {
                if direct(k) {
                    file_entries.push((k.clone(), o.clone()));
                }
            }
        }
        drop(g);
        let mut out = Vec::with_capacity(dir_entries.len() + file_entries.len());
        for (d, id) in dir_entries {
            out.push(self.entry_for(&d, None, Some(&id), opts));
        }
        for (k, o) in file_entries {
            out.push(self.entry_for(&k, Some(&o), None, opts));
        }
        Ok(out)
    }

    async fn stat(&self, fs: &str, remote: &str, opts: &ListOpts) -> Result<Option<RemoteEntry>> {
        self.note("operations/stat", fs, remote);
        self.enter("operations/stat")?;
        self.pause().await;
        if is_local(fs) {
            let p = Path::new(fs).join(remote);
            return Ok(std::fs::metadata(&p).ok().map(|m| RemoteEntry {
                path: remote.to_string(),
                name: remote.rsplit('/').next().unwrap_or(remote).to_string(),
                size: if m.is_dir() { -1 } else { m.len() as i64 },
                mod_time: m.modified().ok().map(DateTime::<Utc>::from),
                is_dir: m.is_dir(),
                id: None,
                hashes: None,
                mime_type: None,
            }));
        }
        self.store_for(fs)?;
        if let Some(e) = self.missing_folder_error("operations/stat", fs, parent_of(remote.trim_matches('/'))) {
            return Err(e);
        }
        let g = self.inner.lock().unwrap();
        let p = remote.trim_matches('/');
        let Some(s) = g.stores.get(fs) else { return Ok(None) };
        if let Some(o) = s.files.get(p) {
            let o = o.clone();
            drop(g);
            return Ok(Some(self.entry_for(p, Some(&o), None, opts)));
        }
        let pre = format!("{p}/");
        let implicit = s
            .files
            .range(pre.clone()..)
            .next()
            .map(|(k, _)| k.starts_with(&pre))
            .unwrap_or(false);
        if let Some(id) = s.dirs.get(p).cloned() {
            drop(g);
            return Ok(Some(self.entry_for(p, None, Some(&id), opts)));
        }
        if implicit {
            drop(g);
            return Ok(Some(self.entry_for(p, None, None, opts)));
        }
        Ok(None)
    }

    async fn fsinfo(&self, fs: &str) -> Result<FsInfo> {
        self.note("operations/fsinfo", fs, "");
        self.enter("operations/fsinfo")?;
        let mut features = BTreeMap::new();
        features.insert("CanHaveEmptyDirectories".to_string(), true);
        features.insert("Move".to_string(), true);
        features.insert("DirMove".to_string(), true);
        features.insert("Purge".to_string(), true);
        Ok(FsInfo {
            name: fs.trim_end_matches(':').to_string(),
            hashes: if self.hashless() { vec![] } else { vec!["md5".into()] },
            precision_ns: if self.stamps_uploads() {
                crate::types::MODTIME_NOT_SUPPORTED
            } else {
                1
            },
            features,
        })
    }

    async fn about(&self, fs: &str) -> Result<About> {
        self.note("operations/about", fs, "");
        self.enter("operations/about")?;
        let used: i64 = self.store(fs).files.values().map(|o| o.data.len() as i64).sum();
        Ok(About {
            total: Some(1 << 40),
            used: Some(used),
            free: Some((1 << 40) - used),
            trashed: None,
        })
    }

    async fn account(&self, remote: &str) -> Result<Option<crate::account::AccountName>> {
        self.enter("account")?;
        Ok(self.inner.lock().unwrap().accounts.get(remote).cloned())
    }

    async fn content_tag(&self, fs: &str, id: &str) -> Result<Option<ContentTag>> {
        self.enter("drime/file-entry")?;
        self.pause().await;
        let mut g = self.inner.lock().unwrap();
        if !g.content_tags || is_local(fs) {
            return Ok(None);
        }
        // By ID, wherever in the account the entry is (as the service does).
        let (name, _) = crate::api::split_remote(fs);
        let found = g
            .stores
            .iter()
            .filter(|(k, _)| crate::api::split_remote(k).0 == name)
            .flat_map(|(_, s)| s.files.values())
            .find(|o| o.id == id)
            .cloned();
        let Some(o) = found else {
            return Err(not_found("drime/file-entry", "no such file entry"));
        };
        let sum = md5_hex(&o.data);
        let tag = match g.tags.get(id) {
            Some((tag, of)) if *of == sum => tag.clone(),
            _ => {
                g.tag_seq += 1;
                let tag = format!("stored-{}", g.tag_seq);
                g.tags.insert(id.to_string(), (tag.clone(), sum));
                tag
            }
        };
        Ok(Some(ContentTag {
            tag,
            mtime_s: Some(o.mod_time.timestamp()),
            edited_in_place: g.edited.contains(id),
            deleted: false,
        }))
    }

    async fn hashsum_file(&self, fs: &str, remote: &str, hash_type: &str) -> Result<Option<String>> {
        self.note("operations/hashsumfile", fs, remote);
        self.enter("operations/hashsumfile")?;
        if hash_type != "md5" {
            return Ok(None);
        }
        let (data, _) = self.read_any(fs, remote, "operations/hashsumfile")?;
        Ok(Some(md5_hex(&data)))
    }

    async fn copyfile_watched(
        &self,
        src_fs: &str,
        src_remote: &str,
        dst_fs: &str,
        dst_remote: &str,
        progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<()> {
        // Before the copy, as rclone's stats do while it runs: a quarter,
        // then three quarters (the last bytes are never reported before
        // the copy ends). The size is read without counting a call.
        let size = if is_local(src_fs) {
            std::fs::metadata(Path::new(src_fs).join(src_remote))
                .map(|m| m.len())
                .ok()
        } else {
            let g = self.inner.lock().unwrap();
            g.stores
                .get(src_fs)
                .and_then(|s| s.files.get(src_remote.trim_matches('/')))
                .map(|o| o.data.len() as u64)
        };
        if let Some(n) = size {
            // Spread over the mock's latency, as a real copy's are.
            let ms = self.inner.lock().unwrap().latency_ms;
            progress(n / 4, n);
            if ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(ms / 2)).await;
            }
            progress(n * 3 / 4, n);
        }
        self.copyfile(src_fs, src_remote, dst_fs, dst_remote).await
    }

    async fn copyfile(&self, src_fs: &str, src_remote: &str, dst_fs: &str, dst_remote: &str) -> Result<()> {
        self.note("operations/copyfile", src_fs, src_remote);
        self.note("operations/copyfile", dst_fs, dst_remote);
        self.enter("operations/copyfile")?;
        if !is_local(dst_fs) {
            let slow = {
                let mut g = self.inner.lock().unwrap();
                let new = !g
                    .stores
                    .get(dst_fs)
                    .is_some_and(|s| s.files.contains_key(dst_remote.trim_matches('/')));
                if g.uploads_show_early && new {
                    let now = Self::now(&g);
                    Self::put_locked(&mut g, dst_fs, dst_remote, b"", now, false);
                }
                g.upload_latency_ms
            };
            if slow > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(slow)).await;
            }
        }
        self.pause().await;
        let (data, t) = self.read_any(src_fs, src_remote, "operations/copyfile")?;
        let t = if self.stamps_uploads() && !is_local(dst_fs) {
            // The server stamps its own time, to the second.
            let now = Utc::now() + chrono::Duration::seconds(self.inner.lock().unwrap().clock_offset_secs);
            DateTime::from_timestamp(now.timestamp(), 0).unwrap_or(now)
        } else {
            t
        };
        self.write_any(dst_fs, dst_remote, &data, t, "operations/copyfile")?;
        self.take_fail_after("operations/copyfile")
    }

    async fn movefile(&self, src_fs: &str, src_remote: &str, dst_fs: &str, dst_remote: &str) -> Result<()> {
        self.note("operations/movefile", src_fs, src_remote);
        self.note("operations/movefile", dst_fs, dst_remote);
        self.enter("operations/movefile")?;
        self.pause().await;
        if src_fs == dst_fs && !is_local(src_fs) {
            if !self.exists(src_fs, src_remote) {
                return Err(not_found("operations/movefile", "object not found"));
            }
            let wait = {
                let mut g = self.inner.lock().unwrap();
                Self::rename_locked(&mut g, src_fs, src_remote, dst_remote);
                if self.like_drime {
                    // The server stamps the rename's time; the ID stays.
                    let now = Self::now(&g);
                    let now = DateTime::from_timestamp(now.timestamp(), 0).unwrap_or(now);
                    if let Some(o) = g
                        .stores
                        .get_mut(src_fs)
                        .and_then(|s| s.files.get_mut(dst_remote.trim_matches('/')))
                    {
                        o.mod_time = now;
                    }
                }
                g.rename_answer_latency_ms
            };
            if wait > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
            }
            return Ok(());
        }
        let (data, t) = self.read_any(src_fs, src_remote, "operations/movefile")?;
        self.write_any(dst_fs, dst_remote, &data, t, "operations/movefile")?;
        if is_local(src_fs) {
            let _ = std::fs::remove_file(Path::new(src_fs).join(src_remote));
        } else {
            self.remove(src_fs, src_remote);
        }
        Ok(())
    }

    async fn deletefile(&self, fs: &str, remote: &str) -> Result<()> {
        self.note("operations/deletefile", fs, remote);
        self.enter("operations/deletefile")?;
        self.pause().await;
        self.store_for(fs)?;
        let mut g = self.inner.lock().unwrap();
        let removed = g
            .stores
            .get_mut(fs)
            .and_then(|s| s.files.remove(remote.trim_matches('/')));
        match removed {
            Some(_) => Ok(()),
            None => Err(not_found("operations/deletefile", "object not found")),
        }
    }

    async fn mkdir(&self, fs: &str, remote: &str) -> Result<()> {
        self.note("operations/mkdir", fs, remote);
        self.enter("operations/mkdir")?;
        self.store_for(fs)?;
        let mut g = self.inner.lock().unwrap();
        let mut d = remote.trim_matches('/').to_string();
        while !d.is_empty() {
            if !g.stores.get(fs).map(|s| s.dirs.contains_key(&d)).unwrap_or(false) {
                let id = Self::new_id(&mut g);
                g.stores.entry(fs.into()).or_default().dirs.insert(d.clone(), id);
            }
            d = parent_of(&d).to_string();
        }
        Ok(())
    }

    async fn rmdir(&self, fs: &str, remote: &str) -> Result<()> {
        self.note("operations/rmdir", fs, remote);
        self.enter("operations/rmdir")?;
        let p = remote.trim_matches('/').to_string();
        let mut g = self.inner.lock().unwrap();
        let Some(s) = g.stores.get_mut(fs) else {
            return Err(not_found("operations/rmdir", "directory not found"));
        };
        let prefix = format!("{p}/");
        if s.files.keys().any(|k| k.starts_with(&prefix)) || s.dirs.keys().any(|k| k.starts_with(&prefix)) {
            return Err(RcloneError::new(
                ErrorKind::Other,
                "operations/rmdir",
                "directory not empty",
            ));
        }
        match s.dirs.remove(&p) {
            Some(_) => Ok(()),
            None => Err(not_found("operations/rmdir", "directory not found")),
        }
    }

    async fn purge(&self, fs: &str, remote: &str) -> Result<()> {
        self.note("operations/purge", fs, remote);
        self.enter("operations/purge")?;
        if !self.exists(fs, remote)
            && !self
                .store(fs)
                .files
                .keys()
                .any(|k| k.starts_with(&format!("{}/", remote.trim_matches('/'))))
        {
            return Err(not_found("operations/purge", "directory not found"));
        }
        self.remove(fs, remote);
        Ok(())
    }

    async fn movedir(&self, fs: &str, src: &str, dst: &str) -> Result<()> {
        self.note("sync/move", fs, src);
        self.note("sync/move", fs, dst);
        self.enter("sync/move")?;
        let s = self.store(fs);
        let prefix = format!("{}/", src.trim_matches('/'));
        if !s.dirs.contains_key(src.trim_matches('/')) && !s.files.keys().any(|k| k.starts_with(&prefix)) {
            return Err(not_found("sync/move", "directory not found"));
        }
        let mut g = self.inner.lock().unwrap();
        Self::rename_locked(&mut g, fs, src, dst);
        Ok(())
    }
}

/// Convenience: join a drive root and a relative path the way the engine does.
pub fn remote_path(root: &str, rel: &str) -> String {
    join_remote(root, rel)
}
