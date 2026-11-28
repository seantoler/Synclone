//! Drives that show one folder of a cloud (D-034): everything above the
//! folder stays out of reach, one account backs several folders, folders
//! never overlap, and a folder that disappears from the cloud puts the
//! drive on hold instead of deleting anything.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::{bump_mtime, rp};
use serde_json::{json, Map, Value};
use synclone_core::db::Db;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::{MockRclone, RcloneApi};

const FS: &str = "r:";

struct F {
    _tmp: tempfile::TempDir,
    stub: Arc<StubProvider>,
    eng: Arc<Engine>,
}

fn engine(mock: &MockRclone) -> F {
    let tmp = tempfile::tempdir().unwrap();
    let stub = Arc::new(StubProvider::new(
        tmp.path().join("Synclone"),
        tmp.path().join("recycle"),
    ));
    let db = Arc::new(Db::open(&tmp.path().join("state.db")).unwrap());
    let eng = Engine::new(
        db,
        Arc::new(mock.clone()) as Arc<dyn RcloneApi>,
        stub.clone(),
        Arc::new(TestClock::new(1_000_000)),
        common::default_settings(),
        tmp.path().join("state"),
    );
    F { _tmp: tmp, stub, eng }
}

/// A cloud with the chosen folder `Work/Projects` and lookalikes around it.
fn cloud() -> MockRclone {
    let mock = MockRclone::new();
    mock.add_remote("r");
    for (p, data) in [
        ("Work/Projects/a.txt", "a"),
        ("Work/Projects/sub/b.txt", "b"),
        ("Work/Projects/sub/deeper/c.txt", "c"),
        ("Work/secret.txt", "secret"),
        ("Work/Projects2/z.txt", "z"),
        ("Workshop/y.txt", "y"),
        ("Other/Work/Projects/x.txt", "x"),
        ("top.txt", "top"),
    ] {
        mock.put(FS, p, data.as_bytes());
    }
    mock
}

fn snapshot(mock: &MockRclone, outside: impl Fn(&str) -> bool) -> BTreeMap<String, Vec<u8>> {
    mock.store(FS)
        .files
        .iter()
        .filter(|(k, _)| outside(k))
        .map(|(k, o)| (k.clone(), (*o.data).clone()))
        .collect()
}

fn local_files(stub: &StubProvider, d: &Drive) -> Vec<String> {
    let root = stub.path_of(d, &RelPath::root());
    let mut out = Vec::new();
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    walk(&root, &root, &mut out);
    out.sort();
    out
}

#[tokio::test]
async fn a_folder_drive_never_addresses_anything_outside_its_folder() {
    let mock = cloud();
    let f = engine(&mock);
    let outside = |k: &str| !k.starts_with("Work/Projects/");
    let before = snapshot(&mock, outside);
    let d = f.eng.connect_folder("r", "/Work/Projects/", None).await.unwrap();
    assert_eq!(d.root_path, "Work/Projects");
    assert_eq!(d.display_name, "Projects", "the default name is the folder's");
    assert_eq!(d.location(), "r:Work/Projects");
    mock.clear_calls();

    // Index, browse, download, upload, edit, rename, delete + empty trash,
    // a cloud change, save a folder to the device, free it again.
    f.eng.sync_drive_now(d.id).await.unwrap();
    let files = local_files(&f.stub, &d);
    assert!(files.iter().any(|p| p.starts_with("a.txt")), "{files:?}");
    assert!(
        !files
            .iter()
            .any(|p| p.contains("secret") || p.contains("top") || p.contains("y.txt")),
        "{files:?}"
    );
    f.eng
        .handle_event(ProviderEvent::HydrationRequested {
            drive: d.id,
            path: rp("a.txt"),
        })
        .unwrap();
    f.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(std::fs::read(f.stub.path_of(&d, &rp("a.txt"))).unwrap(), b"a");

    let new = f.stub.path_of(&d, &rp("new/c.txt"));
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::write(&new, b"new file").unwrap();
    std::fs::write(f.stub.path_of(&d, &rp("a.txt")), b"a, edited").unwrap();
    bump_mtime(&f.stub.path_of(&d, &rp("a.txt")));
    f.eng.sync_drive_now(d.id).await.unwrap();
    assert_eq!(mock.get(FS, "Work/Projects/new/c.txt").unwrap(), b"new file");
    assert_eq!(mock.get(FS, "Work/Projects/a.txt").unwrap(), b"a, edited");

    std::fs::rename(&new, f.stub.path_of(&d, &rp("new/renamed.txt"))).unwrap();
    f.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: d.id,
            from: rp("new/c.txt"),
            to: rp("new/renamed.txt"),
        })
        .unwrap();
    f.eng.sync_drive_now(d.id).await.unwrap();
    assert!(mock.exists(FS, "Work/Projects/new/renamed.txt"));

    mock.put(FS, "Work/Projects/sub/from-elsewhere.txt", b"cloud change");
    f.eng.sync_drive_now(d.id).await.unwrap();
    f.eng.pin(d.id, &rp("sub"), true).await.unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();
    assert_eq!(
        std::fs::read(f.stub.path_of(&d, &rp("sub/deeper/c.txt"))).unwrap(),
        b"c",
        "save to device works at any depth"
    );
    f.eng.free(d.id, &rp("sub"), true).unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();

    let gone = f.stub.path_of(&d, &rp("a.txt"));
    std::fs::remove_file(&gone).unwrap();
    f.eng.sync_drive_now(d.id).await.unwrap();
    assert_eq!(f.eng.trash_list().unwrap().len(), 1);
    f.eng.request_empty_trash().unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();
    assert!(!mock.exists(FS, "Work/Projects/a.txt"));

    // Every location named on the cloud is the folder or inside it.
    let addressed = mock.addressed();
    let on_cloud: Vec<_> = addressed.iter().filter(|a| a.fs == FS).collect();
    for kind in [
        "operations/list",
        "operations/stat",
        "operations/copyfile",
        "operations/deletefile",
    ] {
        assert!(on_cloud.iter().any(|a| a.method == kind), "the test exercised {kind}");
    }
    let stray: Vec<_> = on_cloud
        .iter()
        .filter(|a| a.method != "operations/fsinfo" && !scope::within_root("Work/Projects", &a.path))
        .collect();
    assert!(stray.is_empty(), "calls outside the folder: {stray:?}");
    // fsinfo names the remote's root only (capabilities; no file or folder).
    assert!(on_cloud
        .iter()
        .filter(|a| a.method == "operations/fsinfo")
        .all(|a| a.path.is_empty()));
    assert_eq!(snapshot(&mock, outside), before, "nothing outside the folder changed");
}

#[tokio::test]
async fn the_guard_refuses_paths_outside_the_folder_before_rclone_sees_them() {
    let mock = cloud();
    let f = engine(&mock);
    let d = f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
    mock.clear_calls();
    // A path that climbs out, e.g. from a damaged database row.
    let bad = RelPath::from_normalized("../secret.txt".into());
    let e = f.eng.cloud(&d).deletefile(&bad).await.unwrap_err();
    assert!(e.to_string().contains("outside the folder r:Work/Projects"), "{e}");
    assert!(f.eng.cloud(&d).purge(&bad).await.is_err());
    assert!(f.eng.cloud(&d).list(&bad, &Default::default()).await.is_err());
    assert!(f.eng.cloud(&d).movefile(&rp("a.txt"), &bad).await.is_err());
    assert!(mock.calls().is_empty(), "nothing reached rclone: {:?}", mock.calls());
    assert!(mock.exists(FS, "Work/secret.txt"));
}

#[tokio::test]
async fn one_account_backs_several_folders_that_never_overlap() {
    let mock = cloud();
    mock.put(FS, "Work/Other/o.txt", b"o");
    let f = engine(&mock);
    let a = f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
    let b = f.eng.connect_folder("r", "Work/Other", Some("Other")).await.unwrap();
    assert_ne!(a.id, b.id);
    assert_eq!(mock.count("config/create"), 0, "no new sign-in");
    assert_eq!(f.eng.db.drives_on_remote("r").unwrap().len(), 2);
    // Connecting the same folder again gives the same drive.
    assert_eq!(f.eng.connect_folder("r", "Work/Projects", None).await.unwrap().id, a.id);

    for (root, expect) in [
        (
            "Work",
            "already syncs the folder \u{201c}Work/Projects\u{201d}, which is inside it",
        ),
        ("", "already syncs the folder"),
        ("Work/Projects/sub", "and this folder is inside that one"),
        ("work/projects", "already syncs this folder"),
    ] {
        let e = f.eng.connect_folder("r", root, None).await.unwrap_err().to_string();
        assert!(e.contains(expect), "{root:?}: {e}");
        assert!(e.contains("never syncs the same files from two cloud drives"), "{e}");
    }
    // A lookalike name is a different folder.
    let p2 = f.eng.connect_folder("r", "Work/Projects2", None).await.unwrap();
    assert_eq!(p2.display_name, "Projects2");

    // Through an alias: `al:` is `r:Work`, so all of it overlaps.
    let mut alias = Map::new();
    alias.insert("type".into(), json!("alias"));
    alias.insert("remote".into(), json!("r:Work"));
    mock.add_remote_with("al", alias);
    let e = f.eng.connect_folder("al", "", None).await.unwrap_err().to_string();
    assert!(e.contains("already syncs"), "{e}");
    let e = f
        .eng
        .connect_folder("al", "Projects/sub", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("Projects"), "{e}");

    // Aliases onto local folders, one inside the other (in any letter case).
    let mut outer = Map::new();
    outer.insert("type".into(), json!("alias"));
    outer.insert("remote".into(), json!("C:\\Data\\Cloud"));
    let m = MockRclone::new();
    m.add_remote_with("outer", outer);
    let mut inner = Map::new();
    inner.insert("type".into(), json!("alias"));
    inner.insert("remote".into(), json!("c:/data/cloud/Photos"));
    m.add_remote_with("inner", inner);
    m.put("outer:", "f.txt", b"f");
    let h = engine(&m);
    let u = h.eng.underlying("inner", "2026").await;
    assert_eq!(
        (u.storage.as_str(), u.path.as_str()),
        ("local:", "c:/data/cloud/photos/2026")
    );
    assert!(h.eng.overlapping_drive("inner", "", None).await.unwrap().is_none());
    h.eng
        .db
        .insert_drive(&{
            let mut d = a.clone();
            d.remote_name = "outer".into();
            d.root_path = String::new();
            d.display_name = "Outer".into();
            d
        })
        .unwrap();
    let o = h.eng.overlapping_drive("inner", "", None).await.unwrap();
    assert_eq!(o.map(|d| d.display_name), Some("Outer".into()));

    // A whole-cloud drive blocks every folder of it.
    let g = engine(&cloud());
    g.eng.connect_remote("r", Some("Everything")).await.unwrap();
    let e = g.eng.connect_folder("r", "Work", None).await.unwrap_err().to_string();
    assert!(
        e.contains("\u{201c}Everything\u{201d} already syncs all of this cloud"),
        "{e}"
    );

    // Disconnected drives do not block, but reconnecting re-checks.
    f.eng.disconnect(a.id, false).await.unwrap();
    let parent = f.eng.connect_folder("r", "Work/Projects/sub", None).await.unwrap();
    let e = f
        .eng
        .connect_folder("r", "Work/Projects", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(&format!("\u{201c}{}\u{201d}", parent.display_name)), "{e}");
}

#[tokio::test]
async fn folders_are_checked_and_named_before_connecting() {
    let mock = cloud();
    let f = engine(&mock);
    let c = f.eng.check_folder("r", "Work\\Projects\\sub").await.unwrap();
    assert_eq!(c.root_path, "Work/Projects/sub");
    assert_eq!(c.location, "r:Work/Projects/sub");
    assert_eq!(c.suggested_name, "sub");
    assert!(f
        .eng
        .check_folder("r", "Nope")
        .await
        .unwrap_err()
        .to_string()
        .contains("There is no folder"));
    assert!(f
        .eng
        .check_folder("r", "top.txt")
        .await
        .unwrap_err()
        .to_string()
        .contains("is a file"));
    assert!(f.eng.check_folder("r", "Work/../x").await.is_err());
    assert!(f.eng.connect_folder("r", "Nope", None).await.is_err());
    assert!(f.eng.drives().unwrap().is_empty(), "nothing was connected");

    // Names are deduplicated as for whole clouds.
    f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
    mock.put(FS, "Elsewhere/Projects/p.txt", b"p");
    assert_eq!(
        f.eng
            .check_folder("r", "Elsewhere/Projects")
            .await
            .unwrap()
            .suggested_name,
        "Projects 2"
    );

    // The picker lists folders only, sorted, at any depth.
    assert_eq!(
        f.eng.list_folders("r", "").await.unwrap(),
        vec!["Elsewhere", "Other", "Work", "Workshop"]
    );
    assert_eq!(
        f.eng.list_folders("r", "Work/Projects/sub").await.unwrap(),
        vec!["deeper"]
    );
    assert!(f.eng.list_folders("r", "Nope").await.is_err());
}

#[tokio::test]
async fn signing_in_alone_connects_nothing_and_the_account_can_be_reused() {
    let mock = MockRclone::new();
    let f = engine(&mock);
    let mut params = Map::new();
    params.insert("access_token".into(), Value::String("t".into()));
    let remote = f
        .eng
        .sign_in(
            "drime",
            "Drime",
            params,
            &mut |_| synclone_rclone::config_flow::Answer::Cancel,
            &mut |_| {},
        )
        .await
        .unwrap();
    assert_eq!(remote, "drime");
    assert!(f.eng.drives().unwrap().is_empty());
    // Not picked up as a whole-cloud drive later (e.g. the wizard was closed).
    assert!(f.eng.import_remotes().await.unwrap().is_empty());
    let accounts = f.eng.accounts("drime").await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert!(accounts[0].drives.is_empty());

    mock.put("drime:", "Books/Audio/x.m4b", b"x");
    mock.put("drime:", "Photos/p.jpg", b"p");
    let d1 = f.eng.connect_folder(&remote, "Books/Audio", None).await.unwrap();
    let d2 = f.eng.connect_folder(&remote, "Photos", None).await.unwrap();
    assert_eq!(
        (d1.display_name.as_str(), d2.display_name.as_str()),
        ("Audio", "Photos")
    );
    assert_eq!(mock.count("config/create"), 1, "one sign-in for both");
    let accounts = f.eng.accounts("drime").await.unwrap();
    assert_eq!(accounts[0].drives, vec!["Audio", "Photos"]);
    // Signing out from one would break the other.
    let e = f.eng.forget_drive(d1.id, true).await.unwrap_err().to_string();
    assert!(e.contains("same sign-in"), "{e}");
    assert!(mock.list_remotes_sync().contains(&"drime".to_string()));
}

#[tokio::test]
async fn import_skips_test_aliases_and_remotes_that_overlap_a_drive() {
    let mock = MockRclone::new();
    mock.add_remote("gdrive");
    let mut test_alias = Map::new();
    test_alias.insert("type".into(), json!("alias"));
    test_alias.insert("remote".into(), json!("gdrive:_synclone-test"));
    mock.add_remote_with("gdrive-test", test_alias);
    let mut work = Map::new();
    work.insert("type".into(), json!("alias"));
    work.insert("remote".into(), json!("gdrive:Work"));
    mock.add_remote_with("work", work);
    let f = engine(&mock);
    let added: Vec<String> = f
        .eng
        .import_remotes()
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.remote_name)
        .collect();
    assert_eq!(added, vec!["gdrive"], "test alias left out; `work` overlaps gdrive");
    let log = f.eng.db.activity(10).unwrap();
    assert!(
        log.iter()
            .any(|a| a.message.contains("work") && a.message.contains("already synced")),
        "{log:?}"
    );
}

#[tokio::test]
async fn a_folder_gone_from_the_cloud_holds_the_drive_and_keeps_local_files() {
    for how in ["deleted", "renamed"] {
        let mock = cloud();
        let f = engine(&mock);
        let d = f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
        f.eng.sync_drive_now(d.id).await.unwrap();
        f.eng.pin(d.id, &RelPath::root(), true).await.unwrap();
        f.eng.run_until_idle(true, 100).await.unwrap();
        let a = f.stub.path_of(&d, &rp("a.txt"));
        assert_eq!(std::fs::read(&a).unwrap(), b"a");
        let edited = f.stub.path_of(&d, &rp("sub/b.txt"));
        mock.clear_calls();

        match how {
            "deleted" => mock.remove(FS, "Work/Projects"),
            _ => mock.rename(FS, "Work/Projects", "Work/Projects (old)"),
        }
        // A local edit lands while the folder is gone.
        std::fs::write(&edited, b"b, edited").unwrap();
        bump_mtime(&edited);
        f.eng.sync_drive_now(d.id).await.unwrap();

        let held = f.eng.drive(d.id).unwrap();
        let why = held.attention.clone().expect("attention needed");
        assert!(why.contains("can no longer be found in the cloud"), "{why}");
        assert!(
            why.contains("has not changed or removed anything on this computer"),
            "{why}"
        );
        assert_eq!(std::fs::read(&a).unwrap(), b"a", "{how}: downloaded copy kept");
        assert_eq!(std::fs::read(&edited).unwrap(), b"b, edited", "{how}: edit kept");
        assert!(std::fs::read_dir(f.stub.recycle_dir()).map(|r| r.count()).unwrap_or(0) == 0);
        assert!(f.eng.trash_list().unwrap().is_empty());
        assert!(
            !mock.exists(FS, "Work/Projects/sub/b.txt"),
            "{how}: nothing uploaded into a recreated folder"
        );
        assert_eq!(mock.remote_write_calls(), 0, "{how}: no writes while held");

        // Back under the same name: syncing resumes by itself.
        match how {
            "deleted" => mock.put(FS, "Work/Projects/a.txt", b"a"),
            _ => mock.rename(FS, "Work/Projects (old)", "Work/Projects"),
        }
        f.eng.sync_drive_now(d.id).await.unwrap();
        assert!(f.eng.drive(d.id).unwrap().attention.is_none(), "{how}: released");
        f.eng.sync_drive_now(d.id).await.unwrap();
        assert_eq!(mock.get(FS, "Work/Projects/sub/b.txt").unwrap(), b"b, edited", "{how}");
    }
}

#[tokio::test]
async fn a_reconcile_that_finds_nothing_checks_the_folder_first() {
    let mock = cloud();
    let f = engine(&mock);
    let d = f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
    f.eng.sync_drive_now(d.id).await.unwrap();
    f.eng.pin(d.id, &rp("a.txt"), false).await.unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();
    mock.remove(FS, "Work/Projects");
    // No poll first: a local event makes the engine stat the file, finds
    // nothing, and rule 6 would remove the local copy.
    f.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: d.id,
            path: rp("a.txt"),
        })
        .unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();
    assert!(f.eng.drive(d.id).unwrap().attention.is_some());
    assert_eq!(std::fs::read(f.stub.path_of(&d, &rp("a.txt"))).unwrap(), b"a");
    assert!(std::fs::read_dir(f.stub.recycle_dir()).map(|r| r.count()).unwrap_or(0) == 0);
}

#[tokio::test]
async fn disconnecting_a_held_drive_keeps_downloaded_files_in_recovered() {
    let mock = cloud();
    let f = engine(&mock);
    let d = f.eng.connect_folder("r", "Work/Projects", None).await.unwrap();
    f.eng.sync_drive_now(d.id).await.unwrap();
    f.eng.pin(d.id, &rp("a.txt"), false).await.unwrap();
    f.eng.run_until_idle(true, 100).await.unwrap();
    mock.remove(FS, "Work/Projects");
    f.eng.sync_drive_now(d.id).await.unwrap();
    assert!(f.eng.drive(d.id).unwrap().attention.is_some());
    mock.clear_calls();
    let recovered = f
        .eng
        .disconnect(d.id, false)
        .await
        .unwrap()
        .expect("a Recovered folder");
    assert_eq!(std::fs::read(recovered.join("a.txt")).unwrap(), b"a");
    assert_eq!(mock.remote_write_calls(), 0);
}
