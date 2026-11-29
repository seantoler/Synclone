//! The daemon's polling loops against the mock (bug 7 of the alpha.1
//! trial): one slow full poll must not hold up open folders elsewhere.

use std::sync::Arc;
use std::time::{Duration, Instant};

use synclone_core::db::Db;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::{MockRclone, RcloneApi};
use tokio::sync::Notify;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn open_folders_are_checked_while_a_long_full_poll_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    mock.add_remote("big");
    mock.add_remote("small");
    for i in 0..60 {
        mock.put("big:", &format!("f{i:02}/x.txt"), b"x");
    }
    mock.put("small:", "docs/a.txt", b"a");
    let stub = Arc::new(StubProvider::new(
        tmp.path().join("Synclone"),
        tmp.path().join("recycle"),
    ));
    let eng = Engine::new(
        Arc::new(Db::open(&tmp.path().join("state.db")).unwrap()),
        Arc::new(mock.clone()) as Arc<dyn RcloneApi>,
        stub.clone(),
        Arc::new(SystemClock),
        EngineSettings {
            hot_poll_secs: Some(1),
            ..Default::default()
        },
        tmp.path().join("state"),
    );
    let small = eng.connect_remote("small", Some("Small")).await.unwrap();
    let big = eng.connect_remote("big", Some("Big")).await.unwrap();
    eng.poll_drive(small.id).await.unwrap();
    eng.handle_event(ProviderEvent::FolderEnumerated {
        drive: small.id,
        path: RelPath::new("docs").unwrap(),
    })
    .unwrap();
    eng.run_until_idle(true, 20).await.unwrap();
    // The big drive: a full poll that takes about 6 s (61 listings).
    mock.set_list_latency("big:", 100);
    eng.request_full_poll(big.id).unwrap();
    eng.db.set_last_poll(small.id, eng.now()).unwrap();
    let (wake, polling) = (Arc::new(Notify::new()), synclone_daemon::loops::Polling::default());
    let full = tokio::spawn(synclone_daemon::loops::poll_loop(
        eng.clone(),
        wake.clone(),
        polling.clone(),
    ));
    let hot = tokio::spawn(synclone_daemon::loops::hot_loop(eng.clone(), wake, polling));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // Restored on the website, in the open folder of the other drive.
    mock.put("small:", "docs/restored.txt", b"back again");
    let t = Instant::now();
    let path = stub.path_of(&small, &RelPath::new("docs/restored.txt").unwrap());
    let shown = |p: &std::path::Path| {
        let mut s = p.as_os_str().to_owned();
        s.push(".sclstub");
        std::path::PathBuf::from(s).exists()
    };
    while !shown(&path) && t.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    full.abort();
    hot.abort();
    assert!(shown(&path), "never shown");
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "took {:?}: the open folder waited for the other drive's full poll",
        t.elapsed()
    );
}
