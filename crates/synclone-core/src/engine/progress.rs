//! Files being uploaded or downloaded right now, with their bytes (D-062):
//! the data the tray's status line, Recent activity, `cfctl status` and
//! the service's `transfers` request show.
//!
//! The rules, each tested: progress never goes backwards, never passes
//! 100 %, reaches 100 % when the transfer succeeds, and the entry goes
//! when it fails or is cancelled. Updates are throttled at the source:
//! one every [`EVERY_MS`] per file at most (the last one always counts).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;

use super::Clock;
use crate::types::{DriveId, RelPath};

/// At most one progress update per file in this many milliseconds.
pub const EVERY_MS: i64 = 500;
/// A finished transfer stays listed this long, at 100 %, so a short one is
/// seen to finish rather than vanish.
pub const DONE_KEPT_MS: i64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferState {
    /// Bytes are moving (or about to).
    Running,
    /// All bytes are there.
    Done,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transfer {
    pub id: u64,
    pub drive_id: DriveId,
    pub drive: String,
    pub path: RelPath,
    /// The file's name, for one line of text.
    pub name: String,
    pub direction: Direction,
    pub done: u64,
    /// 0 while not known yet.
    pub total: u64,
    pub percent: u8,
    pub state: TransferState,
    pub started_at: i64,
    pub updated_at: i64,
    /// Who asked, for a download Windows asked for ("File Explorer").
    pub by: Option<String>,
}

fn percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        0
    } else {
        ((done.min(total) as u128 * 100) / total as u128) as u8
    }
}

/// Every transfer in progress, kept by the engine and shared with the
/// provider (downloads Windows asks for are served there).
pub struct Transfers {
    clock: Arc<dyn Clock>,
    seq: AtomicU64,
    map: Mutex<BTreeMap<u64, Transfer>>,
    /// Updates taken, for the tests of the throttle.
    taken: AtomicU64,
}

impl std::fmt::Debug for Transfers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfers").field("map", &self.map).finish()
    }
}

impl Transfers {
    pub fn new(clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Transfers {
            clock,
            seq: AtomicU64::new(1),
            map: Mutex::new(BTreeMap::new()),
            taken: AtomicU64::new(0),
        })
    }

    /// A transfer starts. The returned handle updates it; dropped without
    /// [`TransferHandle::finished`], the transfer failed or was cancelled,
    /// and its entry goes.
    pub fn start(
        self: &Arc<Self>,
        drive_id: DriveId,
        drive: &str,
        path: &RelPath,
        direction: Direction,
        total: u64,
        by: Option<String>,
    ) -> TransferHandle {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let now = self.clock.now_ms();
        let name = path.as_str().rsplit('/').next().unwrap_or(path.as_str()).to_string();
        let t = Transfer {
            id,
            drive_id,
            drive: drive.to_string(),
            path: path.clone(),
            name,
            direction,
            done: 0,
            total,
            percent: 0,
            state: TransferState::Running,
            started_at: now,
            updated_at: now,
            by,
        };
        self.map.lock().unwrap().insert(id, t);
        TransferHandle {
            owner: self.clone(),
            id,
            finished: false,
        }
    }

    fn update(&self, id: u64, done: u64, total: u64) {
        let now = self.clock.now_ms();
        let mut map = self.map.lock().unwrap();
        let Some(t) = map.get_mut(&id) else { return };
        if t.state != TransferState::Running {
            return;
        }
        // The size, once known, only grows (a file still being written).
        let total = total.max(t.total);
        // Never backwards, never past the size; and 100 % only at the end
        // (a transfer can still fail after its last byte).
        let mut done = done.max(t.done);
        if total > 0 {
            done = done.min(total.saturating_sub(1).max(t.done));
        }
        let complete_now = total > 0 && done + 1 >= total;
        if now - t.updated_at < EVERY_MS && !complete_now && t.total == total {
            return;
        }
        t.total = total;
        t.done = done;
        t.percent = percent(done, total).min(99);
        t.updated_at = now;
        self.taken.fetch_add(1, Ordering::Relaxed);
    }

    fn finish(&self, id: u64, ok: bool) {
        let mut map = self.map.lock().unwrap();
        if ok {
            if let Some(t) = map.get_mut(&id) {
                if t.total == 0 {
                    t.total = t.done;
                }
                t.done = t.total;
                t.percent = 100;
                t.state = TransferState::Done;
                t.updated_at = self.clock.now_ms();
            }
        } else {
            map.remove(&id);
        }
    }

    /// Transfers in progress, then those finished in the last few seconds;
    /// oldest first.
    pub fn list(&self) -> Vec<Transfer> {
        let now = self.clock.now_ms();
        let mut map = self.map.lock().unwrap();
        map.retain(|_, t| t.state == TransferState::Running || now - t.updated_at < DONE_KEPT_MS);
        map.values().cloned().collect()
    }

    /// Progress updates taken so far (the throttle's tests).
    pub fn updates_taken(&self) -> u64 {
        self.taken.load(Ordering::Relaxed)
    }

    /// One line for the tray, such as "Uploading 2 files · Audiobook.m4b
    /// 42% of 3.9 GB"; `None` with nothing moving.
    pub fn summary(&self) -> Option<String> {
        summary_of(&self.list())
    }
}

/// See [`Transfers::summary`].
pub fn summary_of(list: &[Transfer]) -> Option<String> {
    let running: Vec<&Transfer> = list.iter().filter(|t| t.state == TransferState::Running).collect();
    if running.is_empty() {
        return None;
    }
    let up = running.iter().filter(|t| t.direction == Direction::Upload).count();
    let down = running.len() - up;
    let files = |n: usize| format!("{n} file{}", if n == 1 { "" } else { "s" });
    let head = match (up, down) {
        (u, 0) => format!("Uploading {}", files(u)),
        (0, d) => format!("Downloading {}", files(d)),
        (u, d) => format!("Uploading {}, downloading {}", files(u), files(d)),
    };
    // The biggest file says the most about how long it will take.
    let lead = running
        .iter()
        .max_by_key(|t| (t.total, std::cmp::Reverse(t.id)))
        .unwrap();
    let detail = if lead.total > 0 {
        format!("{} {}% of {}", lead.name, lead.percent, size_text(lead.total))
    } else {
        lead.name.clone()
    };
    Some(format!("{head} \u{b7} {detail}"))
}

/// Bytes as File Explorer shows them: "812 KB", "3.9 GB", 1024 bytes to
/// a KB, so the tray and Explorer's copy dialog give the same figure.
pub fn size_text(n: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} bytes");
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// One transfer in progress; see [`Transfers::start`].
pub struct TransferHandle {
    owner: Arc<Transfers>,
    id: u64,
    finished: bool,
}

impl TransferHandle {
    pub fn update(&self, done: u64, total: u64) {
        self.owner.update(self.id, done, total);
    }

    /// The transfer succeeded: 100 %.
    pub fn finished(mut self) {
        self.finished = true;
        self.owner.finish(self.id, true);
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

impl Drop for TransferHandle {
    fn drop(&mut self) {
        if !self.finished {
            self.owner.finish(self.id, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TestClock;

    fn setup() -> (Arc<TestClock>, Arc<Transfers>) {
        let c = Arc::new(TestClock::new(1_000_000));
        let t = Transfers::new(c.clone());
        (c, t)
    }

    fn one(t: &Transfers) -> Transfer {
        let l = t.list();
        assert_eq!(l.len(), 1, "{l:?}");
        l[0].clone()
    }

    fn p(s: &str) -> RelPath {
        RelPath::new(s).unwrap()
    }

    #[test]
    fn progress_never_goes_backwards_nor_past_100_and_reaches_100_on_success() {
        let (c, t) = setup();
        let h = t.start(1, "Drime", &p("a/Audiobook.m4b"), Direction::Upload, 1000, None);
        let mut last = 0;
        for (done, total) in [
            (100, 1000),
            (50, 1000),
            (700, 1000),
            (300, 1000),
            (5000, 1000),
            (1000, 1000),
            (0, 0),
        ] {
            c.advance(EVERY_MS);
            h.update(done, total);
            let x = one(&t);
            assert!(x.done >= last, "backwards: {} after {last}", x.done);
            assert!(x.percent <= 99, "100 % before the end: {x:?}");
            assert!(x.done <= x.total);
            last = x.done;
        }
        h.finished();
        let x = one(&t);
        assert_eq!(
            (x.percent, x.done, x.total, x.state),
            (100, 1000, 1000, TransferState::Done)
        );
        // And it goes a little later.
        c.advance(DONE_KEPT_MS);
        assert!(t.list().is_empty());
    }

    #[test]
    fn a_size_learned_on_the_way_is_used_and_never_shrinks() {
        let (c, t) = setup();
        let h = t.start(1, "Google Drive", &p("big.iso"), Direction::Download, 0, None);
        assert_eq!(one(&t).percent, 0);
        c.advance(EVERY_MS);
        h.update(512, 2048);
        assert_eq!(one(&t).percent, 25);
        c.advance(EVERY_MS);
        h.update(1024, 1000);
        let x = one(&t);
        assert_eq!((x.total, x.percent), (2048, 50));
        h.finished();
        assert_eq!(one(&t).percent, 100);
    }

    #[test]
    fn a_failed_or_cancelled_transfer_is_cleared() {
        let (c, t) = setup();
        let h = t.start(1, "OneDrive", &p("x.bin"), Direction::Download, 100, None);
        c.advance(EVERY_MS);
        h.update(40, 100);
        assert_eq!(one(&t).percent, 40);
        drop(h);
        assert!(t.list().is_empty());
        assert_eq!(t.summary(), None);
    }

    #[test]
    fn updates_are_throttled_but_the_last_one_counts() {
        let (c, t) = setup();
        let h = t.start(1, "Drime", &p("x.bin"), Direction::Upload, 1_000_000, None);
        for i in 1..=100u64 {
            c.advance(10);
            h.update(i * 1000, 1_000_000);
        }
        // A second of updates every 10 ms: two taken, not a hundred.
        assert!(t.updates_taken() <= 3, "{}", t.updates_taken());
        h.update(1_000_000, 1_000_000);
        assert_eq!(one(&t).percent, 99, "the last bytes are taken at once");
        h.finished();
        assert_eq!(one(&t).percent, 100);
    }

    #[test]
    fn the_tray_line() {
        let (c, t) = setup();
        assert_eq!(t.summary(), None);
        let a = t.start(
            1,
            "Drime",
            &p("Books/Audiobook.m4b"),
            Direction::Upload,
            4_187_593_113,
            None,
        );
        let _b = t.start(1, "Drime", &p("notes.txt"), Direction::Upload, 2_000, None);
        c.advance(EVERY_MS);
        a.update(1_758_789_108, 4_187_593_113);
        assert_eq!(
            t.summary().unwrap(),
            "Uploading 2 files \u{b7} Audiobook.m4b 42% of 3.9 GB"
        );
        let _d = t.start(2, "Google Drive", &p("x"), Direction::Download, 0, None);
        assert!(t
            .summary()
            .unwrap()
            .starts_with("Uploading 2 files, downloading 1 file \u{b7} Audiobook.m4b"));
    }

    #[test]
    fn sizes_as_file_explorer_shows_them() {
        assert_eq!(size_text(999), "999 bytes");
        assert_eq!(size_text(4 * 1024 * 1024 * 1024), "4.0 GB");
        assert_eq!(size_text(812 * 1024), "812 KB");
    }
}
