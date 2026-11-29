//! The daemon's background polling: full polls of each drive, and the
//! frequent checks of open and recently used folders (D-031). Kept apart
//! from the daemon so tests can run them against the mock.
//!
//! The two run in separate loops, and each drive's full poll in a task of
//! its own. They used to share one loop, one drive after another, so one
//! long full poll (a whole cloud with many folders) held up the open
//! folders of every drive until it finished (bug 7 of the alpha.1 trial,
//! D-037). A drive's open folders are skipped only while that same drive
//! is being fully polled, since both write its index.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use synclone_core::*;
use tokio::sync::Notify;

/// Drives whose full poll is running.
pub type Polling = Arc<Mutex<HashSet<DriveId>>>;

/// Start a full poll of every drive that is due and not polling already.
pub async fn poll_loop(engine: Arc<Engine>, wake: Arc<Notify>, polling: Polling) {
    loop {
        if let Ok(drives) = engine.drives() {
            for d in drives {
                if d.state != DriveState::Connected || d.paused {
                    continue;
                }
                let last = engine.db.last_poll(d.id).ok().flatten().unwrap_or(0);
                if engine.now() - last < d.poll_interval_secs * 1000 {
                    continue;
                }
                if !polling.lock().unwrap().insert(d.id) {
                    continue;
                }
                let (engine, wake, polling) = (engine.clone(), wake.clone(), polling.clone());
                tokio::spawn(async move {
                    match engine.poll_drive(d.id).await {
                        Ok(r) if r.changes() > 0 => wake.notify_one(),
                        Ok(_) => {}
                        Err(e) => {
                            if synclone_core::engine::index::is_rate_limited(&e) {
                                engine.note_rate_limited(d.id);
                            }
                            tracing::warn!("checking {} for changes: {e:#}", d.display_name);
                            let _ = engine.db.set_last_poll(d.id, engine.now());
                        }
                    }
                    polling.lock().unwrap().remove(&d.id);
                });
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Open and recently used folders, every 20–30 s (D-031). `poll_hot`
/// returns at once when a drive is not due, so this ticks often.
pub async fn hot_loop(engine: Arc<Engine>, wake: Arc<Notify>, polling: Polling) {
    loop {
        if let Ok(drives) = engine.drives() {
            for d in drives {
                if d.state != DriveState::Connected || d.paused || polling.lock().unwrap().contains(&d.id) {
                    continue;
                }
                match engine.poll_hot(d.id).await {
                    Ok(r) if r.polled.changes() > 0 || r.full_poll_requested => wake.notify_one(),
                    Ok(_) => {}
                    Err(e) => tracing::warn!("checking open folders of {}: {e:#}", d.display_name),
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}
