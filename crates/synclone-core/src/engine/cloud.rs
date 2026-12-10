//! Every rclone call the engine makes for a drive goes through [`Cloud`].
//! It takes paths inside the drive (`RelPath`), builds the rclone path
//! (`remote:` + `root_path/<path>`), and checks it with [`scope::check`]
//! before rclone sees it. So a drive that shows one folder (D-034) cannot
//! list, download, upload to, move or delete anything above that folder,
//! even through a bad path read back from the database.
//!
//! It also holds a paused drive (retest item 3, D-039): every call that
//! moves data (upload, download, copy, move, delete, mkdir) reads the
//! drive's paused flag from the database at that moment and is refused
//! while it is set, whatever path the engine took to get there and however
//! old its copy of the drive is.

use anyhow::Result;
use synclone_rclone::{FsInfo, ListOpts, RcloneApi, RemoteEntry};

use super::Engine;
use crate::scope;
use crate::types::{Drive, RelPath};

/// The waits before making a folder is asked again; see [`Cloud::mkdir`].
const MKDIR_WAITS_MS: [u64; 2] = [500, 1500];

pub struct Cloud<'a> {
    api: &'a dyn RcloneApi,
    db: &'a crate::db::Db,
    d: &'a Drive,
    eng: &'a Engine,
}

/// A service refusing a drive's account as a whole (D-055): since when,
/// when it is asked next, and what it last said.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub since: i64,
    pub next_ask: i64,
    pub last: synclone_rclone::RcloneError,
}

/// A hold that has lasted this long is no longer taken for one that
/// passes by itself: the user is asked to sign in again (D-056). A day:
/// the holds seen so far lasted hours, and the sentence shown during a
/// hold already says "longer than a day".
pub const SIGN_IN_AGAIN_AFTER_MS: i64 = 24 * 60 * 60 * 1000;

fn since_key(id: crate::types::DriveId) -> String {
    format!("refused_since_{id}")
}

/// How often a service that refuses is asked again: every minute for the
/// first ten, then every five. One question, not one per waiting step.
fn ask_again_after_ms(refused_for_ms: i64) -> i64 {
    if refused_for_ms < 10 * 60_000 {
        60_000
    } else {
        5 * 60_000
    }
}

/// Whether `e` is (or wraps) the answer of a service that refuses the
/// account as a whole for now.
pub fn is_refused_for_now(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<synclone_rclone::RcloneError>()
            .map(|r| r.is_refused())
            .unwrap_or(false)
            || c.downcast_ref::<CloudError>()
                .map(|ce| matches!(ce, CloudError::Rclone(r) if r.is_refused()))
                .unwrap_or(false)
    })
}

/// The refusal for a paused drive (see the module notes). The op runner
/// treats it as "wait", not as a failure.
#[derive(Debug)]
pub struct DrivePaused(pub String);

impl std::fmt::Display for DrivePaused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is paused", self.0)
    }
}

impl std::error::Error for DrivePaused {}

/// Whether `e` is (or wraps) a [`DrivePaused`] refusal.
pub fn is_paused(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<DrivePaused>().is_some()
            || c.downcast_ref::<CloudError>()
                .map(|ce| matches!(ce, CloudError::Refused(r) if r.downcast_ref::<DrivePaused>().is_some()))
                .unwrap_or(false)
    })
}

impl Engine {
    /// The cloud side of drive `d`, limited to its folder.
    pub fn cloud<'a>(&'a self, d: &'a Drive) -> Cloud<'a> {
        Cloud {
            api: self.api.as_ref(),
            db: self.db.as_ref(),
            d,
            eng: self,
        }
    }

    /// While the drive's service refuses the account as a whole: plain
    /// words about it, for the tray and the drive's details. `None` when
    /// the service answers. (D-055)
    pub fn waiting_for_service(&self, id: crate::types::DriveId) -> Option<String> {
        if !self.refused.lock().unwrap().contains_key(&id) {
            return None;
        }
        let d = self.drive(id).ok()?;
        let service = super::drives::service_name(&d.provider_type);
        Some(format!(
            "{service} is not letting Synclone in right now. Nothing is wrong with your files: nothing has been changed or removed, \
             and what you change here is kept. Synclone asks again every few minutes and carries on by itself when {service} lets it in. \
             If this lasts longer than a day, open {service} in your browser and sign in there once."
        ))
    }

    /// The drive's sign-in has to be made again by the user: the service
    /// said the sign-in itself is no longer valid, or it has refused for
    /// longer than [`SIGN_IN_AGAIN_AFTER_MS`]. Plain words for What needs
    /// attention; `None` otherwise. The drive goes on waiting and asking
    /// meanwhile, and carries on by itself if the service lets it in.
    pub fn sign_in_needed(&self, id: crate::types::DriveId) -> Option<String> {
        let (since, gone) = {
            let g = self.refused.lock().unwrap();
            let r = g.get(&id)?;
            (r.since, r.last.says_sign_in_is_gone())
        };
        if !gone && self.now() - since < SIGN_IN_AGAIN_AFTER_MS {
            return None;
        }
        let d = self.drive(id).ok()?;
        let service = super::drives::service_name(&d.provider_type);
        Some(if gone {
            format!(
                "{service} no longer accepts this computer's sign-in. Nothing has been changed or removed, and what you change here is kept.                  Sign in to {service} again and syncing carries on where it stopped."
            )
        } else {
            format!(
                "{service} has not let Synclone in for more than a day. Nothing has been changed or removed, and what you change here is kept.                  Sign in to {service} again and syncing carries on where it stopped."
            )
        })
    }

    /// The service answers for this drive again (or the drive has a new
    /// sign-in): the hold is over.
    pub(crate) fn hold_is_over(&self, id: crate::types::DriveId) -> Option<Refusal> {
        let was = self.refused.lock().unwrap().remove(&id);
        if was.is_some() {
            let _ = self.db.set_setting(&since_key(id), "");
        }
        was
    }

    /// Tests of the service and its windows: the drive's service has
    /// just refused the account with `message` (rclone's words).
    pub fn refused_for_test(&self, id: crate::types::DriveId, message: &str) {
        let now = self.now();
        self.refused.lock().unwrap().insert(
            id,
            Refusal {
                since: now,
                next_ask: now + ask_again_after_ms(0),
                last: synclone_rclone::RcloneError::from_response("operations/list", 500, message),
            },
        );
    }

    /// Tests: what a restart of Synclone forgets about holds.
    pub fn forget_holds_for_test(&self) {
        self.refused.lock().unwrap().clear();
    }

    /// How long until the drive's service is asked again, while it refuses.
    pub(crate) fn refused_wait_ms(&self, id: crate::types::DriveId) -> Option<i64> {
        let now = self.now();
        self.refused.lock().unwrap().get(&id).map(|r| (r.next_ask - now).max(0))
    }
}

impl Cloud<'_> {
    /// Before a call: while the service refuses the account, only one
    /// call every so often goes through to ask again; the others get the
    /// service's last answer without asking it. A service that refuses is
    /// not asked once per waiting step.
    fn gate(&self) -> Result<(), CloudError> {
        let now = self.eng.now();
        let mut g = self.eng.refused.lock().unwrap();
        if let Some(r) = g.get_mut(&self.d.id) {
            if now < r.next_ask {
                return Err(CloudError::Rclone(r.last.clone()));
            }
            r.next_ask = now + ask_again_after_ms(now - r.since);
        }
        Ok(())
    }

    /// After a call: note that the service refuses, or that it answers
    /// again. Said once each way, in the log and in Recent activity.
    fn seen<T>(&self, r: std::result::Result<T, synclone_rclone::RcloneError>) -> Result<T, CloudError> {
        let now = self.eng.now();
        let service = super::drives::service_name(&self.d.provider_type);
        match &r {
            Err(e) if e.is_refused() => {
                let mut g = self.eng.refused.lock().unwrap();
                match g.get_mut(&self.d.id) {
                    Some(have) => have.last = e.clone(),
                    None => {
                        // Since when: kept across a restart of Synclone, so
                        // that a hold is not counted from the start again.
                        let key = since_key(self.d.id);
                        let since = self
                            .db
                            .setting(&key)
                            .ok()
                            .flatten()
                            .and_then(|s| s.parse::<i64>().ok())
                            .filter(|s| *s <= now)
                            .unwrap_or(now);
                        let _ = self.db.set_setting(&key, &since.to_string());
                        g.insert(
                            self.d.id,
                            Refusal {
                                since,
                                next_ask: now + ask_again_after_ms(0),
                                last: e.clone(),
                            },
                        );
                        drop(g);
                        tracing::warn!(
                            "{}: {service} refuses the account for now; waiting and asking again: {e}",
                            self.d.display_name
                        );
                        self.db.log_activity_with(
                            Some(self.d.id),
                            None,
                            "drive",
                            &format!(
                                "{}: {service} is not letting Synclone in right now. Nothing is lost; syncing carries on by itself when it does.",
                                self.d.display_name
                            ),
                            Some(&e.to_string()),
                            false,
                        );
                    }
                }
            }
            // Any answer about the files themselves, "not there" included,
            // is the service talking again.
            Ok(_)
            | Err(synclone_rclone::RcloneError {
                kind: synclone_rclone::ErrorKind::NotFound,
                ..
            }) => {
                if let Some(was) = self.eng.hold_is_over(self.d.id) {
                    tracing::info!(
                        "{}: {service} answers again after {} min; syncing again",
                        self.d.display_name,
                        (now - was.since) / 60_000
                    );
                    self.db.log_activity(
                        Some(self.d.id),
                        None,
                        "drive",
                        &format!(
                            "{}: {service} is letting Synclone in again; syncing again",
                            self.d.display_name
                        ),
                        false,
                    );
                    // What waited runs now, not at its next turn.
                    let c = self.db.lock();
                    let _ = c.execute(
                        "UPDATE ops SET not_before = 0 WHERE state = 'pending' AND drive_id = ?1",
                        [self.d.id],
                    );
                }
            }
            Err(_) => {}
        }
        r.map_err(CloudError::from)
    }

    fn path(&self, rel: &RelPath) -> Result<String> {
        let p = self.d.remote_path(rel);
        scope::check(self.d, &p)?;
        Ok(p)
    }

    /// Refuse while the drive is paused, as recorded now.
    fn not_paused(&self) -> Result<(), CloudError> {
        let paused = match self.db.drive(self.d.id) {
            Ok(Some(now)) => now.paused,
            // Not a stored drive (some tests): its own flag.
            _ => self.d.paused,
        };
        if paused {
            return Err(CloudError::Refused(anyhow::Error::new(DrivePaused(
                self.d.display_name.clone(),
            ))));
        }
        Ok(())
    }

    pub async fn list(&self, rel: &RelPath, opts: &ListOpts) -> Result<Vec<RemoteEntry>, CloudError> {
        let p = self.path(rel)?;
        self.gate()?;
        self.seen(self.api.list(&self.d.fs(), &p, opts).await)
    }

    pub async fn stat(&self, rel: &RelPath, opts: &ListOpts) -> Result<Option<RemoteEntry>, CloudError> {
        let p = self.path(rel)?;
        self.gate()?;
        self.seen(self.api.stat(&self.d.fs(), &p, opts).await)
    }

    /// The service's capabilities. Asked of the remote's root: it names no
    /// file or folder, and rclone reports the same for every path.
    pub async fn fsinfo(&self) -> Result<FsInfo, CloudError> {
        Ok(self.api.fsinfo(&self.d.fs()).await?)
    }

    /// Make the folder `rel`, with the folders above it.
    ///
    /// "Not found" in answer to making something can only be about the
    /// folder it goes in, and rclone makes that one first: so the service
    /// does not know yet what it was just given. OneDrive answered so on
    /// 10 Dec ("itemNotFound: Item not found", a folder inside a folder
    /// made a moment before; D-055), the answer was read as final like any
    /// "not found", and the folder stood in "What needs attention" until
    /// the next look made it. Asked again here after a short wait, twice;
    /// an answer that still stands is passed on as one to try again later,
    /// never as final.
    pub async fn mkdir(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        let mut waits = MKDIR_WAITS_MS.iter();
        loop {
            self.gate()?;
            match self.api.mkdir(&self.d.fs(), &p).await {
                Ok(()) => return self.seen(Ok(())),
                Err(e) if e.is_not_found() => match waits.next() {
                    Some(ms) => {
                        tracing::info!(
                            "{}: the cloud does not know the folder {} goes in yet ({e}); asking again in {ms} ms",
                            self.d.display_name,
                            rel.as_str()
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(*ms)).await;
                        self.not_paused()?;
                    }
                    None => {
                        let mut e = e;
                        e.kind = synclone_rclone::ErrorKind::Other;
                        return Err(e.into());
                    }
                },
                Err(e) => return self.seen(Err(e)),
            }
        }
    }

    /// Upload the local file `dir/name` to `rel`.
    pub async fn upload(&self, dir: &str, name: &str, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        self.gate()?;
        let size = std::fs::metadata(std::path::Path::new(dir).join(name))
            .map(|m| m.len())
            .unwrap_or(0);
        let t = self.eng.transfers.start(
            self.d.id,
            &self.d.display_name,
            rel,
            super::progress::Direction::Upload,
            size,
            None,
        );
        let r = self.seen(
            self.api
                .copyfile_watched(dir, name, &self.d.fs(), &p, &|done, total| t.update(done, total))
                .await,
        );
        if r.is_ok() {
            t.finished();
        }
        r
    }

    /// Download `rel` to the local file `dir/name`.
    pub async fn download(&self, rel: &RelPath, dir: &str, name: &str) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        self.gate()?;
        let size = self
            .db
            .item(self.d.id, rel)
            .ok()
            .flatten()
            .and_then(|i| i.remote)
            .map(|r| r.size.max(0) as u64)
            .unwrap_or(0);
        let t = self.eng.transfers.start(
            self.d.id,
            &self.d.display_name,
            rel,
            super::progress::Direction::Download,
            size,
            None,
        );
        let r = self.seen(
            self.api
                .copyfile_watched(&self.d.fs(), &p, dir, name, &|done, total| t.update(done, total))
                .await,
        );
        if r.is_ok() {
            t.finished();
        }
        r
    }

    /// Copy `rel` of this drive to `to` of drive `dst`, cloud to cloud
    /// (rclone streams it; nothing is stored here). Both paths pass their
    /// own drive's guard.
    pub async fn copy_to(&self, rel: &RelPath, dst: &Cloud<'_>, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        dst.not_paused()?;
        let (f, t) = (self.path(rel)?, dst.path(to)?);
        Ok(self.api.copyfile(&self.d.fs(), &f, &dst.d.fs(), &t).await?)
    }

    pub async fn movefile(&self, from: &RelPath, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let (f, t) = (self.path(from)?, self.path(to)?);
        self.gate()?;
        self.seen(self.api.movefile(&self.d.fs(), &f, &self.d.fs(), &t).await)
    }

    pub async fn movedir(&self, from: &RelPath, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let (f, t) = (self.path(from)?, self.path(to)?);
        self.gate()?;
        self.seen(self.api.movedir(&self.d.fs(), &f, &t).await)
    }

    pub async fn deletefile(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        self.gate()?;
        self.seen(self.api.deletefile(&self.d.fs(), &p).await)
    }

    pub async fn purge(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        self.gate()?;
        self.seen(self.api.purge(&self.d.fs(), &p).await)
    }
}

/// An rclone error (callers still match on "not found" and rate limits),
/// or the guard's refusal.
#[derive(Debug)]
pub enum CloudError {
    Rclone(synclone_rclone::RcloneError),
    Refused(anyhow::Error),
}

impl CloudError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, CloudError::Rclone(e) if e.is_not_found())
    }
    pub fn kind(&self) -> Option<synclone_rclone::ErrorKind> {
        match self {
            CloudError::Rclone(e) => Some(e.kind),
            CloudError::Refused(_) => None,
        }
    }
}

impl std::fmt::Display for CloudError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloudError::Rclone(e) => e.fmt(f),
            CloudError::Refused(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CloudError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CloudError::Rclone(e) => Some(e),
            CloudError::Refused(_) => None,
        }
    }
}

impl From<synclone_rclone::RcloneError> for CloudError {
    fn from(e: synclone_rclone::RcloneError) -> Self {
        CloudError::Rclone(e)
    }
}

impl From<anyhow::Error> for CloudError {
    fn from(e: anyhow::Error) -> Self {
        CloudError::Refused(e)
    }
}
