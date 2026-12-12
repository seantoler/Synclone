//! The `Provider` implementation for the Cloud Files API.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use cloud_filter::metadata::Metadata;
use cloud_filter::placeholder::{ConvertOptions, UpdateOptions};
use cloud_filter::placeholder::{PinOptions, PinState, Placeholder};
use cloud_filter::placeholder_create_info::PlaceholderCreateInfo;
use cloud_filter::root::{
    Connection, HydrationPolicy, HydrationType, PopulationType, ProtectionMode, SecurityId, Session, SyncRootId,
    SyncRootIdBuilder, SyncRootInfo,
};
use synclone_core::db::Db;
use synclone_core::provider::{DeletedCopy, LocalEntry, NameRules, Provider, ProviderEvent};
use synclone_core::*;
use synclone_rclone::{Endpoint, RcClient};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use windows::Win32::Foundation::ERROR_CLOUD_FILE_DEHYDRATION_DISALLOWED;

use crate::filter::Filter;
use crate::paths::{self, Blob, Place};
use crate::win;

/// How Windows hands a cloud-only file's content to the program reading
/// it (the sync root's hydration policy, D-067).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hydration {
    /// Windows holds every read until the whole file is here: what
    /// 0.1.0-alpha.2 and earlier registered (tests stand for it with this).
    Full,
    /// Reads are answered as soon as their bytes are here.
    Progressive,
}

/// A request Windows made for a file's bytes: the range it asked for, and
/// the flag set when Windows cancels it.
pub(crate) type Request = (std::ops::Range<u64>, Arc<AtomicBool>);

/// Settings for [`WindowsProvider::start`].
#[derive(Debug, Clone)]
pub struct WindowsProviderConfig {
    /// The app folder: one subfolder per cloud drive.
    pub sync_root: PathBuf,
    /// Distinguishes sync roots of one user (tests use a unique one each).
    pub account: String,
    /// Name in Explorer's navigation pane.
    pub display_name: String,
    /// `path,index` of the icon Explorer shows for the root.
    pub icon: String,
    /// How long a folder listing may wait for the cloud when the user opens
    /// a folder that was never indexed.
    pub list_wait: Duration,
    /// The hydration policy registered (D-067).
    pub hydration: Hydration,
}

impl WindowsProviderConfig {
    pub fn new(sync_root: impl Into<PathBuf>) -> Self {
        let icon = std::env::current_exe()
            .map(|p| format!("{},0", p.display()))
            .unwrap_or_else(|_| r"%SystemRoot%\system32\imageres.dll,197".into());
        Self {
            sync_root: sync_root.into(),
            account: "default".into(),
            display_name: APP_NAME.into(),
            icon,
            list_wait: Duration::from_secs(20),
            hydration: Hydration::Progressive,
        }
    }
}

/// Last pin attribute seen on a path, to report only changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PinMark {
    #[default]
    None,
    Pinned,
    Unpinned,
    Excluded,
}

impl PinMark {
    pub fn of(a: win::Attr) -> Self {
        if a.excluded() {
            PinMark::Excluded
        } else if a.pinned() {
            PinMark::Pinned
        } else if a.unpinned() {
            PinMark::Unpinned
        } else {
            PinMark::None
        }
    }
}

/// State shared by the provider and its callbacks.
pub(crate) struct Inner {
    pub root: PathBuf,
    pub db: Arc<Db>,
    /// A client and runtime of the provider's own, so hydration never
    /// waits for a free engine worker (the engine itself can block one in
    /// `CfHydratePlaceholder`).
    pub rc: RcClient,
    pub rt: tokio::runtime::Handle,
    pub rt_owner: Mutex<Option<tokio::runtime::Runtime>>,
    pub tx: UnboundedSender<ProviderEvent>,
    /// Engine downloads waiting to be handed to Windows: placeholder path
    /// key → staged file (served by the FETCH_DATA callback).
    pub staged: Mutex<HashMap<String, PathBuf>>,
    /// Drives being removed: their callbacks are answered without events.
    pub unregistering: Mutex<HashSet<DriveId>>,
    /// Requests for content in progress by file ID, with the bytes each
    /// asked for; a flag is set when Windows cancels that request.
    pub cancels: Mutex<HashMap<i64, Vec<Request>>>,
    /// The one download of each file under way (path key), which further
    /// requests for its bytes wait on (D-067).
    pub streams: Mutex<HashMap<String, Arc<crate::filter::Stream>>>,
    /// Files whose download failed after handing over some of its bytes
    /// (path key): no download of them starts until those bytes are
    /// dropped, so no program reads the start of one version and the rest
    /// of another (D-067).
    pub held: Mutex<HashSet<String>>,
    /// Set by [`WindowsProvider::stop_as_if_crashed`] (tests): nothing is
    /// cleaned up after it, as after a crash.
    pub crashed: AtomicBool,
    pub pins: Mutex<HashMap<String, PinMark>>,
    pub list_wait: Duration,
    /// Background downloads refused lately (path key → when), so Recent
    /// activity says so once, not for every retry of a search indexer.
    pub refused: Mutex<HashMap<String, std::time::Instant>>,
    /// Where downloads served here are recorded with their bytes (D-062).
    pub transfers: std::sync::OnceLock<Arc<synclone_core::engine::progress::Transfers>>,
    /// Progress reports handed to Windows (CfReportProviderProgress), for
    /// the layer 3 test of Explorer's progress.
    pub progress_reports: std::sync::atomic::AtomicU64,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(rt) = self.rt_owner.lock().unwrap().take() {
            // Safe to call from async code, unlike dropping a runtime.
            rt.shutdown_background();
        }
    }
}

impl Inner {
    pub fn emit(&self, ev: ProviderEvent) {
        let _ = self.tx.send(ev);
    }

    /// A background program asked for `rel` and was refused (finding 7 of
    /// the 4 Dec retest): Recent activity says so, at most every 10 minutes
    /// per file.
    pub fn note_refused(&self, d: &Drive, rel: &RelPath, why: &crate::requester::Refusal, by: &str) {
        let key = format!("{}/{}", d.id, rel);
        {
            let mut m = self.refused.lock().unwrap();
            let now = std::time::Instant::now();
            m.retain(|_, t| now.duration_since(*t) < Duration::from_secs(600));
            if m.contains_key(&key) {
                return;
            }
            m.insert(key, now);
        }
        self.db.log_activity_with(
            Some(d.id),
            Some(rel),
            "download",
            &why.line(rel.as_str()),
            Some(&format!(
                "Requested by {by}. Synclone downloads a file when you open it, not when a program reads files in the background."
            )),
            false,
        );
    }

    /// The connected drive whose folder is called `name`.
    pub fn drive_by_folder(&self, name: &str) -> Option<Drive> {
        self.db
            .drives()
            .ok()?
            .into_iter()
            .find(|d| d.state == DriveState::Connected && d.display_name.eq_ignore_ascii_case(name))
    }

    /// The drive and path inside it for a path on disk.
    pub fn locate(&self, path: &Path) -> Option<(Drive, RelPath)> {
        match paths::place(&self.root, path) {
            Place::TopLevel(f) => Some((self.drive_by_folder(&f)?, RelPath::root())),
            Place::Inside { folder, rel } => Some((self.drive_by_folder(&folder)?, rel)),
            _ => None,
        }
    }

    pub fn path_of(&self, d: &Drive, rel: &RelPath) -> PathBuf {
        paths::join(&self.root, &d.display_name, rel)
    }

    pub fn is_unregistering(&self, d: DriveId) -> bool {
        self.unregistering.lock().unwrap().contains(&d)
    }

    pub fn blob(&self, d: &Drive, size: i64, mtime_ns: i64) -> Vec<u8> {
        Blob {
            d: d.id,
            s: size,
            m: mtime_ns,
        }
        .to_bytes()
    }

    /// The create-info for one placeholder (file or on-demand folder).
    pub fn create_info(&self, d: &Drive, meta: &ItemMeta) -> PlaceholderCreateInfo {
        let mtime = meta.mtime_ns.unwrap_or_else(|| db::now_ms() * 1_000_000);
        let t = paths::file_time(mtime);
        let md = if meta.is_dir {
            Metadata::directory()
        } else {
            Metadata::file().size(meta.size.max(0) as u64)
        }
        .created(t)
        .written(t)
        .changed(t)
        .accessed(t);
        PlaceholderCreateInfo::new(meta.path.name())
            .metadata(md)
            .mark_in_sync()
            .blob(self.blob(d, meta.size, mtime))
    }

    /// Create one placeholder inside the existing folder `parent`.
    /// Something already there is left alone.
    pub fn create_placeholder(&self, d: &Drive, parent: &Path, meta: &ItemMeta) -> Result<()> {
        if parent.join(meta.path.name()).exists() {
            return Ok(());
        }
        match self.create_info(d, meta).create(parent) {
            Ok(_) => Ok(()),
            // Raced with Windows filling the folder: fine.
            Err(_) if parent.join(meta.path.name()).exists() => Ok(()),
            Err(e) => Err(anyhow!("creating the placeholder for {}: {e}", meta.path)),
        }
    }

    /// Make sure the folder `rel` exists on disk, creating any missing
    /// folders on the way as on-demand placeholders.
    pub fn ensure_dir(&self, d: &Drive, rel: &RelPath) -> Result<()> {
        let mut chain = rel.ancestors();
        chain.reverse();
        chain.push(rel.clone());
        for p in chain {
            let path = self.path_of(d, &p);
            if path.is_dir() {
                continue;
            }
            if p.is_root() {
                self.ensure_drive_folder(d)?;
                continue;
            }
            let parent = path
                .parent()
                .ok_or_else(|| anyhow!("{} has no parent", path.display()))?;
            let mtime = self.db.item(d.id, &p)?.and_then(|i| i.remote.and_then(|r| r.mtime_ns));
            self.create_placeholder(
                d,
                parent,
                &ItemMeta {
                    path: p.clone(),
                    is_dir: true,
                    size: 0,
                    mtime_ns: mtime,
                },
            )?;
        }
        Ok(())
    }

    /// The drive's top-level folder, as an on-demand placeholder folder so
    /// Windows asks for its contents and reports its deletion (D-022).
    pub fn ensure_drive_folder(&self, d: &Drive) -> Result<()> {
        let path = self.path_of(d, &RelPath::root());
        if path.is_dir() {
            if !win::attributes(&path).map(win::Attr::reparse).unwrap_or(false) {
                // An ordinary folder (e.g. made before the provider ran): adopt it.
                let mut ph = win32_placeholder(&path, false)?;
                ph.convert_to_placeholder(ConvertOptions::default().mark_in_sync().blob(self.blob(d, 0, 0)), None)?;
            }
            return Ok(());
        }
        std::fs::create_dir_all(&self.root)?;
        self.create_placeholder(
            d,
            &self.root,
            &ItemMeta {
                path: RelPath::new(&d.display_name).unwrap_or_default(),
                is_dir: true,
                size: 0,
                mtime_ns: Some(d.added_at * 1_000_000),
            },
        )
    }

    /// Set the pin state, remembering it so the change Windows reports back
    /// is not taken for the user's.
    pub fn set_pin(&self, path: &Path, state: PinState) -> Result<()> {
        let mark = match state {
            PinState::Pinned => PinMark::Pinned,
            PinState::Unpinned => PinMark::Unpinned,
            PinState::Excluded => PinMark::Excluded,
            _ => PinMark::None,
        };
        self.pins.lock().unwrap().insert(paths::key(path), mark);
        let mut ph = Placeholder::open(path).with_context(|| format!("opening {}", path.display()))?;
        ph.mark_pin(state, PinOptions::default())
            .with_context(|| format!("setting the pin state of {}", path.display()))?;
        drop(ph);
        win::notify_shell(path);
        Ok(())
    }

    /// A file or folder that has just become a placeholder (added here,
    /// now uploaded) is an ordinary download: no pin state of its own,
    /// unless its folder is kept on this device, whose setting it shares.
    /// Windows copies the pin attribute along with a file, so one from a
    /// folder kept on the device (a OneDrive-backed Desktop, say) arrived
    /// as "Always keep on this device", and one from a freed folder as
    /// "Free up space" (retest item 4, D-039).
    pub fn settle_new_pin(&self, path: &Path) -> Result<()> {
        let Some(a) = win::attributes(path) else { return Ok(()) };
        let parent_kept = path
            .parent()
            .and_then(win::attributes)
            .map(win::Attr::pinned)
            .unwrap_or(false);
        if parent_kept {
            if !a.pinned() {
                self.set_pin(path, PinState::Pinned)?;
            }
        } else if a.pinned() || a.unpinned() {
            self.set_pin(path, PinState::Unspecified)?;
        }
        Ok(())
    }

    /// Show `path` (and everything in it) as not synced: a placeholder in
    /// the excluded state, for which Explorer draws no status icon. An
    /// ordinary file or folder inside a sync root shows sync arrows for good
    /// (retest bug 3). Content stays as it is; what cannot be changed now
    /// (a file open elsewhere) is left and tried again on the next look.
    pub fn exclude_tree(&self, path: &Path) {
        let Some(a) = win::attributes(path) else { return };
        if !a.excluded() {
            let r = (|| -> Result<()> {
                if !a.reparse() {
                    let mut ph = win32_placeholder(path, false)?;
                    ph.convert_to_placeholder(ConvertOptions::default(), None)?;
                }
                self.set_pin(path, PinState::Excluded)
            })();
            if let Err(e) = r {
                tracing::debug!("not marking {} as not synced: {e:#}", path.display());
            }
        }
        if path.is_dir() {
            for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
                self.exclude_tree(&e.path());
            }
        }
    }

    /// Undo [`Self::exclude_tree`] for a folder that is a drive again:
    /// excluded items become ordinary files and folders, which the engine
    /// then treats as on any reconnect (D-037 item 12).
    pub fn unexclude_tree(&self, path: &Path) {
        if path.is_dir() {
            for e in std::fs::read_dir(path).into_iter().flatten().flatten() {
                self.unexclude_tree(&e.path());
            }
        }
        if win::attributes(path).map(win::Attr::excluded).unwrap_or(false) {
            // The pin bits are ordinary file attributes: reverting alone
            // would keep them, and the next conversion would be excluded
            // again. Clear the state first.
            let r = self
                .set_pin(path, PinState::Unspecified)
                .and_then(|_| win::revert_if_placeholder(path).map(|_| ()));
            if let Err(e) = r {
                tracing::warn!("{e:#}");
            }
            win::notify_shell(path);
        }
    }

    /// Something at the top of the Synclone folder, or inside it, that is
    /// not in a connected drive (a folder made or dropped there, or a
    /// disconnected drive's kept files) shows no sync status. Checked a
    /// moment later, so a drive being added or renamed is not caught.
    pub fn check_stray_later(self: &Arc<Self>, path: PathBuf) {
        // An ordinary folder or file made at the top of the Synclone folder
        // is never a drive's (a drive folder is a placeholder): no status
        // at once, not after the wait (finding 14 of the 4 Dec retest).
        // Only a placeholder can be a drive folder mid-rename (D-027).
        if let Place::TopLevel(f) = paths::place(&self.root, &path) {
            let ordinary = win::attributes(&path).map(|a| !a.reparse()).unwrap_or(false);
            if ordinary && self.drive_by_folder(&f).is_none() {
                self.exclude_tree(&path);
                win::notify_shell(&path);
                return;
            }
        }
        let inner = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let top = match paths::place(&inner.root, &path) {
                Place::TopLevel(f) => f,
                Place::Inside { folder, .. } => folder,
                _ => return,
            };
            if inner.drive_by_folder(&top).is_none() && path.exists() {
                inner.exclude_tree(&path);
            }
        });
    }

    /// Everything at the top of the Synclone folder that is not a
    /// connected drive's folder.
    pub fn exclude_strays(&self) {
        for e in std::fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if self.drive_by_folder(&name).is_none() {
                self.exclude_tree(&e.path());
            }
        }
    }

    pub fn is_populated_path(&self, path: &Path) -> bool {
        match win::attributes(path) {
            None => false,
            Some(a) if !a.reparse() => true,
            Some(_) => match Placeholder::open(path).and_then(|p| p.state()) {
                Ok(Some(st)) => !st.partial(),
                Ok(None) => true,
                Err(_) => false,
            },
        }
    }
}

/// The Cloud Files API provider. Dropping it disconnects from Windows
/// (Explorer then shows the folder as offline); the registration stays.
pub struct WindowsProvider {
    pub(crate) inner: Arc<Inner>,
    rx: Mutex<Option<UnboundedReceiver<ProviderEvent>>>,
    conn: Mutex<Option<Connection<Filter>>>,
    id: SyncRootId,
}

/// How long [`WindowsProvider::start`] waits for another process to let go
/// of the previous Synclone folder.
const MOVE_WAIT: Duration = Duration::from_secs(15);

fn root_id(account: &str) -> Result<SyncRootId> {
    Ok(SyncRootIdBuilder::new(APP_NAME)
        .user_security_id(SecurityId::current_user()?)
        .account_name(account)
        .build())
}

impl WindowsProvider {
    /// Register the sync root (once per user and account) and connect.
    /// `rclone` is the running `rclone rcd` (hydration streams from its
    /// `--rc-serve`).
    pub fn start(cfg: WindowsProviderConfig, db: Arc<Db>, rclone: Endpoint) -> Result<Self> {
        if !cloud_filter::root::is_supported().unwrap_or(false) {
            bail!("this version of Windows does not support cloud files (the Cloud Files API)");
        }
        std::fs::create_dir_all(&cfg.sync_root)?;
        let root = std::path::absolute(&cfg.sync_root)?;
        let id = root_id(&cfg.account)?;
        if id.is_registered()? {
            let at = id.info().map(|i| i.path()).ok();
            if at.as_deref().map(paths::key) != Some(paths::key(&root)) {
                // Windows refuses while another process is still connected
                // to the old folder (0x8007017C, "the cloud operation is
                // invalid"): a service that is still on its way out. Give
                // it time to let go (retest item 2, D-039).
                let t = std::time::Instant::now();
                loop {
                    match id.unregister() {
                        Ok(()) => break,
                        Err(e) if t.elapsed() < MOVE_WAIT => {
                            tracing::info!("the previous Synclone folder is still in use, waiting: {e}");
                            std::thread::sleep(Duration::from_millis(500));
                        }
                        Err(e) => return Err(anyhow!(e).context("moving the Synclone folder")),
                    }
                }
                // The folder chosen on first run (retest item 8): the old,
                // default one goes if nothing is in it.
                if let Some(old) = at {
                    let _ = std::fs::remove_dir(&old);
                }
            }
        }
        // Registration goes through WinRT, which can fail transiently
        // (seen with several registrations at once): retry briefly.
        let mut attempt = 0;
        loop {
            let info = SyncRootInfo::default()
                .with_display_name(&cfg.display_name)
                .with_icon(&cfg.icon)
                .with_version(VERSION)
                .with_hydration_type(match cfg.hydration {
                    Hydration::Full => HydrationType::Full,
                    Hydration::Progressive => HydrationType::Progressive,
                })
                // No automatic freeing by Windows (Storage Sense): downloads
                // stay until the user frees them (PLAN.md §1.1, D-038).
                .with_hydration_policy(flagset::FlagSet::<HydrationPolicy>::default())
                .with_population_type(PopulationType::Full)
                .with_protection_mode(ProtectionMode::Personal)
                .with_allow_pinning(true)
                .with_show_siblings_as_group(false)
                .with_path(&root)?;
            match id.register(info) {
                Ok(()) => break,
                // 0x801F000F, "do not attach the filter to the volume at this
                // time": the filter is busy with another registration (seen
                // on GitHub's Dev Drive for several seconds); keep trying
                // for about 15 s.
                Err(e) if attempt < 4 || (e.code().0 as u32 == 0x801F_000F && attempt < 12) => {
                    attempt += 1;
                    tracing::info!("registering the Synclone folder (attempt {attempt}): {e}");
                    std::thread::sleep(Duration::from_millis(300 * attempt.min(5)));
                }
                Err(e) => return Err(anyhow!(e).context("registering the Synclone folder with Windows")),
            }
        }
        // Explorer keeps the icon it drew last (a generic one, after an
        // install over a registration whose program was removed: finding 4
        // of the 4 Dec retest): tell it to draw the folder again.
        win::notify_shell(&root);
        win::notify_icons_changed();
        tracing::info!("registered the Synclone folder {} ({})", root.display(), cfg.account);
        let (tx, rx) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("synclone-hydrate")
            .enable_all()
            .build()?;
        let inner = Arc::new(Inner {
            root: root.clone(),
            db,
            rc: RcClient::new(rclone),
            rt: runtime.handle().clone(),
            rt_owner: Mutex::new(Some(runtime)),
            tx,
            staged: Default::default(),
            unregistering: Default::default(),
            cancels: Default::default(),
            streams: Default::default(),
            held: Default::default(),
            crashed: Default::default(),
            pins: Default::default(),
            list_wait: cfg.list_wait,
            refused: Default::default(),
            transfers: Default::default(),
            progress_reports: Default::default(),
        });
        let conn = Session::new()
            .connect(&root, Filter { inner: inner.clone() })
            .context("connecting to the Synclone folder")?;
        inner.exclude_strays();
        // Downloads a crash or power cut ended partway (D-067).
        for p in partial_list(&inner) {
            match drop_partial_once(&inner, &p) {
                Ok(true) => partial_record(&inner, &p, false),
                Ok(false) => drop_partial(inner.clone(), p),
                Err(e) => {
                    tracing::warn!("{}: {e:#}", p.display());
                    drop_partial(inner.clone(), p)
                }
            }
        }
        Ok(Self {
            inner,
            rx: Mutex::new(Some(rx)),
            conn: Mutex::new(Some(conn)),
            id,
        })
    }

    pub fn sync_root(&self) -> &Path {
        &self.inner.root
    }

    /// Disconnect and remove the registration (uninstall, tests). Files on
    /// disk are left as they are.
    pub fn unregister(&self) -> Result<()> {
        self.conn.lock().unwrap().take();
        self.id.unregister().context("unregistering the Synclone folder")?;
        Ok(())
    }

    /// Stop as a crash or power cut would: downloads under way end where
    /// they are and nothing is cleaned up afterwards (tests of what the
    /// next start does).
    #[doc(hidden)]
    pub fn stop_as_if_crashed(&self) {
        self.inner.crashed.store(true, std::sync::atomic::Ordering::SeqCst);
        self.disconnect();
    }

    /// Stop serving the folder without unregistering it (as when the
    /// service quits).
    pub fn disconnect(&self) {
        self.conn.lock().unwrap().take();
    }

    /// Whether the registration lets Windows free files by itself
    /// (Storage Sense). Synclone never asks for that (D-038).
    pub fn auto_dehydration_allowed(account: &str) -> Result<bool> {
        let info = root_id(account)?.info()?;
        Ok(info
            .hydration_policy()
            .contains(HydrationPolicy::AutoDehydrationAllowed))
    }

    /// The hydration policy sync root `account` is registered with now.
    pub fn hydration_of(account: &str) -> Result<Hydration> {
        Ok(match root_id(account)?.info()?.hydration_type() {
            HydrationType::Full | HydrationType::AlwaysFull => Hydration::Full,
            _ => Hydration::Progressive,
        })
    }

    /// Whether sync root `account` is registered for this user.
    pub fn is_registered(account: &str) -> Result<bool> {
        Ok(root_id(account)?.is_registered()?)
    }

    /// Where sync root `account` is registered, if it is.
    pub fn registered_path(account: &str) -> Result<Option<PathBuf>> {
        let id = root_id(account)?;
        if !id.is_registered()? {
            return Ok(None);
        }
        Ok(Some(id.info()?.path()))
    }

    /// Remove a sync root registration left behind (tests, uninstall).
    pub fn unregister_account(account: &str) -> Result<()> {
        let id = root_id(account)?;
        if id.is_registered()? {
            id.unregister()?;
        }
        Ok(())
    }

    fn path_of(&self, d: &Drive, p: &RelPath) -> PathBuf {
        self.inner.path_of(d, p)
    }

    /// Recycle a downloaded file, delete a placeholder; folders: both,
    /// throughout (§5 rule 6: downloaded content goes to the Recycle Bin).
    fn remove_tree(&self, path: &Path) -> Result<()> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        if meta.is_dir() {
            if let Ok(rd) = std::fs::read_dir(path) {
                for e in rd.flatten() {
                    self.remove_tree(&e.path())?;
                }
            }
            std::fs::remove_dir(path).with_context(|| format!("removing {}", path.display()))?;
            return Ok(());
        }
        if win::is_dehydrated(path) {
            std::fs::remove_file(path).with_context(|| format!("removing {}", path.display()))?;
            return Ok(());
        }
        if win::attributes(path).map(win::Attr::reparse).unwrap_or(false) {
            win::revert_placeholder(path)?;
        }
        win::recycle(path)
    }
}

impl WindowsProvider {
    /// Put the downloaded version `staged` into the downloaded file at
    /// `full`, keeping the file itself (its identity), when Windows will not
    /// dehydrate it because it was edited here. The engine has already
    /// saved the edited version as a conflict copy, and `expected` is that
    /// version: anything newer is left alone. (Found while fixing bug 4 of
    /// the alpha.1 trial: a real conflict on Windows could never finish.)
    fn replace_in_place(
        &self,
        drive: &Drive,
        path: &RelPath,
        full: &Path,
        staged: &Path,
        mtime_ns: i64,
        expected: LocalStatus,
    ) -> Result<LocalFingerprint> {
        use std::io::{Seek, Write};
        use std::os::windows::fs::OpenOptionsExt;
        win::revert_if_placeholder(full).with_context(|| format!("replacing {path}"))?;
        {
            let mut f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(full)
                .with_context(|| format!("opening {path}"))?;
            let now = paths::fingerprint(&f.metadata()?);
            if expected != LocalStatus::File(now) {
                bail!("{path} changed locally before it could be replaced");
            }
            let mut src = std::fs::File::open(staged)?;
            f.set_len(0)?;
            f.seek(std::io::SeekFrom::Start(0))?;
            std::io::copy(&mut src, &mut f)?;
            f.flush()?;
            let t = std::time::UNIX_EPOCH + Duration::from_nanos(mtime_ns.max(0) as u64);
            f.set_modified(t)?;
            f.sync_all()?;
        }
        let m = std::fs::symlink_metadata(full)?;
        let fp = paths::fingerprint(&m);
        let mut ph = win32_placeholder(full, false)?;
        ph.convert_to_placeholder(
            ConvertOptions::default()
                .mark_in_sync()
                .blob(self.inner.blob(drive, fp.size, fp.mtime_ns)),
            None,
        )
        .with_context(|| format!("marking {path} as synced"))?;
        drop(ph);
        Ok(fp)
    }
}

impl Drop for WindowsProvider {
    fn drop(&mut self) {
        self.conn.lock().unwrap().take();
    }
}

impl WindowsProvider {
    /// Progress reports handed to Windows so far.
    pub fn progress_reports(&self) -> u64 {
        self.inner.progress_reports.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Provider for WindowsProvider {
    fn attach_transfers(&self, transfers: Arc<synclone_core::engine::progress::Transfers>) {
        let _ = self.inner.transfers.set(transfers);
    }

    fn disconnect(&self) {
        self.conn.lock().unwrap().take();
    }

    fn register_drive(&self, drive: &Drive) -> Result<()> {
        self.inner.unregistering.lock().unwrap().remove(&drive.id);
        // A disconnected drive's kept files were shown as not synced.
        let dir = self.path_of(drive, &RelPath::root());
        if dir.is_dir() {
            self.inner.unexclude_tree(&dir);
        }
        self.inner.ensure_drive_folder(drive)?;
        win::notify_shell(&dir);
        Ok(())
    }

    fn unregister_drive(&self, drive: &Drive) -> Result<()> {
        let dir = self.path_of(drive, &RelPath::root());
        if paths::place(&self.inner.root, &dir) != Place::TopLevel(drive.display_name.clone()) {
            bail!("refusing to remove {} outside the Synclone folder", dir.display());
        }
        self.inner.unregistering.lock().unwrap().insert(drive.id);
        // Our own deletes raise no Cloud Files callbacks (spike, D-021), and
        // unregistering marks the drive so any stray one is ignored. Nothing
        // here can reach rclone.
        let r = if dir.exists() {
            std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))
        } else {
            Ok(())
        };
        r
    }

    fn release_drive(&self, drive: &Drive) -> Result<()> {
        let dir = self.path_of(drive, &RelPath::root());
        if paths::place(&self.inner.root, &dir) != Place::TopLevel(drive.display_name.clone()) {
            bail!("refusing to change {} outside the Synclone folder", dir.display());
        }
        // Callbacks for this drive are answered without events meanwhile;
        // nothing here can reach rclone.
        self.inner.unregistering.lock().unwrap().insert(drive.id);
        let report = crate::uninstall::release_folder(&dir);
        // Kept files are no longer synced: no sync arrows on them (retest
        // bug 3). Connecting again undoes this.
        if dir.is_dir() {
            self.inner.exclude_tree(&dir);
        }
        self.inner.unregistering.lock().unwrap().remove(&drive.id);
        for (p, why) in &report.left_alone {
            tracing::warn!(
                "disconnecting {}: left {} as it was: {why}",
                drive.display_name,
                p.display()
            );
        }
        tracing::info!(
            "disconnected {}: kept {} file(s), removed {} cloud-only placeholder(s)",
            drive.display_name,
            report.kept.len(),
            report.placeholders_removed
        );
        Ok(())
    }

    fn upsert_placeholders(&self, drive: &Drive, parent: &RelPath, items: &[ItemMeta]) -> Result<()> {
        self.inner.ensure_dir(drive, parent)?;
        let pdir = self.path_of(drive, parent);
        let mut first_err = None;
        for it in items {
            let path = self.path_of(drive, &it.path);
            let r = match win::attributes(&path) {
                None => self
                    .inner
                    .create_placeholder(drive, &pdir, it)
                    .inspect(|_| win::notify_created(&path, it.is_dir)),
                // Rule 1: a placeholder takes the cloud's new size and time.
                Some(a) if !it.is_dir && a.dehydrated() && a.reparse() => {
                    update_dehydrated(&self.inner, drive, &path, it)
                }
                Some(_) => Ok(()),
            };
            if let Err(e) = r {
                tracing::warn!("{e:#}");
                first_err.get_or_insert(e);
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn remove_local(&self, drive: &Drive, path: &RelPath) -> Result<()> {
        if path.is_root() {
            bail!("refusing to remove a whole drive folder this way");
        }
        self.remove_tree(&self.path_of(drive, path))
    }

    fn set_state(&self, drive: &Drive, path: &RelPath, state: LocalState) -> Result<()> {
        let full = self.path_of(drive, path);
        let Ok(meta) = std::fs::symlink_metadata(&full) else {
            return Ok(());
        };
        if meta.is_dir() {
            return Ok(());
        }
        let attr = win::Attr(std::os::windows::fs::MetadataExt::file_attributes(&meta));
        let fp = paths::fingerprint(&meta);
        match state {
            LocalState::Placeholder => {
                if attr.dehydrated() {
                    return Ok(());
                }
                if !attr.reparse() {
                    let mut ph = win32_placeholder(&full, true)?;
                    ph.convert_to_placeholder(
                        ConvertOptions::default()
                            .mark_in_sync()
                            .dehydrate()
                            .blob(self.inner.blob(drive, fp.size, fp.mtime_ns)),
                        None,
                    )
                    .with_context(|| format!("freeing {path}"))?;
                    return Ok(());
                }
                // Only content the engine recorded as synced is dropped. The
                // check runs under an exclusive handle, so nothing can write
                // between the check and the dehydrate. Windows' own in-sync
                // mark is not the test: a rename clears it although the
                // content is unchanged, and freeing then failed for good
                // (bug 3 of the alpha.1 trial).
                // Explicitly online-only, as Explorer's "Free up space" sets it:
                // with no pin state of its own, a file in a folder kept on this
                // device inherits the folder's and Windows downloads it again
                // (item 15).
                self.inner.set_pin(&full, PinState::Unpinned)?;
                let mut ph = win32_placeholder(&full, true).with_context(|| format!("freeing {path}"))?;
                let now = std::fs::symlink_metadata(&full).map(|m| paths::fingerprint(&m)).ok();
                let recorded = self
                    .inner
                    .db
                    .item(drive.id, path)?
                    .filter(|i| i.synced.is_some())
                    .and_then(|i| i.local_base);
                if now.is_none() || now != recorded {
                    bail!("not freeing {path}: it has changes that are not uploaded yet");
                }
                // Say how large the file is now. Without it Windows keeps the
                // size the placeholder was made with, and bytes beyond that
                // size are not asked of Synclone when the file is opened
                // again: they read as zeros (F9 of the 5 Dec retest).
                let md = Metadata::file()
                    .size(fp.size.max(0) as u64)
                    .written(paths::file_time(fp.mtime_ns));
                ph.update(
                    UpdateOptions::default()
                        .metadata(md)
                        .blob(&self.inner.blob(drive, fp.size, fp.mtime_ns))
                        .mark_in_sync()
                        .dehydrate(),
                    None,
                )
                .with_context(|| format!("freeing {path}"))?;
                drop(ph);
                win::notify_shell(&full);
                Ok(())
            }
            LocalState::Downloaded => {
                // An ordinary download, not "Always keep on this device":
                // only the user pins (retest item 5). Opening a file the user
                // had freed makes it an ordinary download again. Downloads
                // still stay: Windows may not free them by itself (D-038).
                if attr.reparse() && attr.unpinned() {
                    self.inner.set_pin(&full, PinState::Unspecified)?;
                }
                // Mark in sync only if the file is still the version the
                // engine recorded (a write during an upload stays pending).
                let clean = self
                    .inner
                    .db
                    .item(drive.id, path)?
                    .map(|i| i.local_base == Some(fp) && i.synced.is_some())
                    .unwrap_or(false);
                let in_sync = attr.reparse()
                    && Placeholder::open(&full)
                        .ok()
                        .and_then(|p| p.info().ok().flatten())
                        .map(|i| i.is_in_sync())
                        .unwrap_or(false);
                if in_sync || (!clean && attr.reparse()) {
                    return Ok(());
                }
                tracing::debug!(
                    "set_state downloaded {path}: clean={clean} in_sync={in_sync} attr={:#x}",
                    attr.0
                );
                let inner = self.inner.clone();
                let (d, p) = (drive.clone(), path.clone());
                let attempt = move || mark_synced(&inner, &d, &p, &full, fp, clean, !attr.reparse());
                if let Err(e) = attempt() {
                    if !is_sharing_violation(&e) {
                        return Err(e);
                    }
                    tracing::debug!("{path} is busy, retrying: {e:#}");
                    // Still open in another program: try again shortly.
                    std::thread::spawn(move || {
                        for _ in 0..60 {
                            std::thread::sleep(std::time::Duration::from_secs(2));
                            match attempt() {
                                Err(e) if is_sharing_violation(&e) => continue,
                                Err(e) => {
                                    tracing::warn!("{e:#}");
                                    return;
                                }
                                Ok(()) => return,
                            }
                        }
                    });
                }
                Ok(())
            }
            LocalState::Trashed => Ok(()),
        }
    }

    fn is_open(&self, drive: &Drive, path: &RelPath) -> Result<bool> {
        win::is_open_for_writing(&self.path_of(drive, path))
    }

    fn local_status(&self, drive: &Drive, path: &RelPath) -> Result<LocalStatus> {
        let full = self.path_of(drive, path);
        Ok(match std::fs::symlink_metadata(&full) {
            Ok(m) if m.is_dir() => LocalStatus::Dir,
            Ok(m) => {
                let a = win::Attr(std::os::windows::fs::MetadataExt::file_attributes(&m));
                if a.dehydrated() {
                    LocalStatus::Placeholder
                } else {
                    LocalStatus::File(paths::fingerprint(&m))
                }
            }
            Err(_) => LocalStatus::Absent,
        })
    }

    fn content_path(&self, drive: &Drive, path: &RelPath) -> PathBuf {
        self.path_of(drive, path)
    }

    fn commit_download(
        &self,
        drive: &Drive,
        path: &RelPath,
        staged: &Path,
        meta: &ItemMeta,
        expected: LocalStatus,
    ) -> Result<LocalFingerprint> {
        let check = |what: &str| -> Result<()> {
            let now = self.local_status(drive, path)?;
            let ok = match (expected, now) {
                (LocalStatus::File(a), LocalStatus::File(b)) => a == b,
                // A placeholder that vanished meanwhile was deleted by the
                // user: the download must not bring it back.
                (LocalStatus::Placeholder, LocalStatus::Placeholder) => true,
                (LocalStatus::Absent, LocalStatus::Placeholder | LocalStatus::Absent) => true,
                _ => false,
            };
            if !ok {
                bail!("{path} changed locally {what} ({now:?}, expected {expected:?})");
            }
            Ok(())
        };
        check("")?;
        let size = std::fs::metadata(staged)?.len();
        let mtime = meta.mtime_ns.unwrap_or_else(|| db::now_ms() * 1_000_000);
        let t = paths::file_time(mtime);
        let md = Metadata::file().size(size).created(t).written(t).changed(t).accessed(t);
        let blob = self.inner.blob(drive, size as i64, mtime);
        let full = self.path_of(drive, path);
        let parent = path.parent().unwrap_or_default();
        self.inner.ensure_dir(drive, &parent)?;

        // An explicit "Always keep" survives a new version; nothing else
        // pins a download (retest item 5).
        let mut keep_pinned = win::attributes(&full).map(win::Attr::pinned).unwrap_or(false);
        // Step 1: a dehydrated placeholder describing the new version.
        match win::attributes(&full) {
            None => {
                self.inner.create_placeholder(
                    drive,
                    &self.path_of(drive, &parent),
                    &ItemMeta {
                        path: path.clone(),
                        is_dir: false,
                        size: size as i64,
                        mtime_ns: Some(mtime),
                    },
                )?;
            }
            Some(a) if a.dehydrated() => {
                let mut ph = win32_placeholder(&full, false)?;
                ph.update(UpdateOptions::default().metadata(md).blob(&blob).mark_in_sync(), None)?;
            }
            Some(a) => {
                // A downloaded copy (clean, or already saved as a conflict
                // copy by the engine) is replaced: drop its content.
                if a.pinned() || a.unpinned() {
                    self.inner.set_pin(&full, PinState::Unspecified)?;
                }
                keep_pinned = a.pinned();
                check("before replacing it")?;
                // Exclusive: fails, rather than dropping content, while any
                // other program has the file open.
                let mut ph = win32_placeholder(&full, true)?;
                let dropped = if !a.reparse() {
                    ph.convert_to_placeholder(ConvertOptions::default().mark_in_sync().dehydrate(), None)
                        .map(|_| ())
                } else {
                    ph.update(
                        UpdateOptions::default()
                            .metadata(md)
                            .blob(&blob)
                            .mark_in_sync()
                            .dehydrate(),
                        None,
                    )
                    .map(|_| ())
                };
                match dropped {
                    Ok(()) => {}
                    Err(e) if e.code() == ERROR_CLOUD_FILE_DEHYDRATION_DISALLOWED.to_hresult() => {
                        // An edited copy (the engine saved it as a conflict
                        // copy first): Windows will not drop edited content.
                        // Write the new version into the same file instead.
                        drop(ph);
                        let fp = self.replace_in_place(drive, path, &full, staged, mtime, expected)?;
                        if keep_pinned {
                            self.inner.set_pin(&full, PinState::Pinned)?;
                        }
                        win::notify_shell(&full);
                        return Ok(fp);
                    }
                    Err(e) => return Err(anyhow!(e).context(format!("replacing {path}"))),
                }
            }
        }

        // Step 2: fill it from the staged file (our FETCH_DATA callback
        // serves it), so Windows does the write.
        let key = paths::key(&full);
        self.inner
            .staged
            .lock()
            .unwrap()
            .insert(key.clone(), staged.to_path_buf());
        let r = Placeholder::open(&full).and_then(|mut ph| ph.hydrate(..));
        self.inner.staged.lock().unwrap().remove(&key);
        r.with_context(|| format!("writing the downloaded {path}"))?;
        if keep_pinned {
            self.inner.set_pin(&full, PinState::Pinned)?;
        }
        // The file is in sync again. Windows tells Explorer when it writes
        // content, which for an empty file it never does: a renamed empty
        // file kept its sync arrows until the folder was refreshed (N4 of
        // the 6 Dec retest, q1b.txt).
        win::notify_shell(&full);
        let m = std::fs::symlink_metadata(&full)?;
        Ok(paths::fingerprint(&m))
    }

    fn rename_local(&self, drive: &Drive, from: &RelPath, to: &RelPath) -> Result<()> {
        let (src, dst) = (self.path_of(drive, from), self.path_of(drive, to));
        if std::fs::symlink_metadata(&src).is_err() {
            bail!("{from} does not exist locally");
        }
        if std::fs::symlink_metadata(&dst).is_ok() && paths::key(&src) != paths::key(&dst) {
            bail!("{to} already exists locally; not overwriting it");
        }
        self.inner.ensure_dir(drive, &to.parent().unwrap_or_default())?;
        win::move_no_replace(&src, &dst)
    }

    fn copy_local(&self, drive: &Drive, from: &RelPath, to: &RelPath) -> Result<()> {
        let dst = self.path_of(drive, to);
        self.inner.ensure_dir(drive, &to.parent().unwrap_or_default())?;
        if dst.exists() {
            bail!("{to} already exists locally");
        }
        std::fs::copy(self.path_of(drive, from), dst)?;
        Ok(())
    }

    fn create_dir(&self, drive: &Drive, path: &RelPath) -> Result<()> {
        self.inner.ensure_dir(drive, &path.parent().unwrap_or_default())?;
        std::fs::create_dir_all(self.path_of(drive, path))?;
        Ok(())
    }

    fn scan(&self, drive: &Drive) -> Result<Vec<LocalEntry>> {
        // Enumerating from this process never makes Windows fill a folder
        // (spike, D-021): only what is on disk is listed.
        fn walk(p: &WindowsProvider, d: &Drive, dir: &Path, rel: &RelPath, out: &mut Vec<LocalEntry>) {
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let rp = rel.join(&name);
                let st = p.local_status(d, &rp).unwrap_or(LocalStatus::Absent);
                out.push(LocalEntry {
                    path: rp.clone(),
                    status: st,
                });
                if st == LocalStatus::Dir {
                    walk(p, d, &e.path(), &rp, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(
            self,
            drive,
            &self.path_of(drive, &RelPath::root()),
            &RelPath::root(),
            &mut out,
        );
        Ok(out)
    }

    fn is_populated(&self, drive: &Drive, dir: &RelPath) -> bool {
        self.inner.is_populated_path(&self.path_of(drive, dir))
    }

    fn name_rules(&self) -> NameRules {
        NameRules::WINDOWS
    }

    fn take_events(&self) -> Option<UnboundedReceiver<ProviderEvent>> {
        self.rx.lock().unwrap().take()
    }

    fn refresh_in_sync(&self, drive: &Drive, path: &RelPath) -> Result<()> {
        let full = self.path_of(drive, path);
        let Ok(meta) = std::fs::symlink_metadata(&full) else {
            return Ok(());
        };
        if meta.is_dir() {
            return Ok(());
        }
        let attr = win::Attr(std::os::windows::fs::MetadataExt::file_attributes(&meta));
        if !attr.reparse() {
            // An ordinary file, not a cloud file to Windows yet, which the
            // engine found in sync: a file renamed while its first upload
            // ran ends up so (the cloud file is renamed, this one never
            // went through an upload of its own) and kept its sync arrows
            // (found by CI on PR #18). Make it one, as after an upload;
            // that checks that it is still the version on record.
            return self.set_state(drive, path, LocalState::Downloaded);
        }
        if in_sync(&full) != Some(false) {
            // Already shown in sync.
            return Ok(());
        }
        if !attr.dehydrated() {
            // Content on disk: only the version the engine recorded counts.
            let fp = paths::fingerprint(&meta);
            let clean = self
                .inner
                .db
                .item(drive.id, path)?
                .map(|i| i.local_base == Some(fp) && i.synced.is_some())
                .unwrap_or(false);
            if !clean {
                return Ok(());
            }
        }
        let mut ph = win32_placeholder(&full, false)?;
        match ph.update(UpdateOptions::default().mark_in_sync(), None) {
            Ok(_) => {
                drop(ph);
                win::notify_shell(&full);
                Ok(())
            }
            // Busy in another program: the next look at it tries again.
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_SHARING_VIOLATION.to_hresult() => Ok(()),
            Err(e) => Err(anyhow!(e).context(format!("marking {path} as synced"))),
        }
    }

    fn mark_excluded(&self, drive: &Drive, path: &RelPath) -> Result<()> {
        self.inner.exclude_tree(&self.path_of(drive, path));
        Ok(())
    }

    fn mark_dir_synced(&self, drive: &Drive, path: &RelPath) -> Result<()> {
        let full = self.path_of(drive, path);
        if !full.is_dir() {
            return Ok(());
        }
        match in_sync(&full) {
            Some(true) => Ok(()),
            Some(false) => {
                let mut ph = win32_placeholder(&full, false)?;
                ph.update(UpdateOptions::default().mark_in_sync(), None)
                    .with_context(|| format!("marking the folder {path} as synced"))?;
                drop(ph);
                win::notify_shell(&full);
                Ok(())
            }
            None => {
                // A folder made here: an ordinary folder until now. Its
                // children are all on disk, so it is a full (not on-demand)
                // placeholder folder.
                let mut ph = win32_placeholder(&full, false)?;
                ph.convert_to_placeholder(
                    ConvertOptions::default()
                        .mark_in_sync()
                        .blob(self.inner.blob(drive, 0, 0)),
                    None,
                )
                .with_context(|| format!("marking the folder {path} as synced"))?;
                drop(ph);
                // A folder moved in carries the pin attribute it had.
                self.inner.settle_new_pin(&full)?;
                win::notify_shell(&full);
                Ok(())
            }
        }
    }

    fn open_folders(&self, drive: &Drive) -> Vec<RelPath> {
        let top = self.path_of(drive, &RelPath::root());
        crate::explorer::open_folders()
            .into_iter()
            .filter(|p| crate::recycle_bin::is_under(p, &top))
            .filter_map(|p| {
                let s = p.display().to_string();
                let rel = s
                    .get(top.display().to_string().len()..)?
                    .trim_start_matches('\\')
                    .replace('\\', "/");
                if rel.is_empty() {
                    Some(RelPath::root())
                } else {
                    RelPath::new(&rel)
                }
            })
            .collect()
    }

    fn find_deleted_copy(&self, d: &Drive, p: &RelPath, fp: &LocalFingerprint) -> Result<Option<DeletedCopy>> {
        let original = self.path_of(d, p);
        for e in crate::recycle_bin::find(&original)? {
            let Ok(m) = std::fs::metadata(&e.content) else { continue };
            if !m.is_file() {
                continue;
            }
            let here = paths::fingerprint(&m);
            // NTFS keeps 100 ns; the fingerprint on record came from NTFS too.
            if here.size == fp.size && paths::ntfs_ns(here.mtime_ns) == paths::ntfs_ns(fp.mtime_ns) {
                return Ok(Some(DeletedCopy {
                    content: e.content,
                    record: Some(e.info),
                }));
            }
        }
        Ok(None)
    }

    fn take_deleted_copy(&self, copy: &DeletedCopy, to: &Path) -> Result<()> {
        let e = crate::recycle_bin::BinEntry {
            original: PathBuf::new(),
            size: 0,
            deleted: 0,
            info: copy
                .record
                .clone()
                .ok_or_else(|| anyhow!("no Windows Recycle Bin record"))?,
            content: copy.content.clone(),
        };
        crate::recycle_bin::take(&e, to)
    }
}

/// The setting listing files over 1 MiB being downloaded at Windows'
/// request; smaller files are handed over in one piece, so they are never
/// part here. Read at start: what a crash left partway is dropped.
const PARTIAL_KEY: &str = "windows.downloads_under_way";

pub(crate) fn partial_list(inner: &Inner) -> Vec<PathBuf> {
    inner
        .db
        .setting(PARTIAL_KEY)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str::<Vec<PathBuf>>(&v).ok())
        .unwrap_or_default()
}

/// Add `path` to the list (`true`) or take it off.
pub(crate) fn partial_record(inner: &Inner, path: &Path, under_way: bool) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock().unwrap();
    let mut v = partial_list(inner);
    v.retain(|p| p != path);
    if under_way {
        v.push(path.to_path_buf());
    }
    let r = serde_json::to_string(&v)
        .map_err(anyhow::Error::from)
        .and_then(|s| inner.db.set_setting(PARTIAL_KEY, &s).map_err(anyhow::Error::from));
    if let Err(e) = r {
        tracing::warn!("recording the download of {}: {e:#}", path.display());
    }
}

/// After a download Windows asked for failed or was cancelled partway:
/// make `path` cloud-only again, dropping what was handed over (D-067).
/// The caller has put the file in `held`, so no download of it starts
/// meanwhile; this takes it off once the bytes are gone. Tried at once and
/// then every half second for ten minutes, in case Windows refuses while
/// the program that was reading still has the file open.
pub(crate) fn drop_partial(inner: SharedInner, path: PathBuf) {
    if inner.crashed.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let key = paths::key(&path);
        let until = std::time::Instant::now() + Duration::from_secs(600);
        loop {
            match drop_partial_once(&inner, &path) {
                Ok(true) => break,
                Ok(false) => {}
                Err(e) => tracing::debug!("not yet dropping the part of {} downloaded: {e:#}", path.display()),
            }
            if std::time::Instant::now() > until {
                // Still listed: tried again at the next start.
                tracing::warn!(
                    "part of {} stays downloaded: Windows refused to drop it for ten minutes",
                    path.display()
                );
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        partial_record(&inner, &path, false);
        inner.held.lock().unwrap().remove(&key);
    });
}

/// One try of [`drop_partial`]: `Ok(true)` when no part of the file is
/// left on this PC (dropped now, or there was none).
pub(crate) fn drop_partial_once(inner: &Inner, path: &Path) -> Result<bool> {
    let _ = inner;
    let Some(a) = win::attributes(path) else {
        return Ok(true);
    };
    // Whole: nothing partial. (Whether it is a placeholder at all is asked
    // below: with Synclone disconnected Windows does not show the reparse
    // attribute.)
    if !a.dehydrated() {
        return Ok(true);
    }
    // WRITE_DAC is enough to dehydrate and is not refused for sharing, so
    // this works while the program that was reading still has it open.
    let mut ph = placeholder_for_dehydrating(path)?;
    let Some(info) = ph.info()? else {
        return Ok(true);
    };
    let on_disk = info.on_disk_data_size();
    if on_disk == 0 {
        return Ok(true);
    }
    ph.update(UpdateOptions::default().dehydrate(), None)
        .with_context(|| format!("dropping the part of {} downloaded", path.display()))?;
    tracing::info!(
        "{}: the download ended partway; the {on_disk} bytes downloaded were dropped, it is online-only again",
        path.display()
    );
    drop(ph);
    win::notify_shell(path);
    Ok(true)
}

fn placeholder_for_dehydrating(path: &Path) -> Result<Placeholder> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL};
    const WRITE_DAC: u32 = 0x0004_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    let f = std::fs::OpenOptions::new()
        .access_mode(WRITE_DAC | FILE_READ_ATTRIBUTES)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    Ok(Placeholder::from(f))
}

/// A Win32 handle for placeholder calls (D-021). `CfConvertToPlaceholder`
/// and metadata updates reject the opaque handles `CfOpenFileWithOplock`
/// returns, so:
/// - `exclusive`: read/write with no sharing, for anything that drops the
///   content; it fails while any other program has the file open;
/// - otherwise attribute-only, for identity, metadata and in-sync changes;
///   it never hydrates and never conflicts with other programs.
fn win32_placeholder(path: &Path, exclusive: bool) -> Result<Placeholder> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL};
    let mut o = std::fs::OpenOptions::new();
    if exclusive {
        o.read(true).write(true).share_mode(0);
    } else {
        o.access_mode(0).share_mode(7);
    }
    let f = o
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_NO_RECALL.0)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    Ok(Placeholder::from(f))
}

fn is_sharing_violation(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<windows::core::Error>()
            .map(|w| w.code() == windows::Win32::Foundation::ERROR_SHARING_VIOLATION.to_hresult())
            .unwrap_or(false)
            || c.downcast_ref::<std::io::Error>()
                .and_then(|io| io.raw_os_error())
                .map(|c| c == windows::Win32::Foundation::ERROR_SHARING_VIOLATION.0 as i32)
                .unwrap_or(false)
    })
}

/// Make the file a placeholder (if it is not yet) that Windows shows as in
/// sync, and pin it, if it still is the version `fp` the engine recorded.
fn mark_synced(
    inner: &Inner,
    d: &Drive,
    path: &RelPath,
    full: &Path,
    fp: LocalFingerprint,
    clean: bool,
    convert: bool,
) -> Result<()> {
    let now = std::fs::symlink_metadata(full).map(|m| paths::fingerprint(&m)).ok();
    if now != Some(fp) {
        tracing::debug!("{path} changed before it could be marked synced ({now:?} vs {fp:?})");
        return Ok(()); // Changed meanwhile: the engine will see it.
    }
    let blob = inner.blob(d, fp.size, fp.mtime_ns);
    let mut ph = win32_placeholder(full, false)?;
    if convert {
        let mut opts = ConvertOptions::default().blob(blob);
        if clean {
            opts = opts.mark_in_sync();
        }
        ph.convert_to_placeholder(opts, None)
            .with_context(|| format!("marking {path} as synced"))?;
        drop(ph);
        inner.settle_new_pin(full)?;
        tracing::debug!("{path} converted: {:?}", win::attributes(full));
    } else {
        ph.update(UpdateOptions::default().blob(&blob).mark_in_sync(), None)
            .with_context(|| format!("marking {path} as synced"))?;
        drop(ph);
    }
    win::notify_shell(full);
    Ok(())
}

/// Rule 1 for a dehydrated placeholder: new size and time from the cloud.
fn update_dehydrated(inner: &Inner, d: &Drive, path: &Path, it: &ItemMeta) -> Result<()> {
    let m = std::fs::symlink_metadata(path)?;
    let fp = paths::fingerprint(&m);
    let mtime = it.mtime_ns.unwrap_or(fp.mtime_ns);
    if fp.size == it.size.max(0) && fp.mtime_ns == paths::ntfs_ns(mtime) {
        return Ok(());
    }
    let t = paths::file_time(mtime);
    let md = Metadata::file()
        .size(it.size.max(0) as u64)
        .created(t)
        .written(t)
        .changed(t)
        .accessed(t);
    let blob = inner.blob(d, it.size, mtime);
    let mut ph = win32_placeholder(path, false)?;
    ph.update(UpdateOptions::default().metadata(md).blob(&blob).mark_in_sync(), None)
        .with_context(|| format!("updating the placeholder for {}", it.path))?;
    Ok(())
}

/// Whether Windows considers `path` (file or folder) in sync: what decides
/// between Explorer's green tick or cloud and its sync arrows. `None` for
/// something that is not a placeholder.
pub fn in_sync(path: &Path) -> Option<bool> {
    let ph = win32_placeholder(path, false).ok()?;
    ph.info().ok().flatten().map(|i| i.is_in_sync())
}

/// Shared with the callbacks.
pub(crate) type SharedInner = Arc<Inner>;
