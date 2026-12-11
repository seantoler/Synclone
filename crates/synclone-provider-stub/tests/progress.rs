//! Progress of uploads and downloads (D-062), through the engine's real
//! steps: recorded with intermediate bytes, never backwards, 100 % at the
//! end; a failed transfer is cleared.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use synclone_core::engine::progress::{Direction, Transfer, TransferState};
use synclone_rclone::ErrorKind;

/// Advance the test clock and sample the transfers until `stop`.
fn watch(h: &H) -> (Arc<AtomicBool>, Arc<Mutex<Vec<Transfer>>>, tokio::task::JoinHandle<()>) {
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (s, v, eng, clock) = (stop.clone(), seen.clone(), h.eng.clone(), h.clock.clone());
    let task = tokio::spawn(async move {
        while !s.load(Ordering::Relaxed) {
            clock.advance(200);
            v.lock().unwrap().extend(eng.transfers.list());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // One more look once the work is over, before the clock moves on:
        // the last transfer may have finished after the last look above
        // (CI, all three systems).
        v.lock().unwrap().extend(eng.transfers.list());
    });
    (stop, seen, task)
}

fn check(seen: &[Transfer], dir: Direction, size: u64) {
    let mine: Vec<&Transfer> = seen.iter().filter(|t| t.direction == dir).collect();
    assert!(!mine.is_empty(), "never seen");
    let mut last = 0;
    for t in &mine {
        assert!(t.done >= last, "went backwards: {mine:?}");
        assert!(t.percent <= 100 && t.done <= t.total);
        if t.state == TransferState::Running {
            assert!(t.percent < 100, "100 % before the end: {t:?}");
        }
        last = t.done;
    }
    assert!(
        mine.iter().any(|t| t.state == TransferState::Running && t.percent > 0),
        "no bytes seen on the way: {mine:?}"
    );
    let end = mine.last().unwrap();
    assert_eq!(
        (end.state, end.percent, end.done, end.total),
        (TransferState::Done, 100, size, size)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_and_a_download_show_their_bytes_and_end_at_100() {
    let h = harness().await;
    h.mock.set_latency(200);
    let body = vec![7u8; 40_000];
    h.write_local("up/big.bin", &body);
    let (stop, seen, task) = watch(&h);
    h.sync().await;
    assert_eq!(h.remote("up/big.bin").unwrap().len(), body.len());
    h.put("down/other.bin", &vec![9u8; 80_000]);
    h.sync().await;
    h.open("down/other.bin").await;
    stop.store(true, Ordering::Relaxed);
    task.await.unwrap();
    let seen = seen.lock().unwrap().clone();
    check(&seen, Direction::Upload, 40_000);
    check(&seen, Direction::Download, 80_000);
    assert!(seen.iter().any(|t| t.name == "big.bin" && t.drive == h.d.display_name));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_upload_is_cleared() {
    let h = harness().await;
    h.mock.fail_next("operations/copyfile", ErrorKind::Network, 1);
    h.write_local("x.bin", &[1u8; 1000]);
    h.sync().await;
    // Failed, and cleared at once: nothing left running.
    assert!(
        h.eng.transfers.list().iter().all(|t| t.state == TransferState::Done),
        "{:?}",
        h.eng.transfers.list()
    );
}
