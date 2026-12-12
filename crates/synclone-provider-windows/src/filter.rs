//! Cloud Files callbacks: hydration, folder population, and the user's
//! deletes, renames and pin changes turned into engine events.
//!
//! Windows calls these on its own threads and blocks the program that
//! triggered them until they return, so they never wait on the engine for
//! long, and never on anything that could be waiting for them.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use cloud_filter::error::{CResult, CloudErrorKind};
use cloud_filter::filter::{info, ticket, Request, StateWatchEvent, SyncFilter};
use cloud_filter::placeholder_create_info::PlaceholderCreateInfo;
use cloud_filter::utility::WriteAt;
use synclone_core::provider::ProviderEvent;
use synclone_core::*;

use crate::paths::{self, Place};
use crate::provider::{PinMark, SharedInner};
use crate::requester::{reads_for_display, refusal, Requester};
use crate::verify::Hasher;
use crate::win;

/// Bytes per transfer to Windows (a multiple of 4 KiB, as CfExecute needs).
const CHUNK: usize = 1 << 20;

/// The one download of a file under way. With progressive hydration
/// Windows asks for a file's bytes a range at a time as a program reads
/// (the copy engine: 1 MiB per read), each request on its own thread. One
/// request downloads the whole file, from the start, checked at the end;
/// the others wait until it has handed over their bytes. Two downloads of
/// one file never write over each other, so the file is never part one
/// version, part another (D-067).
pub(crate) struct Stream {
    size: u64,
    /// (bytes handed to Windows, how it ended: `None` while under way).
    state: Mutex<(u64, Option<bool>)>,
    cv: Condvar,
}

impl Stream {
    fn new(size: u64) -> Self {
        Self {
            size,
            state: Mutex::new((0, None)),
            cv: Condvar::new(),
        }
    }

    fn advance(&self, done: u64) {
        self.state.lock().unwrap().0 = done;
        self.cv.notify_all();
    }

    fn end(&self, ok: bool) {
        self.state.lock().unwrap().1 = Some(ok);
        self.cv.notify_all();
    }

    fn handed(&self) -> u64 {
        self.state.lock().unwrap().0
    }

    fn ended(&self) -> bool {
        self.state.lock().unwrap().1.is_some()
    }

    /// Wait until bytes up to `end` are handed over by the download.
    fn follow(&self, end: u64, cancel: &AtomicBool) -> Result<()> {
        let mut g = self.state.lock().unwrap();
        loop {
            match g.1 {
                Some(true) => return Ok(()),
                Some(false) => bail!("the download of the whole file failed"),
                None if g.0 >= end => return Ok(()),
                None => {}
            }
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            g = self.cv.wait_timeout(g, Duration::from_millis(250)).unwrap().0;
        }
    }
}

/// What a download is checked against before its last bytes are handed to
/// Windows (D-067). With progressive hydration a program reads the first
/// bytes while the rest is on its way; it can never read the whole file
/// until this has passed.
#[derive(Default)]
struct Check {
    /// The cloud's hash as Synclone recorded it: (hasher, expected, kind).
    hash: Option<(Hasher, String, String)>,
    /// A last look at the cloud's file, where no hash can be made.
    look: Option<Box<dyn FnOnce() -> Result<()>>>,
}

impl Check {
    fn feed(&mut self, b: &[u8]) {
        if let Some((h, _, _)) = &mut self.hash {
            h.update(b);
        }
    }

    fn verify(&mut self) -> Result<()> {
        if let Some((h, want, kind)) = self.hash.take() {
            let got = h.hex();
            if !got.eq_ignore_ascii_case(&want) {
                bail!("the content changed in the cloud while downloading ({kind} {got}, {want} expected)");
            }
        }
        if let Some(look) = self.look.take() {
            look()?;
        }
        Ok(())
    }
}

pub(crate) struct Filter {
    pub inner: SharedInner,
}

impl Filter {
    /// Serve the stream's `size` bytes into the placeholder from `next`, handing each
    /// 1 MiB to Windows as it comes (programs read it at once: progressive
    /// hydration, D-067) except the last: that waits until all `size` bytes
    /// are here and `check` has passed, so no program ever reads the whole
    /// of a file that is short, long or not the cloud's content.
    fn transfer(
        &self,
        ticket: &ticket::FetchData,
        cancel: &AtomicBool,
        recorded: Option<&synclone_core::engine::progress::TransferHandle>,
        stream: &Stream,
        mut next: impl FnMut() -> Result<Option<Vec<u8>>>,
        mut check: Check,
    ) -> Result<()> {
        let size = stream.size;
        let mut buf: Vec<u8> = Vec::with_capacity(CHUNK * 2);
        let mut done: u64 = 0;
        let mut got: u64 = 0;
        let mut eof = false;
        let hand = |buf: &mut Vec<u8>, n: usize, done: &mut u64| -> Result<()> {
            ticket
                .write_at(&buf[..n], *done)
                .map_err(|e| anyhow!("handing data to Windows: {e}"))?;
            *done += n as u64;
            buf.drain(..n);
            // Explorer's progress bar; also keeps the request alive.
            if ticket.report_progress(size, *done).is_ok() {
                self.inner.progress_reports.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(t) = recorded {
                t.update(*done, size);
            }
            stream.advance(*done);
            Ok(())
        };
        while !eof {
            match next()? {
                Some(b) => {
                    got += b.len() as u64;
                    if got > size {
                        bail!("the cloud sent more than the expected {size} bytes");
                    }
                    check.feed(&b);
                    buf.extend_from_slice(&b);
                }
                None => eof = true,
            }
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            // Strictly more than a chunk: something always stays back.
            while buf.len() > CHUNK {
                hand(&mut buf, CHUNK, &mut done)?;
            }
        }
        if got != size {
            bail!("got {got} of {size} bytes");
        }
        check.verify()?;
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let n = buf.len();
        if n > 0 {
            hand(&mut buf, n, &mut done)?;
        }
        Ok(())
    }

    /// What `rel`'s content must match: the cloud's hash as recorded, made
    /// from the bytes as they pass (Google: sha1 or md5; OneDrive:
    /// quickxor). Where the drive has none (Drime, OneDrive for Business):
    /// the SHA-256 of the content last synced, if the cloud has not changed
    /// since; failing that, one more look at the cloud's file, whose size
    /// and time must still be those recorded.
    fn check_for(&self, d: &Drive, rel: &RelPath, size: u64) -> Check {
        let item = self.inner.db.item(d.id, rel).ok().flatten();
        let remote = item.as_ref().and_then(|i| i.remote.clone());
        if let Some((kind, want)) = d.hash_type.clone().zip(remote.as_ref().and_then(|r| r.hash.clone())) {
            if let Some(h) = Hasher::new(&kind) {
                return Check {
                    hash: Some((h, want, kind)),
                    look: None,
                };
            }
        }
        if let Some(sum) = item
            .as_ref()
            .filter(|i| i.synced.is_some() && i.synced == i.remote)
            .and_then(|i| i.synced_sum.clone())
        {
            return Check {
                hash: Some((Hasher::new("sha256").expect("sha256"), sum, "SHA-256".into())),
                look: None,
            };
        }
        let Some(recorded) = remote else {
            return Check::default();
        };
        let (inner, d, rel) = (self.inner.clone(), d.clone(), rel.clone());
        Check {
            hash: None,
            look: Some(Box::new(move || {
                use synclone_rclone::RcloneApi as _;
                let now = inner
                    .rt
                    .block_on(
                        inner
                            .rc
                            .stat(&d.fs(), &d.remote_path(&rel), &synclone_rclone::ListOpts::default()),
                    )
                    .map_err(|e| anyhow!("looking at {rel} in the cloud again: {e}"))?
                    .ok_or_else(|| anyhow!("{rel} is not found in the cloud any more"))?;
                let now = synclone_core::compare::remote_meta(&now, None);
                let times_differ = d.keeps_mod_times
                    && matches!((now.mtime_ns, recorded.mtime_ns),
                        (Some(a), Some(b)) if (a - b).abs() > d.time_tolerance_ns);
                if now.size != size as i64 || times_differ {
                    bail!(
                        "{rel} changed in the cloud while downloading ({} bytes, time {:?} now; {size} bytes, time {:?} recorded)",
                        now.size,
                        now.mtime_ns,
                        recorded.mtime_ns
                    );
                }
                Ok(())
            })),
        }
    }

    fn serve_staged(
        &self,
        ticket: &ticket::FetchData,
        staged: &Path,
        cancel: &AtomicBool,
        stream: &Stream,
    ) -> Result<()> {
        let mut f = std::fs::File::open(staged)?;
        let mut chunk = vec![0u8; CHUNK];
        // Synclone's own download: checked by the engine before staging.
        self.transfer(
            ticket,
            cancel,
            None,
            stream,
            move || {
                let n = f.read(&mut chunk)?;
                Ok((n > 0).then(|| chunk[..n].to_vec()))
            },
            Check::default(),
        )
    }

    fn serve_remote(
        &self,
        ticket: &ticket::FetchData,
        d: &Drive,
        rel: &RelPath,
        cancel: &AtomicBool,
        by: Option<String>,
        stream: &Stream,
    ) -> Result<()> {
        let size = stream.size;
        let inner = &self.inner;
        let path = d.remote_path(rel);
        // Never read above the drive's folder (D-034).
        synclone_core::scope::check(d, &path)?;
        let mut reader = inner
            .rt
            .block_on(inner.rc.open_read(&d.fs(), &path, 0))
            .map_err(|e| anyhow!("{e}"))?;
        if reader.total != size {
            // The cloud has another version: rule 1 updates the placeholder.
            inner.emit(ProviderEvent::LocalModified {
                drive: d.id,
                path: rel.clone(),
            });
            bail!(
                "{rel} changed in the cloud ({} bytes now, {size} expected); try again in a moment",
                reader.total
            );
        }
        let check = self.check_for(d, rel, size);
        let rt = inner.rt.clone();
        // Recorded for the tray and Recent activity (D-062); Synclone's own
        // downloads (staged) are recorded where the engine makes them.
        let recorded = inner.transfers.get().map(|t| {
            t.start(
                d.id,
                &d.display_name,
                rel,
                synclone_core::engine::progress::Direction::Download,
                size,
                by.clone(),
            )
        });
        let r = self.transfer(
            ticket,
            cancel,
            recorded.as_ref(),
            stream,
            move || {
                rt.block_on(reader.chunk())
                    .map(|c| c.map(|b| b.to_vec()))
                    .map_err(|e| anyhow!("{e}"))
            },
            check,
        );
        if r.as_ref()
            .is_err_and(|e| format!("{e:#}").contains("changed in the cloud"))
        {
            // Rule 1 looks at the cloud again and updates the placeholder.
            inner.emit(ProviderEvent::LocalModified {
                drive: d.id,
                path: rel.clone(),
            });
        }
        if let (Ok(()), Some(t)) = (&r, recorded) {
            t.finished();
        }
        r
    }

    /// After Windows filled a placeholder by itself, tell the engine once
    /// the file reads as hydrated.
    fn report_hydrated(&self, path: PathBuf, d: DriveId, rel: RelPath, by: Option<String>, explicit: bool) {
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(10);
            while win::is_dehydrated(&path) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(25));
            }
            if let Ok(m) = std::fs::symlink_metadata(&path) {
                let fp = paths::fingerprint(&m);
                inner.emit(ProviderEvent::Hydrated {
                    drive: d,
                    path: rel,
                    size: fp.size,
                    mtime_ns: fp.mtime_ns,
                    by,
                    explicit: Some(explicit),
                });
            }
        });
    }

    /// A drive folder may have gone: check after the OS has finished (a
    /// Recycle Bin delete is delete, undelete, delete) and report it.
    fn check_drive_folder_later(&self, path: PathBuf, d: DriveId) {
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if !path.exists() && !inner.is_unregistering(d) {
                inner.emit(ProviderEvent::DriveRootRemoved { drive: d });
            }
        });
    }

    fn children_infos(&self, d: &Drive, rel: &RelPath, dir: &Path) -> Vec<PlaceholderCreateInfo> {
        let kids = self.inner.db.children(d.id, rel).unwrap_or_default();
        kids.into_iter()
            .filter(|c| c.local_state != LocalState::Trashed && c.unsyncable.is_none())
            .filter(|c| !dir.join(c.path.name()).exists())
            .map(|c| self.inner.create_info(d, &c.meta()))
            .collect()
    }
}

/// Whether `p` is in a Recycle Bin (`<volume>\$Recycle.Bin\...`).
fn in_recycle_bin(p: &Path) -> bool {
    p.components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

/// Something that arrived from elsewhere is not in sync here until the
/// engine has uploaded or copied it (a moved file keeps the mark it had).
fn mark_not_in_sync(p: &Path) {
    let walk = |f: &Path| {
        if let Ok(mut ph) = cloud_filter::placeholder::Placeholder::open(f) {
            let _ = ph.mark_in_sync(false, None);
        }
    };
    walk(p);
    if p.is_dir() {
        let mut stack = vec![p.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let q = e.path();
                walk(&q);
                if q.is_dir() {
                    stack.push(q);
                }
            }
        }
    }
}

fn kind(e: &anyhow::Error) -> CloudErrorKind {
    let s = format!("{e:#}");
    if s.contains("cancelled") {
        CloudErrorKind::RequestCancelled
    } else if s.contains("changed in the cloud") {
        CloudErrorKind::NotInSync
    } else if s.contains("not found") || s.contains("404") {
        CloudErrorKind::Unsuccessful
    } else {
        CloudErrorKind::NetworkUnavailable
    }
}

impl SyncFilter for Filter {
    fn fetch_data(&self, req: Request, ticket: ticket::FetchData, info: info::FetchData) -> CResult<()> {
        let path = req.path();
        let size = req.file_size();
        let key = paths::key(&path);
        let staged = self.inner.staged.lock().unwrap().get(&key).cloned();
        // Who asked (finding 7 of the 4 Dec retest). Synclone's own
        // downloads (staged) are its own; anyone else's request is logged,
        // and refused if it comes from a program reading in the background.
        let who = req.process().map(|p| Requester::from_process(&p));
        let mut by = who.as_ref().map(Requester::describe);
        let explicit = info.explicit_hydration();
        if staged.is_none() {
            let by_text = by.clone().unwrap_or_else(|| "an unknown program".into());
            if let Some(why) = who
                .as_ref()
                .filter(|w| w.pid != std::process::id())
                .and_then(|w| refusal(w, explicit, || crate::explorer::is_selected(&path)))
            {
                let range = info.required_file_range();
                tracing::info!(
                    "not downloading {} ({size} bytes): requested by {by_text}, {} (priority {}, {}bytes {}..{})",
                    path.display(),
                    why.reason(),
                    req.priority_hint(),
                    if explicit { "explicit, " } else { "" },
                    range.start,
                    range.end
                );
                if let Some((d, rel)) = self.inner.locate(&path) {
                    let how = if explicit { "" } else { " (not an explicit request)" };
                    self.inner.note_refused(&d, &rel, &why, &format!("{by_text}{how}"));
                }
                return Err(CloudErrorKind::AccessDenied);
            }
            // Explorer reading without asking for the whole file gets here
            // only for a file the person has selected (T4, D-047).
            if !explicit && who.as_ref().is_some_and(reads_for_display) {
                by = Some(format!("{by_text}, for the file selected in a File Explorer window"));
            }
        }
        // A failed download's bytes are still being dropped: nothing of
        // this file is served until they are (D-067).
        if self.inner.held.lock().unwrap().contains(&key) {
            tracing::debug!(
                "not serving {}: the part of it an earlier download left is being dropped",
                path.display()
            );
            return Err(CloudErrorKind::Unsuccessful);
        }
        let range = info.required_file_range();
        let cancel = Arc::new(AtomicBool::new(false));
        self.inner
            .cancels
            .lock()
            .unwrap()
            .entry(req.file_id())
            .or_default()
            .push((range.clone(), cancel.clone()));
        let (stream, lead) = {
            let mut m = self.inner.streams.lock().unwrap();
            match m.get(&key).filter(|s| s.size == size && !s.ended()) {
                Some(s) => (s.clone(), false),
                None => {
                    let s = Arc::new(Stream::new(size));
                    m.insert(key.clone(), s.clone());
                    (s, true)
                }
            }
        };
        if staged.is_none() {
            // How it was asked, for telling one kind of request from
            // another in the log (F3 of the 5 Dec retest): Windows' priority
            // for the read (0 to 15), whether a program asked for the whole
            // file by name (CfHydratePlaceholder), and the bytes wanted.
            let line = format!(
                "{} {} ({size} bytes): requested by {} (priority {}, {}bytes {}..{})",
                if lead {
                    "downloading"
                } else {
                    "waiting for the download of"
                },
                path.display(),
                by.as_deref().unwrap_or("an unknown program"),
                req.priority_hint(),
                if explicit { "explicit, " } else { "" },
                range.start,
                range.end
            );
            if lead {
                tracing::info!("{line}");
            } else {
                tracing::debug!("{line}");
            }
        }
        let located = self.inner.locate(&path);
        let r = if !lead {
            stream.follow(range.end, &cancel)
        } else {
            // Over one piece: listed until it ends, so a crash meanwhile
            // cannot leave part of it here (dropped at the next start).
            let listed = size > CHUNK as u64;
            if listed {
                crate::provider::partial_record(&self.inner, &path, true);
            }
            let r = match (&staged, &located) {
                (Some(s), _) => self.serve_staged(&ticket, s, &cancel, &stream),
                (None, Some((d, rel))) => self.serve_remote(&ticket, d, rel, &cancel, by.clone(), &stream),
                (None, None) => Err(anyhow!("{} is not in a connected cloud drive", path.display())),
            };
            let partway = r.is_err() && stream.handed() > 0;
            if partway {
                // Before anyone can start another download of it.
                self.inner.held.lock().unwrap().insert(key.clone());
            }
            stream.end(r.is_ok());
            {
                let mut m = self.inner.streams.lock().unwrap();
                if m.get(&key).is_some_and(|s| Arc::ptr_eq(s, &stream)) {
                    m.remove(&key);
                }
            }
            if partway {
                // What was handed over stays on disk under progressive
                // hydration: drop it, so the file is cloud-only again and
                // never part one version, part another (D-067).
                crate::provider::drop_partial(self.inner.clone(), path.clone());
            } else if listed {
                crate::provider::partial_record(&self.inner, &path, false);
            }
            r
        };
        {
            let mut c = self.inner.cancels.lock().unwrap();
            if let Some(v) = c.get_mut(&req.file_id()) {
                v.retain(|(_, f)| !Arc::ptr_eq(f, &cancel));
                if v.is_empty() {
                    c.remove(&req.file_id());
                }
            }
        }
        if !lead {
            // The download this request waited on reports for it.
            return r.map_err(|e| {
                tracing::debug!("a request for part of {} ended: {e:#}", path.display());
                kind(&e)
            });
        }
        match r {
            Ok(()) => {
                if let (None, Some((d, rel))) = (staged, located) {
                    self.report_hydrated(path, d.id, rel, by, explicit);
                }
                Ok(())
            }
            Err(e) => {
                tracing::warn!("could not download {}: {e:#}", path.display());
                Err(kind(&e))
            }
        }
    }

    /// Only the request whose bytes were cancelled stops; the download
    /// stops with it when that request was the one making it.
    fn cancel_fetch_data(&self, req: Request, info: info::CancelFetchData) {
        let r = info.file_range();
        if let Some(v) = self.inner.cancels.lock().unwrap().get(&req.file_id()) {
            for (want, f) in v {
                if want.start < r.end && r.start < want.end {
                    f.store(true, Ordering::Relaxed);
                }
            }
        }
    }

    fn fetch_placeholders(
        &self,
        req: Request,
        ticket: ticket::FetchPlaceholders,
        _info: info::FetchPlaceholders,
    ) -> CResult<()> {
        let inner = &self.inner;
        let path = req.path();
        match paths::place(&inner.root, &path) {
            Place::Root => {
                // The app folder: one folder per connected drive.
                let mut infos: Vec<PlaceholderCreateInfo> = inner
                    .db
                    .drives()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|d| d.state == DriveState::Connected && !inner.root.join(&d.display_name).exists())
                    .map(|d| {
                        let meta = ItemMeta {
                            path: RelPath::new(&d.display_name).unwrap_or_default(),
                            is_dir: true,
                            size: 0,
                            mtime_ns: Some(d.added_at * 1_000_000),
                        };
                        inner.create_info(&d, &meta)
                    })
                    .collect();
                if let Err(e) = ticket.pass_with_placeholders(&mut infos) {
                    tracing::warn!("listing the Synclone folder: {e}");
                }
                Ok(())
            }
            Place::TopLevel(_) | Place::Inside { .. } => {
                let Some((d, rel)) = inner.locate(&path) else {
                    return Ok(());
                };
                if inner.is_unregistering(d.id) {
                    return Ok(());
                }
                inner.emit(ProviderEvent::FolderEnumerated {
                    drive: d.id,
                    path: rel.clone(),
                });
                // Never indexed: wait for the engine to list it (§4.2). A
                // folder that just arrived from another drive also waits for
                // its cloud copy, or it would be shown empty for good.
                let until = Instant::now() + inner.list_wait;
                let copying = || {
                    inner
                        .db
                        .ops_for(d.id)
                        .map(|ops| ops.iter().any(|o| o.kind == "copyin" && rel.starts_with(&o.path)))
                        .unwrap_or(false)
                };
                while (inner.db.listed_at(d.id, &rel).ok().flatten().is_none() || copying()) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                }
                // Every name the folder shows now: those already there and
                // those handed to Windows here.
                let shown: HashSet<String> = inner
                    .db
                    .children(d.id, &rel)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|c| c.path.name().to_string())
                    .collect();
                let mut infos = self.children_infos(&d, &rel, &path);
                if let Err(e) = ticket.pass_with_placeholders(&mut infos) {
                    // Usually a name created meanwhile; the rest went in.
                    tracing::info!("listing {}: {e}", path.display());
                }
                // Anything the engine indexed while this ran: only names not
                // shown above. One shown and deleted since (within these
                // 300 ms) must not come back (found by the #31 layer 3 test
                // in CI: the delete never reached Synclone's Trash).
                let me = Filter { inner: inner.clone() };
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    for c in me.inner.db.children(d.id, &rel).unwrap_or_default() {
                        if c.local_state == LocalState::Trashed
                            || c.unsyncable.is_some()
                            || shown.contains(c.path.name())
                        {
                            continue;
                        }
                        if let Err(e) = me.inner.create_placeholder(&d, &path, &c.meta()) {
                            tracing::debug!("{e:#}");
                        }
                    }
                });
                Ok(())
            }
            Place::Outside => Ok(()),
        }
    }

    fn delete(&self, _req: Request, ticket: ticket::Delete, _info: info::Delete) -> CResult<()> {
        // Allowed locally; the engine puts synced items in the trash queue
        // and nothing is sent to the cloud (§4.6).
        ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)
    }

    fn deleted(&self, req: Request, _info: info::Deleted) {
        let path = req.path();
        match paths::place(&self.inner.root, &path) {
            Place::TopLevel(f) => {
                if let Some(d) = self.inner.drive_by_folder(&f) {
                    self.check_drive_folder_later(path, d.id);
                }
            }
            Place::Inside { .. } => {
                if let Some((d, rel)) = self.inner.locate(&path) {
                    if !self.inner.is_unregistering(d.id) {
                        self.inner.emit(ProviderEvent::LocalDeleted { drive: d.id, path: rel });
                    }
                }
            }
            _ => {}
        }
    }

    fn rename(&self, req: Request, ticket: ticket::Rename, info: info::Rename) -> CResult<()> {
        let inner = &self.inner;
        let src = req.path();
        let dst = info.target_path();
        let ok = match (paths::place(&inner.root, &src), paths::place(&inner.root, &dst)) {
            (Place::TopLevel(f), Place::TopLevel(g)) => match inner.drive_by_folder(&f) {
                // Renaming a drive folder renames the drive (§3.1); the new
                // name must be usable and not another drive's.
                Some(d) => {
                    synclone_core::engine::drives::sanitize_folder_name(&g) == g
                        && inner.drive_by_folder(&g).map(|o| o.id == d.id).unwrap_or(true)
                }
                None => true,
            },
            // Moving a drive folder out is like deleting it: a disconnect.
            (Place::TopLevel(_), Place::Outside) => true,
            (Place::TopLevel(f), _) => inner.drive_by_folder(&f).is_none(),
            // Leaving its drive is allowed for everything: moving out is
            // copying (item 13, D-037). Out of the Synclone folder, Windows
            // downloads the content first; into another drive, the engine
            // copies what was only in the cloud. (Refusing it was bug 6:
            // "The cloud operation is invalid".)
            _ => true,
        };
        if !ok {
            tracing::info!("refused moving {} to {}", src.display(), dst.display());
            return Err(CloudErrorKind::InvalidRequest);
        }
        ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)?;
        // Out of its drive, but not into another drive (the "renamed"
        // notification reports those) and not into the Recycle Bin (that is
        // a delete): the source drive keeps its cloud original. Windows sends
        // no "renamed" notification for a target outside the Synclone folder.
        if let Some((d, rel)) = inner.locate(&src) {
            let same_drive = inner.locate(&dst).map(|(o, _)| o.id == d.id).unwrap_or(false);
            let other_drive = inner.locate(&dst).map(|(o, _)| o.id != d.id).unwrap_or(false);
            if !rel.is_root() && !same_drive && !other_drive && !in_recycle_bin(&dst) {
                inner.emit(ProviderEvent::LocalMovedOut { drive: d.id, path: rel });
            }
        }
        Ok(())
    }

    fn renamed(&self, req: Request, info: info::Renamed) {
        let inner = &self.inner;
        let to = req.path();
        let from = info.source_path();
        match (paths::place(&inner.root, &from), paths::place(&inner.root, &to)) {
            (Place::TopLevel(f), Place::TopLevel(g)) => {
                if let Some(d) = inner.drive_by_folder(&f) {
                    inner.emit(ProviderEvent::DriveRootRenamed {
                        drive: d.id,
                        new_name: g,
                    });
                }
            }
            (Place::TopLevel(f), _) => {
                if let Some(d) = inner.drive_by_folder(&f) {
                    self.check_drive_folder_later(from, d.id);
                }
            }
            (Place::Inside { .. }, _) | (_, Place::Inside { .. }) => {
                let a = inner.locate(&from);
                let b = inner.locate(&to);
                match (a, b) {
                    (Some((da, ra)), Some((db, rb))) if da.id == db.id => inner.emit(ProviderEvent::LocalRenamed {
                        drive: da.id,
                        from: ra,
                        to: rb,
                    }),
                    // From one drive to another: a copy (item 13, D-037).
                    (Some((da, ra)), Some((db, rb))) => {
                        mark_not_in_sync(&to);
                        inner.emit(ProviderEvent::LocalMovedOut {
                            drive: da.id,
                            path: ra.clone(),
                        });
                        inner.emit(ProviderEvent::LocalMovedIn {
                            drive: db.id,
                            path: rb,
                            from_drive: da.id,
                            from: ra,
                        });
                    }
                    (Some(_), None) => {
                        // Reported by the rename callback already.
                    }
                    (None, Some((d, r))) => {
                        mark_not_in_sync(&to);
                        inner.emit(ProviderEvent::LocalCreated { drive: d.id, path: r });
                    }
                    (None, None) => {}
                }
            }
            _ => {}
        }
    }

    fn dehydrate(&self, req: Request, ticket: ticket::Dehydrate, info: info::Dehydrate) -> CResult<()> {
        // Downloads stay until the user frees them, pinned or not (D-038):
        // Windows' own reasons (Storage Sense: low space, not used lately,
        // an OS upgrade) are always refused, and another program's request
        // only for a file the user marked "Free up space".
        let path = req.path();
        let by_user = info.reason() == Some(info::DehydrationReason::UserManually);
        if by_user && win::attributes(&path).map(|a| a.unpinned()).unwrap_or(false) {
            ticket.pass().map_err(|_| CloudErrorKind::Unsuccessful)
        } else {
            Err(CloudErrorKind::DehydrationDisallowed)
        }
    }

    fn dehydrated(&self, req: Request, _info: info::Dehydrated) {
        if let Some((d, rel)) = self.inner.locate(&req.path()) {
            self.inner.emit(ProviderEvent::LocalModified { drive: d.id, path: rel });
        }
    }

    fn state_changed(&self, event: StateWatchEvent) {
        let inner = &self.inner;
        let paths = match event {
            StateWatchEvent::Changed(p) => p,
            StateWatchEvent::Stopped(e) => {
                tracing::error!("watching the Synclone folder stopped: {e}");
                return;
            }
        };
        for path in paths {
            match paths::place(&inner.root, &path) {
                Place::TopLevel(f) => match inner.drive_by_folder(&f) {
                    Some(d) => {
                        if !path.exists() {
                            self.check_drive_folder_later(path, d.id);
                        }
                    }
                    // Not a drive: no sync status for it (retest bug 3).
                    None => inner.check_stray_later(path),
                },
                Place::Inside { .. } => {
                    let Some((d, rel)) = inner.locate(&path) else {
                        inner.check_stray_later(path);
                        continue;
                    };
                    if inner.is_unregistering(d.id) {
                        continue;
                    }
                    let modified = ProviderEvent::LocalModified {
                        drive: d.id,
                        path: rel.clone(),
                    };
                    let Ok(meta) = std::fs::symlink_metadata(&path) else {
                        inner.emit(modified);
                        continue;
                    };
                    let a = win::Attr(std::os::windows::fs::MetadataExt::file_attributes(&meta));
                    let mark = PinMark::of(a);
                    let prev = inner
                        .pins
                        .lock()
                        .unwrap()
                        .insert(paths::key(&path), mark)
                        .unwrap_or_default();
                    let recursive = meta.is_dir();
                    let ev = match (prev == mark, mark) {
                        // "Always keep on this device" on a folder, or a file not here yet.
                        (false, PinMark::Pinned) if recursive || a.dehydrated() => Some(ProviderEvent::PinRequested {
                            drive: d.id,
                            path: rel,
                            recursive,
                        }),
                        // "Free up space".
                        (false, PinMark::Unpinned) => Some(ProviderEvent::FreeRequested {
                            drive: d.id,
                            path: rel,
                            recursive,
                        }),
                        _ => None,
                    };
                    inner.emit(ev.unwrap_or(modified));
                }
                _ => {}
            }
        }
    }
}
