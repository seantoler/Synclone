//! End-to-end through `synclonectl` and a real daemon + rclone (layer 2):
//! - Phase 1 exit: `drive list/add/remove` on local and memory backends;
//! - Phase 3 exit: every user-facing action of PLAN.md §1.1 via the CLI;
//! - Phase 3 exit: kill the daemon mid-transfer, restart, everything resumes.
//!
//! "Local backend" here is an rclone `alias` remote pointing at a temp
//! folder (a bare `local` remote would expose the whole file system).

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

struct Env {
    tmp: tempfile::TempDir,
    socket: String,
    daemon: Option<Child>,
    extra_env: Vec<(String, String)>,
}

fn rclone() -> PathBuf {
    synclone_rclone::locate::find_rclone().expect("rclone not found: run scripts/fetch-rclone")
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("sc")
            .tempdir_in(std::env::temp_dir())
            .unwrap();
        std::fs::write(tmp.path().join("rclone.conf"), "").unwrap();
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        let socket = if cfg!(windows) {
            format!(
                r"\\.\pipe\synclone-test-{}",
                std::process::id() as u64 * 1000 + rand_suffix()
            )
        } else {
            tmp.path().join("d.sock").display().to_string()
        };
        Env {
            tmp,
            socket,
            daemon: None,
            extra_env: Vec::new(),
        }
    }

    fn path(&self, p: &str) -> PathBuf {
        self.tmp.path().join(p)
    }
    fn data(&self) -> PathBuf {
        self.path("data")
    }
    fn root(&self) -> PathBuf {
        self.path("root")
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_synclonectl"));
        c.env("SYNCLONE_STATE_DIR", self.path("state"))
            .env("SYNCLONE_ROOT", self.root())
            .env("SYNCLONE_SOCKET", &self.socket)
            // Data safety: never the user's real rclone config.
            .env("SYNCLONE_RCLONE_CONFIG", self.path("rclone.conf"))
            .env("RCLONE_CONFIG", self.path("rclone.conf"))
            .env("SYNCLONE_RCLONE", rclone())
            .env("SYNCLONE_DEBOUNCE_MS", "200")
            .env("SYNCLONE_SCAN_SECS", "1")
            // These tests check the stub provider's plain folders; the
            // Windows provider has its own suite (layer 3).
            .env("SYNCLONE_PROVIDER", "stub")
            .env("SYNCLONE_NO_BROWSER", "1");
        for (k, v) in &self.extra_env {
            c.env(k, v);
        }
        c
    }

    fn start(&mut self) {
        let child = self
            .cmd()
            .arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::from(std::fs::File::create(self.path("daemon.log")).unwrap()))
            .spawn()
            .unwrap();
        self.daemon = Some(child);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            if self.try_ctl(&["status"]).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!(
            "daemon did not start: {}",
            std::fs::read_to_string(self.path("daemon.log")).unwrap_or_default()
        );
    }

    fn try_ctl(&self, args: &[&str]) -> Result<Value, String> {
        // Never hang the test run: give each command two minutes.
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let out_path = self.path(&format!("ctl-{n}.out"));
        let err_path = self.path(&format!("ctl-{n}.err"));
        let mut child = self
            .cmd()
            .arg("--json")
            .args(args)
            .stdout(Stdio::from(std::fs::File::create(&out_path).unwrap()))
            .stderr(Stdio::from(std::fs::File::create(&err_path).unwrap()))
            .spawn()
            .unwrap();
        let t = Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if t.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                panic!(
                    "synclonectl {args:?} hung for 2 minutes; daemon log:\n{}",
                    std::fs::read_to_string(self.path("daemon.log")).unwrap_or_default()
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let status = child.wait().unwrap();
        let stdout = std::fs::read(&out_path).unwrap_or_default();
        let stderr = std::fs::read(&err_path).unwrap_or_default();
        if !status.success() {
            return Err(String::from_utf8_lossy(&stderr).to_string());
        }
        let s = String::from_utf8_lossy(&stdout);
        Ok(serde_json::from_str(&s).unwrap_or(Value::String(s.to_string())))
    }

    fn ctl(&self, args: &[&str]) -> Value {
        self.try_ctl(args)
            .unwrap_or_else(|e| panic!("synclonectl {args:?} failed: {e}"))
    }

    fn stop(&mut self) {
        let _ = self.try_ctl(&["shutdown"]);
        if let Some(mut c) = self.daemon.take() {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(15) {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// SIGKILL on Unix, TerminateProcess on Windows: no chance to clean up.
    fn kill(&mut self) {
        if let Some(mut c) = self.daemon.take() {
            c.kill().unwrap();
            c.wait().unwrap();
        }
    }

    fn add_local_drive(&self, name: &str) {
        let remote = format!("remote={}", self.data().display());
        let v = self.ctl(&["drive", "add", "alias", "--name", name, "--param", &remote]);
        assert_eq!(v["name"], name);
    }

    fn wait_for(&self, what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(60) {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        panic!(
            "timed out waiting for {what}\nops: {:?}\nactivity: {:?}\nlocal: {:?}\ndata: {:?}\nlog:\n{}",
            self.try_ctl(&["ops"]),
            self.try_ctl(&["activity", "--limit", "30"]),
            list_dir(&self.root()),
            list_dir(&self.data()),
            std::fs::read_to_string(self.path("daemon.log")).unwrap_or_default()
        );
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.stop();
    }
}

fn list_dir(p: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = e.path();
            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            out.push(format!("{} ({len})", path.strip_prefix(p).unwrap_or(&path).display()));
            if path.is_dir() {
                stack.push(path);
            }
        }
    }
    out
}

/// Unique per test within this process (tests run in parallel).
fn rand_suffix() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn write(p: &Path, data: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn version_flag() {
    let out = Command::new(env!("CARGO_BIN_EXE_synclonectl"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("synclonectl"));
}

#[test]
fn drive_list_add_remove_on_local_and_memory_backends() {
    let mut e = Env::new();
    e.start();
    assert_eq!(e.ctl(&["drive", "list"]), Value::Array(vec![]));
    let v = e.ctl(&["drive", "add", "memory", "--name", "Scratch"]);
    assert_eq!(v["name"], "Scratch");
    e.add_local_drive("Local Files");
    let list = e.ctl(&["drive", "list"]);
    assert_eq!(names(&list), vec!["Scratch", "Local Files"]);
    assert!(e.root().join("Scratch").is_dir());
    assert!(e.root().join("Local Files").is_dir());
    // Remotes are in the (test) rclone config, usable by the rclone CLI too.
    let conf = std::fs::read_to_string(e.path("rclone.conf")).unwrap();
    assert!(conf.contains("[scratch]") && conf.contains("[local-files]"), "{conf}");
    // Refuses options that would delete permanently.
    assert!(e
        .try_ctl(&[
            "drive",
            "add",
            "drime",
            "--param",
            "access_token=x",
            "--param",
            "hard_delete=true"
        ])
        .is_err());

    // Disconnect: the folder stays with what it holds, but no placeholders
    // (item 12, D-037); sign-in kept, data untouched.
    write(&e.data().join("keep.txt"), b"precious");
    e.ctl(&["drive", "remove", "Local Files"]);
    assert!(e.root().join("Local Files").is_dir());
    assert!(walk_names(&e.root().join("Local Files"))
        .iter()
        .all(|n| !n.ends_with(".sclstub")));
    assert_eq!(std::fs::read(e.data().join("keep.txt")).unwrap(), b"precious");
    let list = e.ctl(&["drive", "list"]);
    assert_eq!(list[1]["state"], "disconnected");
    assert!(std::fs::read_to_string(e.path("rclone.conf"))
        .unwrap()
        .contains("[local-files]"));
    // Reconnect in one step.
    e.ctl(&["drive", "connect", "local-files"]);
    assert_eq!(e.ctl(&["drive", "list"])[1]["state"], "connected");
    // Forget + sign out removes the rclone remote (still no data deleted).
    e.ctl(&["drive", "remove", "Scratch", "--sign-out"]);
    assert_eq!(names(&e.ctl(&["drive", "list"])), vec!["Local Files"]);
    assert!(!std::fs::read_to_string(e.path("rclone.conf"))
        .unwrap()
        .contains("[scratch]"));
    assert_eq!(std::fs::read(e.data().join("keep.txt")).unwrap(), b"precious");
}

#[test]
fn existing_rclone_remotes_appear_as_drives() {
    let e0 = Env::new();
    std::fs::write(
        e0.path("rclone.conf"),
        format!("[myremote]\ntype = alias\nremote = {}\n", e0.data().display()),
    )
    .unwrap();
    let mut e = e0;
    e.start();
    assert_eq!(names(&e.ctl(&["drive", "list"])), vec!["myremote"]);
    assert_eq!(e.ctl(&["drive", "list"])[0]["imported"], true);
}

#[test]
fn every_user_action_through_the_cli() {
    let mut e = Env::new();
    e.start();
    e.add_local_drive("Cloud");
    let d = e.data();
    let local = e.root().join("Cloud");
    write(&d.join("docs/report.txt"), b"v1");
    write(&d.join("music/album/track1.mp3"), b"aaaa");
    write(&d.join("music/album/track2.mp3"), b"bbbb");
    e.ctl(&["sync"]);

    // Placeholders: visible, no content.
    let ls = e.ctl(&["ls", "Cloud/docs"]);
    assert_eq!(ls[0]["name"], "report.txt");
    assert_eq!(ls[0]["state"], "placeholder");
    assert!(local.join("docs/report.txt.sclstub").exists());
    assert!(!local.join("docs/report.txt").exists());

    // Open to download; downloads stay.
    e.ctl(&["open", "Cloud/docs/report.txt"]);
    assert_eq!(std::fs::read(local.join("docs/report.txt")).unwrap(), b"v1");
    e.ctl(&["sync"]);
    assert!(local.join("docs/report.txt").exists());

    // Save a folder to the device (recursive), then remove it from the device.
    e.ctl(&["download", "Cloud/music"]);
    assert_eq!(std::fs::read(local.join("music/album/track2.mp3")).unwrap(), b"bbbb");
    e.ctl(&["free", "Cloud/music"]);
    assert!(!local.join("music/album/track1.mp3").exists());
    assert!(local.join("music/album/track1.mp3.sclstub").exists());
    assert_eq!(
        std::fs::read(d.join("music/album/track1.mp3")).unwrap(),
        b"aaaa",
        "cloud copy untouched"
    );

    // Auto upload: new, edited and moved files.
    write(&local.join("new/notes.txt"), b"hello");
    std::fs::write(local.join("docs/report.txt"), b"v2 edited locally").unwrap();
    e.wait_for("uploads", || {
        std::fs::read(d.join("new/notes.txt")).ok().as_deref() == Some(b"hello".as_slice())
            && std::fs::read(d.join("docs/report.txt")).ok().as_deref() == Some(b"v2 edited locally".as_slice())
    });

    // Auto download of a remote change to a downloaded file.
    std::thread::sleep(Duration::from_millis(1100));
    write(&d.join("docs/report.txt"), b"v3 from elsewhere");
    e.ctl(&["sync"]);
    assert_eq!(
        std::fs::read(local.join("docs/report.txt")).unwrap(),
        b"v3 from elsewhere"
    );

    // Conflict: both sides change.
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(local.join("docs/report.txt"), b"local v4").unwrap();
    write(&d.join("docs/report.txt"), b"remote v4!");
    e.ctl(&["sync"]);
    let c = e.ctl(&["conflicts"]);
    assert_eq!(c.as_array().unwrap().len(), 1, "{c}");
    assert_eq!(std::fs::read(local.join("docs/report.txt")).unwrap(), b"remote v4!");
    let copy = c[0]["conflict_copy_path"].as_str().unwrap();
    assert_eq!(std::fs::read(d.join(copy)).unwrap(), b"local v4");
    e.ctl(&["conflicts", "--resolve", &c[0]["id"].to_string()]);
    assert!(e.ctl(&["conflicts"]).as_array().unwrap().is_empty());

    // Queued delete: local delete does not touch the cloud.
    std::fs::remove_file(local.join("new/notes.txt")).unwrap();
    e.ctl(&["sync"]);
    let t = e.ctl(&["trash", "list"]);
    assert_eq!(t.as_array().unwrap().len(), 1);
    assert!(d.join("new/notes.txt").exists());
    // Restore.
    e.ctl(&["trash", "restore", &t[0]["id"].to_string()]);
    // It was downloaded when deleted, so it comes back downloaded (D-032):
    // a placeholder first, then the file itself.
    e.wait_for("restored download", || {
        std::fs::read(local.join("new/notes.txt")).ok().as_deref() == Some(b"hello".as_slice())
            && !local.join("new/notes.txt.sclstub").exists()
    });
    // Delete again and empty the trash (needs confirmation).
    std::fs::remove_file(local.join("new/notes.txt")).unwrap();
    e.ctl(&["sync"]);
    assert!(e.try_ctl(&["trash", "empty"]).is_err(), "needs --yes");
    assert!(d.join("new/notes.txt").exists());
    e.ctl(&["trash", "empty", "--yes"]);
    assert!(!d.join("new/notes.txt").exists(), "deleted from the cloud only now");

    // Pause / resume.
    e.ctl(&["pause"]);
    assert_eq!(e.ctl(&["drive", "list"])[0]["paused"], true);
    e.ctl(&["resume"]);

    // Status and activity.
    let s = e.ctl(&["status"]);
    assert_eq!(s["app"], "Synclone");
    assert!(!e.ctl(&["activity"]).as_array().unwrap().is_empty());

    // Unmount, not delete. What is on this computer stays in the folder
    // (item 12, D-037); cloud-only placeholders go.
    e.ctl(&["drive", "remove", "Cloud"]);
    assert!(local.exists(), "the folder stays");
    let stubs = walk_names(&local)
        .into_iter()
        .filter(|n| n.ends_with(".sclstub"))
        .count();
    assert_eq!(stubs, 0, "no placeholders left");
    assert_eq!(std::fs::read(d.join("music/album/track2.mp3")).unwrap(), b"bbbb");
    assert_eq!(std::fs::read(d.join("docs/report.txt")).unwrap(), b"remote v4!");
}

#[cfg(unix)]
#[test]
fn kill_and_restart_resumes_in_flight_operations() {
    let mut e = Env::new();
    // Slow transfers so the kill lands mid-upload.
    // --local-no-clone: on macOS rclone copies local to local with APFS
    // clonefile, which is instant and ignores the bandwidth limit.
    e.extra_env
        .push(("SYNCLONE_RCLONE_ARGS".into(), "--bwlimit 512k --local-no-clone".into()));
    e.start();
    e.add_local_drive("Cloud");
    e.ctl(&["sync"]);
    let local = e.root().join("Cloud");
    let mut files = Vec::new();
    for i in 0..3 {
        let data: Vec<u8> = (0..2_000_000u32)
            .map(|x| (x.wrapping_mul(31).wrapping_add(i)) as u8)
            .collect();
        write(&local.join(format!("big{i}.bin")), &data);
        files.push(data);
    }
    // Wait until an upload is running.
    e.wait_for("an upload in flight", || {
        e.try_ctl(&["ops"])
            .map(|v| {
                v.as_array()
                    .map(|a| a.iter().any(|o| o["state"] == "running"))
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    });
    // /proc and PR_SET_PDEATHSIG are Linux-only (macOS gap: PROGRESS.md).
    let check_orphans = cfg!(target_os = "linux");
    let pid_file_before = rclone_pids();
    assert!(
        !check_orphans || pid_file_before.iter().any(|p| is_our_rclone(*p, &e)),
        "found our rclone process"
    );
    let complete_before = (0..3)
        .filter(|i| std::fs::read(e.data().join(format!("big{i}.bin"))).ok().as_ref() == Some(&files[*i]))
        .count();
    assert!(complete_before < 3, "the kill must land before all uploads finished");
    e.kill();
    // rclone dies with the daemon (no orphan holding the port).
    std::thread::sleep(Duration::from_millis(500));
    let orphans: Vec<_> = rclone_pids()
        .into_iter()
        .filter(|p| pid_file_before.contains(p))
        .filter(|p| is_our_rclone(*p, &e))
        .collect();
    assert!(!check_orphans || orphans.is_empty(), "rclone left running: {orphans:?}");

    e.extra_env.clear();
    e.start();
    e.wait_for("all uploads after restart", || {
        (0..3).all(|i| std::fs::read(e.data().join(format!("big{i}.bin"))).ok().as_ref() == Some(&files[i]))
    });
    let ops = e.ctl(&["ops"]);
    e.wait_for("journal drained", || {
        e.ctl(&["ops"]).as_array().map(|a| a.is_empty()).unwrap_or(false)
    });
    let _ = ops;
}

/// The Windows counterpart: the daemon is killed outright (TerminateProcess)
/// mid-upload; the job object takes rclone with it (D-004); after a
/// restart every journaled upload completes.
#[cfg(windows)]
#[test]
fn kill_and_restart_resumes_in_flight_operations_windows() {
    let mut e = Env::new();
    e.extra_env
        .push(("SYNCLONE_RCLONE_ARGS".into(), "--bwlimit 512k".into()));
    e.start();
    e.add_local_drive("Cloud");
    e.ctl(&["sync"]);
    let local = e.root().join("Cloud");
    let mut files = Vec::new();
    for i in 0..3 {
        let data: Vec<u8> = (0..2_000_000u32)
            .map(|x| (x.wrapping_mul(31).wrapping_add(i)) as u8)
            .collect();
        write(&local.join(format!("big{i}.bin")), &data);
        files.push(data);
    }
    e.wait_for("an upload in flight", || {
        e.try_ctl(&["ops"])
            .map(|v| {
                v.as_array()
                    .map(|a| a.iter().any(|o| o["state"] == "running"))
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    });
    // "Running { pid: 1234, version: ... }"
    let st = e.ctl(&["status"]);
    let rc = st["rclone"].as_str().unwrap_or_default().to_string();
    let pid: u32 = rc
        .split("pid: ")
        .nth(1)
        .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no rclone pid in {rc:?}"));
    assert!(windows_process_alive(pid), "rclone {pid} is running");
    let complete_before = (0..3)
        .filter(|i| std::fs::read(e.data().join(format!("big{i}.bin"))).ok().as_ref() == Some(&files[*i]))
        .count();
    assert!(complete_before < 3, "the kill must land before all uploads finished");
    e.kill();
    let t = Instant::now();
    while windows_process_alive(pid) && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!windows_process_alive(pid), "rclone {pid} was left running");

    e.extra_env.clear();
    e.start();
    e.wait_for("all uploads after restart", || {
        (0..3).all(|i| std::fs::read(e.data().join(format!("big{i}.bin"))).ok().as_ref() == Some(&files[i]))
    });
    e.wait_for("journal drained", || {
        e.ctl(&["ops"]).as_array().map(|a| a.is_empty()).unwrap_or(false)
    });
}

#[cfg(windows)]
fn windows_process_alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

#[cfg(unix)]
fn rclone_pids() -> Vec<u32> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            if let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() {
                if let Ok(cmd) = std::fs::read_to_string(format!("/proc/{pid}/cmdline")) {
                    if cmd.contains("rcd") && cmd.contains("rclone") {
                        v.push(pid);
                    }
                }
            }
        }
    }
    v
}

#[cfg(unix)]
fn is_our_rclone(pid: u32, e: &Env) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/cmdline"))
        .map(|c| c.contains(&e.path("rclone.conf").display().to_string()))
        .unwrap_or(false)
}

/// Every file under `dir` that is not inside `except` (relative, `/`), with
/// its content: what a folder drive must never change (D-034).
fn outside(dir: &Path, except: &str) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
            if p.is_dir() {
                stack.push(p);
            } else if !(rel == except || rel.starts_with(&format!("{except}/"))) {
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

#[test]
fn one_folder_of_a_cloud_against_the_local_backend() {
    let mut e = Env::new();
    let d = e.data();
    write(&d.join("top.txt"), b"top");
    write(&d.join("Work/secret.txt"), b"secret");
    write(&d.join("Work/Projects/a.txt"), b"a");
    write(&d.join("Work/Projects/sub/deep/b.txt"), b"b");
    write(&d.join("Work/Projects2/lookalike.txt"), b"z");
    write(&d.join("Work/Other/o.txt"), b"o");
    write(&d.join("Workshop/w.txt"), b"w");
    let before = outside(&d, "Work/Projects");
    e.start();

    // Sign in and connect one folder, two levels down.
    let remote = format!("remote={}", d.display());
    let v = e.ctl(&["drive", "add", "alias", "--param", &remote, "--folder", "Work/Projects"]);
    assert_eq!(v["name"], "Projects", "the default name is the folder's");
    assert_eq!(v["location"], "alias:Work/Projects");
    // The same sign-in, another folder, in the rclone form.
    let v = e.ctl(&["drive", "connect", "alias:Work/Other"]);
    assert_eq!(v["name"], "Other");
    let conf = std::fs::read_to_string(e.path("rclone.conf")).unwrap();
    assert_eq!(conf.matches("type = alias").count(), 1, "one sign-in: {conf}");
    // Overlapping folders are refused with a plain reason.
    let err = e
        .try_ctl(&["drive", "connect", "alias", "--folder", "Work"])
        .unwrap_err();
    assert!(err.contains("already syncs the folder"), "{err}");
    let err = e.try_ctl(&["drive", "connect", "alias:Work/Projects/sub"]).unwrap_err();
    assert!(err.contains("this folder is inside that one"), "{err}");
    let err = e.try_ctl(&["drive", "connect", "alias:Nope"]).unwrap_err();
    assert!(err.contains("There is no folder"), "{err}");
    let f = e.ctl(&["drive", "folders", "alias:Work"]);
    assert_eq!(f["folders"], serde_json::json!(["Other", "Projects", "Projects2"]));

    // The folder is the drive's root: nothing above it shows up.
    e.ctl(&["sync"]);
    let local = e.root().join("Projects");
    assert!(local.join("a.txt.sclstub").exists(), "{:?}", list_dir(&local));
    let top: Vec<String> = std::fs::read_dir(&local)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        !top.iter().any(|n| n.contains("secret") || n.contains("top")),
        "{top:?}"
    );
    assert_eq!(names(&e.ctl(&["ls", "Projects/sub/deep"])), vec!["b.txt"]);
    e.ctl(&["open", "Projects/sub/deep/b.txt"]);
    assert_eq!(std::fs::read(local.join("sub/deep/b.txt")).unwrap(), b"b");

    // Uploads land inside the folder; deletes leave via the trash, inside it.
    write(&local.join("new/n.txt"), b"new");
    e.wait_for("upload into the folder", || d.join("Work/Projects/new/n.txt").exists());
    std::fs::remove_file(local.join("a.txt.sclstub")).unwrap();
    e.wait_for("trash entry", || {
        e.ctl(&["trash", "list"]).as_array().map(|a| a.len()) == Some(1)
    });
    e.ctl(&["trash", "empty", "--yes"]);
    assert!(!d.join("Work/Projects/a.txt").exists());
    assert_eq!(
        outside(&d, "Work/Projects"),
        before,
        "nothing outside the folder changed"
    );

    // The folder is renamed in the cloud: attention needed, nothing local removed.
    std::fs::rename(d.join("Work/Projects"), d.join("Work/Renamed")).unwrap();
    e.ctl(&["sync"]);
    let list = e.ctl(&["drive", "list"]);
    let p = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "Projects")
        .unwrap();
    let why = p["attention"].as_str().expect("attention");
    assert!(why.contains("can no longer be found"), "{why}");
    assert_eq!(e.ctl(&["status"])["state"], "Attention needed");
    assert_eq!(std::fs::read(local.join("sub/deep/b.txt")).unwrap(), b"b");
    assert_eq!(std::fs::read(local.join("new/n.txt")).unwrap(), b"new");
    write(&local.join("while-gone.txt"), b"later");
    e.ctl(&["sync"]);
    assert!(!d.join("Work/Projects").exists(), "not recreated while on hold");
    assert!(!d.join("Work/Renamed/while-gone.txt").exists());

    // Renamed back: syncing resumes by itself and the waiting file uploads.
    std::fs::rename(d.join("Work/Renamed"), d.join("Work/Projects")).unwrap();
    e.ctl(&["sync"]);
    let list = e.ctl(&["drive", "list"]);
    let p = list
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "Projects")
        .unwrap();
    assert!(p["attention"].is_null(), "{p}");
    e.wait_for("upload after the folder came back", || {
        d.join("Work/Projects/while-gone.txt").exists()
    });
    assert_eq!(outside(&d, "Work/Projects"), before);
}

/// First run on a clean PC (the installer's first start, D-036): no rclone
/// config file, not even its folder, and no Synclone data. The service
/// starts, shows no drives, and adding a cloud creates the config file.
#[test]
fn first_run_without_an_rclone_config_or_synclone_data() {
    let mut e = Env::new();
    let conf = e.path("fresh-profile/AppData/Roaming/rclone/rclone.conf");
    let state = e.path("fresh-profile/AppData/Local/Synclone");
    e.extra_env = vec![
        ("SYNCLONE_RCLONE_CONFIG".into(), conf.display().to_string()),
        ("RCLONE_CONFIG".into(), conf.display().to_string()),
        ("SYNCLONE_STATE_DIR".into(), state.display().to_string()),
    ];
    assert!(!conf.parent().unwrap().exists() && !state.exists());
    e.start();
    assert_eq!(e.ctl(&["drive", "list"]), Value::Array(vec![]));
    assert_eq!(e.ctl(&["status"])["state"], "Up to date");
    write(&e.data().join("hello.txt"), b"hi");
    e.add_local_drive("First");
    let conf_text = std::fs::read_to_string(&conf).expect("rclone made its config file");
    assert!(conf_text.contains("[first]"), "{conf_text}");
    assert!(state.join("state.db").exists());
    e.ctl(&["sync"]);
    assert!(e.root().join("First/hello.txt.sclstub").exists());
}

/// Every file name under `dir`.
fn walk_names(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(e.file_name().to_string_lossy().to_string());
            }
        }
    }
    out
}
