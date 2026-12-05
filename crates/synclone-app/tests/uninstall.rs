//! `Synclone --uninstall` (4 Dec retest, findings 1 and 3; D-044). No
//! service runs here and nothing is registered with Windows: everything is
//! in a folder under Cargo's temp dir in the repository.

use std::path::{Path, PathBuf};

use synclone_app::uninstall::{run, Options};

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("uninst-{}-{name}", std::process::id()));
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

fn config(base: &Path) -> synclone_daemon::Config {
    let mut c = synclone_daemon::Config::from_env();
    c.state_dir = base.join("state");
    c.sync_root = base.join("home").join("Synclone");
    c.socket = if cfg!(windows) {
        format!(
            r"\\.\pipe\synclone-uninst-{}",
            base.file_name().unwrap().to_string_lossy()
        )
    } else {
        base.join("d.sock").display().to_string()
    };
    // Never registered: the account of no sync root.
    c.sync_root_account = format!("test-{}-never-registered", std::process::id());
    c
}

/// Synclone's data, as an install in use leaves it.
fn state(dir: &Path) {
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    std::fs::create_dir_all(dir.join("Recovered")).unwrap();
    std::fs::write(dir.join("state.db"), b"not a real database").unwrap();
    std::fs::write(dir.join("folder.txt"), b"D:\\Synclone").unwrap();
    std::fs::write(dir.join("logs").join("daemon.log"), b"log").unwrap();
    std::fs::write(dir.join("Recovered").join("saved.txt"), b"saved").unwrap();
}

/// Every file and folder under `dir`, relative, sorted.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(d: &Path, base: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let rel = e
                .path()
                .strip_prefix(base)
                .unwrap()
                .display()
                .to_string()
                .replace(char::from(92), "/");
            if e.path().is_dir() {
                out.push(format!("{rel}/"));
                walk(&e.path(), base, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, dir, &mut v);
    v.sort();
    v
}

/// Finding 1: the "Just for me" uninstall deleted the settings, database
/// and logs with "Delete the application data" unticked.
#[tokio::test]
async fn uninstalling_keeps_synclones_data_unless_asked_to_delete_it() {
    let t = Tmp::new("keep");
    let c = config(&t.0);
    state(&c.state_dir);
    let before = tree(&c.state_dir);
    let out = run(&c, Options::default()).await;
    let mut after = tree(&c.state_dir);
    after.retain(|p| p != "logs/uninstall.log");
    assert_eq!(after, before, "kept: {out:?}");
    assert!(!out.data_deleted);

    let out = run(
        &c,
        Options {
            delete_data: true,
            ..Default::default()
        },
    )
    .await;
    assert!(out.data_deleted, "{out:?}");
    assert_eq!(
        tree(&c.state_dir),
        vec!["Recovered/", "Recovered/saved.txt"],
        "only the Recovered folder stays"
    );
}

/// Finding 3 (and what it did to the tester's own folder): an uninstall run
/// as an administrator released that administrator's
/// `%USERPROFILE%\Synclone`, which was not a Synclone folder at all: it
/// removed its empty folders and wrote a note into it. Only a folder
/// Windows has registered for Synclone is ever touched.
#[tokio::test]
async fn a_folder_that_is_not_registered_is_never_touched() {
    let t = Tmp::new("unreg");
    let c = config(&t.0);
    let root = &c.sync_root;
    std::fs::create_dir_all(root.join(".git").join("refs").join("tags")).unwrap();
    std::fs::create_dir_all(root.join("empty")).unwrap();
    std::fs::write(root.join("notes.txt"), b"mine").unwrap();
    let before = tree(root);
    for all_users in [false, true] {
        let out = run(
            &c,
            Options {
                delete_data: false,
                all_users,
            },
        )
        .await;
        assert_eq!(tree(root), before, "{out:?}");
        assert_eq!(out.released, None);
    }
}

#[test]
fn the_uninstallers_arguments_are_read() {
    let o = Options::from_args(["Synclone.exe", "--uninstall", "--delete-data"].map(String::from));
    assert_eq!(
        o,
        Options {
            delete_data: true,
            all_users: false
        }
    );
    let o = Options::from_args(["x", "--uninstall", "--all-users"].map(String::from));
    assert!(o.all_users && !o.delete_data);
}
