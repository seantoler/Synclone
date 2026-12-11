//! The service keeps answering while a large file is uploaded to a cloud
//! where the content decides (Drime's kind: no hash and no kept file
//! times), where Synclone reads the whole file for its SHA-256 (D-047).
//!
//! Round of 10 Dec, check 12 on Drime: once in five runs of a 4097 MB
//! file, the kit could not connect to the service for 5 s ("Synclone's
//! service does not answer"). The digest was computed on the service's
//! async runtime, so a worker read the whole file and answered nothing
//! else meanwhile; with no other worker free (a 4-processor machine busy
//! writing, scanning and uploading the same file), nothing accepted the
//! next connection. Here the runtime has one worker, as such a moment
//! leaves it, and the service runs as `Synclone --service` runs it: on
//! the main thread, with `block_on`. Another thread asks for `status`
//! through the real pipe (or socket) the whole time.
//!
//! The stub provider and real rclone, all in a temp folder; the user's
//! rclone config is never read.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use synclone_core::{ProviderEvent, RelPath};
use synclone_daemon::{Config, Daemon, ProviderKind};

fn config(base: &Path) -> Config {
    let mut c = Config::from_env();
    c.state_dir = base.join("state");
    c.sync_root = base.join("home").join("Synclone");
    c.socket = if cfg!(windows) {
        let tag = base.file_name().unwrap().to_string_lossy();
        format!(r"\\.\pipe\synclone-{tag}")
    } else {
        base.join("d.sock").display().to_string()
    };
    c.rclone_config = Some(base.join("rclone.conf"));
    c.rclone = Some(synclone_rclone::locate::find_rclone().expect("rclone: run scripts/fetch-rclone"));
    c.rclone_args = Vec::new();
    c.provider = ProviderKind::Stub;
    c.sync_root_account = "test-unused".into();
    c.settings.only_remotes = None;
    c.first_run = false;
    c
}

struct Tmp(std::path::PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let p = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("large-answers-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One `status` request through the service's own pipe or socket, as the
/// tray and the kit send it: a new connection each time. The time it took,
/// or `None` if the service was not reached in `limit`.
fn ask_status(socket: &str, limit: Duration) -> Option<Duration> {
    let t = Instant::now();
    #[cfg(windows)]
    let conn = loop {
        // While no instance of the pipe is waiting, opening it fails
        // (busy, or not there yet): try again until the limit, as
        // `Connect(5000)` does.
        match std::fs::OpenOptions::new().read(true).write(true).open(socket) {
            Ok(f) => break f,
            Err(_) if t.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    #[cfg(unix)]
    let conn = loop {
        match std::os::unix::net::UnixStream::connect(socket) {
            Ok(s) => break s,
            Err(_) if t.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    };
    let mut w = conn.try_clone().ok()?;
    w.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"status\",\"params\":{}}\n")
        .ok()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.contains("\"result\"") {
            return Some(t.elapsed());
        }
    }
}

/// Over half a second of SHA-256 on a fast PC, seconds on CI's runners and
/// on the test machine.
const SIZE: usize = 1 << 30;
/// What a person, or the tray, would take for a service that hangs is far
/// longer; a connection is normally accepted in milliseconds.
const SLOWEST: Duration = Duration::from_millis(250);

#[test]
fn the_service_answers_while_a_large_file_is_read_for_its_digest() {
    let tmp = Tmp::new("drime-kind");
    let base = tmp.0.clone();
    let cloud = base.join("cloud");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(
        base.join("rclone.conf"),
        format!("[drimelike]\ntype = alias\nremote = {}\n", cloud.display()),
    )
    .unwrap();
    let cfg = config(&base);
    let socket = cfg.socket.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let d = rt.block_on(Daemon::start(cfg)).unwrap();

    let slowest = Arc::new(Mutex::new((Duration::ZERO, 0usize, 0usize)));
    let done = Arc::new(AtomicBool::new(false));
    let sum_seen = Arc::new(AtomicBool::new(false));
    let controller = {
        let d = d.clone();
        let slowest = slowest.clone();
        let done = done.clone();
        let sum_seen = sum_seen.clone();
        let socket = socket.clone();
        std::thread::spawn(move || {
            // The service is up and the drive is there.
            let t = Instant::now();
            while ask_status(&socket, Duration::from_secs(1)).is_none() {
                assert!(t.elapsed() < Duration::from_secs(30), "the service never answered");
            }
            let drive = loop {
                if let Some(x) = d.engine.drives().unwrap().into_iter().next() {
                    break x;
                }
                assert!(t.elapsed() < Duration::from_secs(30), "no drive");
                std::thread::sleep(Duration::from_millis(100));
            };
            // Drime's kind: neither a hash nor kept file times, so the
            // content decides and its digest is kept at each sync.
            let mut dr = drive.clone();
            dr.hash_type = None;
            dr.keeps_mod_times = false;
            d.engine.db.update_drive(&dr).unwrap();
            assert!(matches!(
                d.engine.compare_method(&dr),
                synclone_core::compare::CompareMethod::ContentWhenInDoubt { .. }
            ));

            let p = RelPath::new("large.bin").unwrap();
            let file = d.folder(&dr).join("large.bin");
            {
                let mut f = std::io::BufWriter::new(std::fs::File::create(&file).unwrap());
                let block: Vec<u8> = (0..(1 << 20)).map(|i| (i * 7 % 251) as u8).collect();
                for _ in 0..(SIZE >> 20) {
                    f.write_all(&block).unwrap();
                }
            }
            d.engine
                .handle_event(ProviderEvent::LocalCreated {
                    drive: dr.id,
                    path: p.clone(),
                })
                .unwrap();
            // Asked again and again until the upload is recorded.
            let t = Instant::now();
            loop {
                let took = ask_status(&socket, Duration::from_secs(10));
                {
                    let mut s = slowest.lock().unwrap();
                    s.1 += 1;
                    match took {
                        Some(x) => s.0 = s.0.max(x),
                        None => {
                            s.2 += 1;
                            s.0 = s.0.max(Duration::from_secs(10));
                        }
                    }
                }
                let it = d.engine.db.item(dr.id, &p).unwrap();
                if let Some(it) = it.filter(|i| i.synced.is_some()) {
                    sum_seen.store(it.synced_sum.is_some(), Ordering::SeqCst);
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(300), "the upload never finished");
                std::thread::sleep(Duration::from_millis(50));
            }
            done.store(true, Ordering::SeqCst);
            d.shutdown();
        })
    };
    // As `Synclone --service`: the service on the main thread.
    let r = rt.block_on(d.clone().run());
    controller.join().unwrap();
    r.unwrap();
    assert!(done.load(Ordering::SeqCst));
    assert!(
        sum_seen.load(Ordering::SeqCst),
        "the file's digest was kept, so it was read whole during the upload"
    );
    assert_eq!(std::fs::metadata(cloud.join("large.bin")).unwrap().len() as usize, SIZE);
    let (worst, asked, unanswered) = *slowest.lock().unwrap();
    eprintln!("slowest answer {worst:?} of {asked} asked, {unanswered} not reached");
    assert!(
        unanswered == 0 && worst < SLOWEST,
        "while the file was read for its digest, the service took up to {worst:?} to answer \
         (asked {asked} times, not reached {unanswered} times)"
    );
}
