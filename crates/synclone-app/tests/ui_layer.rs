//! The UI layer end to end (PLAN.md §10 Phase 5): the exact calls the
//! windows make (`Client::ui_call`, `Client::add_drive`), against a real
//! daemon and rclone. Covers the wizard's data flow and the Trash window's
//! restore and empty.

mod common;

use common::*;
use serde_json::json;

/// What the wizard does for an "Other" service: read the form, suggest a
/// name, add the drive with the filled-in settings, rename it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wizard_flow_adds_a_drive_from_a_generated_form() {
    let d = daemon().await;
    let c = &d.client;
    let services = c.ui_call("drive.services", json!({})).await.unwrap();
    let types: Vec<&str> = services
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["type"].as_str())
        .collect();
    assert!(types.contains(&"drive") && types.contains(&"dropbox"));
    // Wrappers and the local disk are advanced mode only (§6.4).
    for t in ["alias", "crypt", "union", "local"] {
        assert!(!types.contains(&t), "{t} offered by default");
    }
    let adv = c.ui_call("drive.services", json!({"advanced": true})).await.unwrap();
    assert!(adv.as_array().unwrap().iter().any(|s| s["type"] == "alias"));
    let form = c
        .ui_call("drive.service_options", json!({"type": "alias"}))
        .await
        .unwrap();
    assert_eq!(form["auth"], "form");
    let remote = form["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "remote")
        .expect("the alias form asks where the files are");
    assert_eq!(remote["required"], true);
    assert_eq!(remote["advanced"], false);
    // The three featured services sign in the right way.
    for (t, auth) in [("drive", "browser"), ("onedrive", "browser"), ("drime", "token")] {
        let f = c.ui_call("drive.service_options", json!({"type": t})).await.unwrap();
        assert_eq!(f["auth"], auth, "{t}");
        // Hard-delete options are never offered (D-008).
        assert!(!f["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["name"] == "hard_delete"));
    }
    let name = c.ui_call("drive.suggest_name", json!({"type": "alias"})).await.unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string();
    let mut opened = Vec::new();
    let added = c
        .add_drive(
            json!({"type": "alias", "name": name, "params": {"remote": d.cloud().display().to_string()}}),
            &mut |u| opened.push(u),
        )
        .await
        .unwrap();
    assert!(opened.is_empty(), "no browser for a form service");
    let id = added["id"].as_i64().unwrap();
    let renamed = c
        .ui_call("drive.rename", json!({"drive_id": id, "new_name": "My Files"}))
        .await
        .unwrap();
    assert_eq!(renamed["name"], "My Files");
    let drives = c.ui_call("drive.list", json!({})).await.unwrap();
    let dr = drives
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .unwrap()
        .clone();
    assert!(std::path::Path::new(dr["folder"].as_str().unwrap()).is_dir());
    // The next suggestion does not clash.
    let again = c.ui_call("drive.suggest_name", json!({"type": "alias"})).await.unwrap();
    assert_eq!(again["name"], name, "the first name is free again after the rename");
}

/// T2 of the 7 Dec retest: the Trash window could restore selected items
/// but delete from the cloud only everything at once. "Delete selected
/// from the cloud" deletes the chosen entries and leaves the others in
/// Synclone's Trash, and what it asks to confirm counts only those.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_selected_trash_items_leaves_the_others() {
    let d = daemon().await;
    let c = &d.client;
    for (n, data) in [("a.txt", &b"aaaa"[..]), ("b.txt", b"bb"), ("c.txt", b"c")] {
        std::fs::write(d.cloud().join(n), data).unwrap();
    }
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = std::path::PathBuf::from(added["folder"].as_str().unwrap());
    c.ui_call("sync", json!({})).await.unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        std::fs::remove_file(folder.join(format!("{n}{}", synclone_provider_stub_ext()))).unwrap();
    }
    wait_for("three trash entries", 20, || async {
        c.ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 3
    })
    .await;
    let list = c.ui_call("trash.list", json!({})).await.unwrap();
    let id_of = |n: &str| {
        list.as_array().unwrap().iter().find(|t| t["path"] == n).unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    // Unconfirmed: nothing happens, and the question counts the selection.
    let asked = c
        .ui_call("trash.empty", json!({"ids": [id_of("b.txt")]}))
        .await
        .unwrap_err()
        .to_string();
    assert!(asked.contains("1 item(s), 2 bytes"), "{asked}");
    assert!(d.cloud().join("b.txt").exists());

    let r = c
        .ui_call("trash.empty", json!({"confirm": true, "ids": [id_of("b.txt")]}))
        .await
        .unwrap();
    assert_eq!(r["emptied"]["count"], 1, "{r}");
    assert_eq!(r["deleted"], 1, "{r}");
    assert_eq!(r["left"]["count"], 2, "{r}");
    assert!(
        !d.cloud().join("b.txt").exists(),
        "the selected one is deleted from the cloud"
    );
    assert!(
        d.cloud().join("a.txt").exists() && d.cloud().join("c.txt").exists(),
        "the others are still in the cloud"
    );
    let left = c.ui_call("trash.list", json!({})).await.unwrap();
    let mut names: Vec<_> = left
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["path"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["a.txt", "c.txt"], "and still in Synclone's Trash");
    // An empty selection is not "everything".
    assert!(c
        .ui_call("trash.empty", json!({"confirm": true, "ids": []}))
        .await
        .is_err());
    assert!(d.cloud().join("a.txt").exists());
    // An entry that is no longer in the Trash is not deleted by its old ID.
    c.ui_call("trash.restore", json!({"id": id_of("a.txt")})).await.unwrap();
    let r = c
        .ui_call("trash.empty", json!({"confirm": true, "ids": [id_of("a.txt")]}))
        .await;
    assert!(r.is_err(), "{r:?}");
    assert!(d.cloud().join("a.txt").exists());
}

/// Trash window: a local delete waits in the trash with the cloud copy
/// intact; Restore brings it back; Empty deletes it from the cloud.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trash_restore_and_empty_from_the_ui_layer() {
    let d = daemon().await;
    let c = &d.client;
    std::fs::write(d.cloud().join("keep.txt"), b"keep").unwrap();
    std::fs::write(d.cloud().join("old.txt"), b"old").unwrap();
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = std::path::PathBuf::from(added["folder"].as_str().unwrap());
    c.ui_call("sync", json!({})).await.unwrap();
    let stub = |n: &str| folder.join(format!("{n}{}", synclone_provider_stub_ext()));
    assert!(stub("old.txt").exists(), "placeholder present");

    // Delete locally: into the trash, nothing sent.
    std::fs::remove_file(stub("old.txt")).unwrap();
    wait_for("trash entry", 20, || async {
        c.ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 1
    })
    .await;
    let list = c.ui_call("trash.list", json!({})).await.unwrap();
    assert_eq!(list[0]["path"], "old.txt");
    assert_eq!(list[0]["drive"], "Cloud");
    assert!(d.cloud().join("old.txt").exists());
    let st = c.ui_call("status", json!({})).await.unwrap();
    assert_eq!(st["trash"]["count"], 1);
    // The tray notifies once per new entry (item 16).
    assert_eq!(st["trash_latest"], list[0]["id"]);

    // Restore selected.
    let id = list[0]["id"].as_i64().unwrap();
    c.ui_call("trash.restore", json!({"id": id})).await.unwrap();
    wait_for("placeholder restored", 20, || async { stub("old.txt").exists() }).await;
    assert!(c
        .ui_call("trash.list", json!({}))
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());

    // Delete again and empty the trash: gone from the cloud.
    std::fs::remove_file(stub("old.txt")).unwrap();
    wait_for("trash entry again", 20, || async {
        c.ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 1
    })
    .await;
    // Without confirmation nothing happens.
    assert!(c.ui_call("trash.empty", json!({})).await.is_err());
    assert!(d.cloud().join("old.txt").exists());
    let r = c.ui_call("trash.empty", json!({"confirm": true})).await.unwrap();
    assert_eq!(r["emptied"]["count"], 1);
    assert!(!d.cloud().join("old.txt").exists());
    assert!(d.cloud().join("keep.txt").exists());
}

/// Windows can reach only the methods they need: not `shutdown`, not
/// `ops`, not `drive.add` (which goes through its own command).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn windows_cannot_call_methods_outside_the_allowlist() {
    let d = daemon().await;
    for m in ["shutdown", "ops", "drive.add", "download", "free"] {
        let e = d.client.ui_call(m, json!({})).await.unwrap_err();
        assert!(e.to_string().contains("not available"), "{m}: {e}");
    }
    assert!(synclone_app::daemon::is_running(&d.client).await);
}

/// Settings save and apply: bandwidth limit, poll interval, ignore list.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_round_trip() {
    let d = daemon().await;
    let c = &d.client;
    let s = c.ui_call("settings.get", json!({})).await.unwrap();
    assert_eq!(s["bandwidth_limit"], "off");
    assert_eq!(s["poll_minutes"], 5);
    let s = c
        .ui_call(
            "settings.set",
            json!({"bandwidth_limit": "2M", "poll_minutes": 15, "ignore": ["*.bak", " ", "build/"]}),
        )
        .await
        .unwrap();
    assert_eq!(s["bandwidth_limit"], "2M");
    assert_eq!(s["poll_minutes"], 15);
    assert_eq!(s["ignore"], json!(["*.bak", "build/"]));
    let s = c.ui_call("settings.set", json!({"bandwidth_limit": ""})).await.unwrap();
    assert_eq!(s["bandwidth_limit"], "off");
}

fn synclone_provider_stub_ext() -> &'static str {
    ".sclstub"
}

/// Daemon lifecycle: the app starts its service (`Synclone --service`)
/// when none answers, and Quit stops it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_app_starts_its_service_and_quit_stops_it() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("rclone.conf"), "").unwrap();
    let socket = if cfg!(windows) {
        format!(r"\\.\pipe\synclone-app-lifecycle-{}", std::process::id())
    } else {
        tmp.path().join("d.sock").display().to_string()
    };
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_Synclone"));
    cmd.arg("--service")
        .env("SYNCLONE_SOCKET", &socket)
        .env("SYNCLONE_STATE_DIR", tmp.path().join("state"))
        .env("SYNCLONE_ROOT", tmp.path().join("root"))
        .env("SYNCLONE_RCLONE_CONFIG", tmp.path().join("rclone.conf"))
        .env("RCLONE_CONFIG", tmp.path().join("rclone.conf"))
        .env("SYNCLONE_RCLONE", synclone_rclone::locate::find_rclone().unwrap())
        .env("SYNCLONE_PROVIDER", "stub");
    let c = synclone_app::Client::new(socket);
    assert!(!synclone_app::daemon::is_running(&c).await);
    let logs = tmp.path().join("state").join("logs");
    let started = synclone_app::daemon::ensure_running_with(&c, cmd, &logs).await;
    assert!(
        started.as_ref().map(|s| *s).unwrap_or(false),
        "started it: {started:?}
{}",
        std::fs::read_to_string(logs.join("daemon.log")).unwrap_or_default()
    );
    let st = c.call("status", json!({})).await.unwrap();
    assert_eq!(st["app"], synclone_core::APP_NAME);
    // Already running: used as is.
    let again = std::process::Command::new("does-not-exist");
    assert!(!synclone_app::daemon::ensure_running_with(&c, again, &logs)
        .await
        .unwrap());
    synclone_app::daemon::stop(&c).await;
    wait_for("service stopped", 20, || async {
        !synclone_app::daemon::is_running(&c).await
    })
    .await;
}

/// The wizard's "Just one folder" flow (D-034), call for call: sign in,
/// browse the cloud's folders, check the choice, connect it; then a second
/// folder with the same account, no new sign-in; overlaps refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wizard_connects_one_folder_and_reuses_the_account() {
    let d = daemon().await;
    let c = &d.client;
    for (p, data) in [
        ("Work/Projects/inside.txt", "in"),
        ("Work/Other/o.txt", "o"),
        ("Work/secret.txt", "s"),
    ] {
        let f = d.cloud().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, data).unwrap();
    }
    let params = json!({"type": "alias", "params": {"remote": d.cloud().display().to_string()}});
    let account = c.sign_in(params, &mut |_| {}).await.unwrap()["remote"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(c
        .ui_call("drive.list", json!({}))
        .await
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
    let top = c
        .ui_call("drive.folders", json!({"remote": account, "path": ""}))
        .await
        .unwrap();
    assert_eq!(top["folders"], json!(["Work"]));
    let work = c
        .ui_call("drive.folders", json!({"remote": account, "path": "Work"}))
        .await
        .unwrap();
    assert_eq!(work["folders"], json!(["Other", "Projects"]));
    let chosen = c
        .ui_call(
            "drive.check_folder",
            json!({"remote": account, "root_path": "Work/Projects"}),
        )
        .await
        .unwrap();
    assert_eq!(chosen["suggested_name"], "Projects");
    let added = c
        .ui_call(
            "drive.connect",
            json!({"remote": account, "root_path": "Work/Projects", "name": "Projects"}),
        )
        .await
        .unwrap();
    let folder = std::path::PathBuf::from(added["folder"].as_str().unwrap());
    c.ui_call("sync", json!({})).await.unwrap();
    assert!(folder
        .join(format!("inside.txt{}", synclone_provider_stub_ext()))
        .exists());
    assert!(!folder
        .join(format!("secret.txt{}", synclone_provider_stub_ext()))
        .exists());

    // Same account again: listed, and a second folder needs no sign-in.
    let accounts = c.ui_call("drive.accounts", json!({"type": "alias"})).await.unwrap();
    assert_eq!(accounts, json!([{"remote": account, "drives": ["Projects"]}]));
    let err = c
        .ui_call("drive.check_folder", json!({"remote": account, "root_path": "Work"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("already syncs"), "{err}");
    c.ui_call(
        "drive.connect",
        json!({"remote": account, "root_path": "Work/Other", "name": "Other"}),
    )
    .await
    .unwrap();
    let drives = c.ui_call("drive.list", json!({})).await.unwrap();
    let folders: Vec<_> = drives
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["cloud_folder"].clone())
        .collect();
    assert_eq!(folders, vec![json!("Work/Projects"), json!("Work/Other")]);
    let conf = std::fs::read_to_string(d.tmp.path().join("rclone.conf")).unwrap();
    assert_eq!(conf.matches("type = alias").count(), 1, "{conf}");
}

/// `Synclone --uninstall` (what the Windows uninstaller runs, D-036): it
/// stops the service, keeps every file with content, keeps Synclone's own
/// state unless `--delete-data` is given (the uninstaller's box; finding 1
/// of the 4 Dec retest, D-044), always keeps the Recovered folder, leaves
/// the rclone config and the cloud exactly as they were, and works without
/// rclone at all.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uninstall_mode_stops_the_service_and_keeps_files_and_sign_ins() {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = tmp.path().join("cloud");
    std::fs::create_dir_all(cloud.join("docs")).unwrap();
    std::fs::write(cloud.join("docs/a.txt"), b"downloaded").unwrap();
    std::fs::write(cloud.join("b.txt"), b"cloud only").unwrap();
    std::fs::write(tmp.path().join("rclone.conf"), "").unwrap();
    let socket = format!(r"\\.\pipe\synclone-app-uninstall-{}", std::process::id());
    let state = tmp.path().join("state");
    let root = tmp.path().join("root");
    let env = |cmd: &mut std::process::Command| {
        cmd.env("SYNCLONE_SOCKET", &socket)
            .env("SYNCLONE_STATE_DIR", &state)
            .env("SYNCLONE_ROOT", &root)
            .env("SYNCLONE_RCLONE_CONFIG", tmp.path().join("rclone.conf"))
            .env("RCLONE_CONFIG", tmp.path().join("rclone.conf"))
            .env("SYNCLONE_PROVIDER", "stub")
            .env(
                "SYNCLONE_SYNC_ROOT_ACCOUNT",
                format!("test-uninstall-{}", std::process::id()),
            );
    };
    let mut svc = std::process::Command::new(env!("CARGO_BIN_EXE_Synclone"));
    svc.arg("--service")
        .env("SYNCLONE_RCLONE", synclone_rclone::locate::find_rclone().unwrap());
    env(&mut svc);
    let c = synclone_app::Client::new(socket.clone());
    if let Err(e) = synclone_app::daemon::ensure_running_with(&c, svc, &state.join("logs")).await {
        panic!(
            "{e:#}
{}",
            std::fs::read_to_string(state.join("logs/daemon.log")).unwrap_or_default()
        );
    }
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": cloud.display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = std::path::PathBuf::from(added["folder"].as_str().unwrap());
    c.call("sync", json!({})).await.unwrap();
    c.call("open", json!({"drive": "Cloud", "path": "docs/a.txt"}))
        .await
        .unwrap();
    assert_eq!(std::fs::read(folder.join("docs/a.txt")).unwrap(), b"downloaded");
    std::fs::create_dir_all(state.join("Recovered")).unwrap();
    std::fs::write(state.join("Recovered/kept.txt"), b"recovered").unwrap();
    let conf_before = std::fs::read(tmp.path().join("rclone.conf")).unwrap();
    assert!(!conf_before.is_empty());

    let mut un = std::process::Command::new(env!("CARGO_BIN_EXE_Synclone"));
    un.arg("--uninstall")
        // No rclone needed: uninstalling never talks to a cloud.
        .env("SYNCLONE_RCLONE", tmp.path().join("no-rclone.exe"));
    env(&mut un);
    let out = un.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let log = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(log.contains("service_stopped: true"), "{log}");
    assert!(!synclone_app::daemon::is_running(&c).await);
    assert!(state.join("state.db").exists(), "Synclone's state is kept: {log}");
    assert_eq!(std::fs::read(state.join("Recovered/kept.txt")).unwrap(), b"recovered");
    // The box ticked: Synclone's state goes, Recovered stays.
    let mut un = std::process::Command::new(env!("CARGO_BIN_EXE_Synclone"));
    un.args(["--uninstall", "--delete-data"])
        .env("SYNCLONE_RCLONE", tmp.path().join("no-rclone.exe"));
    env(&mut un);
    let out = un.output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let log = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!state.join("state.db").exists(), "Synclone's state is gone: {log}");
    assert_eq!(std::fs::read(state.join("Recovered/kept.txt")).unwrap(), b"recovered");
    assert_eq!(
        std::fs::read(folder.join("docs/a.txt")).unwrap(),
        b"downloaded",
        "downloaded file kept"
    );
    assert_eq!(
        std::fs::read(tmp.path().join("rclone.conf")).unwrap(),
        conf_before,
        "sign-ins kept"
    );
    assert_eq!(std::fs::read(cloud.join("b.txt")).unwrap(), b"cloud only");
    assert_eq!(std::fs::read(cloud.join("docs/a.txt")).unwrap(), b"downloaded");
    assert_eq!(
        std::fs::read_dir(&cloud).unwrap().count(),
        2,
        "nothing added in the cloud"
    );
}

/// Bug 1 of the alpha.1 trial: a drive limited to one folder, disconnected
/// and connected again from its tray entry, came back as the whole cloud.
/// Its folder limit must survive, and must never widen silently.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connect_again_keeps_the_drives_folder() {
    let d = daemon().await;
    let c = &d.client;
    for (p, data) in [("_synclone-test/in.txt", "in"), ("outside.txt", "out")] {
        let f = d.cloud().join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, data).unwrap();
    }
    let params = json!({"type": "alias", "params": {"remote": d.cloud().display().to_string()}});
    let account = c.sign_in(params, &mut |_| {}).await.unwrap()["remote"]
        .as_str()
        .unwrap()
        .to_string();
    let added = c
        .ui_call(
            "drive.connect",
            json!({"remote": account, "root_path": "_synclone-test", "name": "OneDrive_synclone-test"}),
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    c.ui_call("drive.remove", json!({"drive_id": id})).await.unwrap();
    // The tray's "Connect again".
    synclone_app::tray::connect_again(c, id).await.unwrap();
    let drives = c.ui_call("drive.list", json!({})).await.unwrap();
    let drives = drives.as_array().unwrap();
    assert_eq!(drives.len(), 1, "no second drive: {drives:?}");
    assert_eq!(drives[0]["id"], id);
    assert_eq!(drives[0]["state"], "connected");
    assert_eq!(drives[0]["cloud_folder"], "_synclone-test");
    // Again, after another disconnect: still the same drive and folder.
    c.ui_call("drive.remove", json!({"drive_id": id})).await.unwrap();
    synclone_app::tray::connect_again(c, id).await.unwrap();
    let drives = c.ui_call("drive.list", json!({})).await.unwrap();
    assert_eq!(drives.as_array().unwrap().len(), 1, "{drives}");
    assert_eq!(drives[0]["cloud_folder"], "_synclone-test");
    assert_eq!(drives[0]["state"], "connected");
    c.ui_call("sync", json!({})).await.unwrap();
    let folder = std::path::PathBuf::from(drives[0]["folder"].as_str().unwrap());
    assert!(!folder
        .join(format!("outside.txt{}", synclone_provider_stub_ext()))
        .exists());
}

/// Bug 8 of the alpha.1 trial: the Trash window's delete button seemed to
/// need two presses. One suspicion was that "Empty trash" answered before
/// the work was done; it does not (the cause was the window, see
/// webdriver.rs). This keeps it that way: when it answers, the trash is
/// empty and the files are gone from the cloud.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn emptying_the_trash_is_done_when_it_answers() {
    let d = daemon().await;
    let c = &d.client;
    for i in 0..8 {
        std::fs::write(d.cloud().join(format!("old{i}.txt")), b"old").unwrap();
    }
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let folder = std::path::PathBuf::from(added["folder"].as_str().unwrap());
    c.ui_call("sync", json!({})).await.unwrap();
    for i in 0..8 {
        std::fs::remove_file(folder.join(format!("old{i}.txt{}", synclone_provider_stub_ext()))).unwrap();
    }
    wait_for("trash entries", 60, || async {
        c.ui_call("trash.list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len()
            == 8
    })
    .await;
    let r = c.ui_call("trash.empty", json!({"confirm": true})).await.unwrap();
    assert_eq!(r["emptied"]["count"], 8);
    let left = c.ui_call("trash.list", json!({})).await.unwrap();
    assert_eq!(
        left.as_array().unwrap().len(),
        0,
        "still listed when it answered: {left}\n{r}"
    );
    let in_cloud: Vec<_> = std::fs::read_dir(d.cloud())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(in_cloud.is_empty(), "still in the cloud: {in_cloud:?}");
}

/// Bug 9 of the alpha.1 trial: the tray said "Attention needed" and gave
/// no way to find out why. The attention window lists each reason in
/// plain words, and a failed step can be tried again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attention_needed_explains_itself() {
    let d = daemon().await;
    let c = &d.client;
    std::fs::write(d.cloud().join("notes.txt"), b"v1").unwrap();
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    c.ui_call("sync", json!({})).await.unwrap();
    assert_eq!(c.ui_call("status", json!({})).await.unwrap()["state"], "Up to date");
    assert!(c.ui_call("attention", json!({})).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
    // A step that failed for good.
    let db = &d.daemon.engine.db;
    let op = db
        .enqueue_op(
            "hydrate",
            id,
            &synclone_core::RelPath::new("notes.txt").unwrap(),
            &json!({}),
            i64::MAX,
        )
        .unwrap();
    db.fail_op(op, "the service said: 503 Service Unavailable").unwrap();
    assert_eq!(
        c.ui_call("status", json!({})).await.unwrap()["state"],
        "Attention needed"
    );
    let a = c.ui_call("attention", json!({})).await.unwrap();
    let items = a["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{a}");
    assert_eq!(
        items[0]["title"],
        "Could not download \u{201c}notes.txt\u{201d} in Cloud"
    );
    assert!(items[0]["details"].as_str().unwrap().contains("503"));
    // Try again: it runs, and nothing needs attention any more.
    c.ui_call("attention.retry", json!({"id": items[0]["id"]}))
        .await
        .unwrap();
    wait_for("retried", 20, || async {
        c.ui_call("status", json!({})).await.unwrap()["state"] != "Attention needed"
    })
    .await;
    assert!(c.ui_call("attention", json!({})).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
}

/// A service that refuses for now is waited out and is not "Attention
/// needed" (D-055); a sign-in the service calls invalid is one item in
/// What needs attention, with what the button needs (D-056).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sign_in_that_is_gone_is_one_item_in_what_needs_attention() {
    let d = daemon().await;
    let c = &d.client;
    let added = c
        .add_drive(
            json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
            &mut |_| {},
        )
        .await
        .unwrap();
    let id = added["id"].as_i64().unwrap();
    c.ui_call("sync", json!({})).await.unwrap();
    let eng = &d.daemon.engine;

    eng.refused_for_test(id, "failed to get root: accessDenied: Access denied");
    let s = c.ui_call("status", json!({})).await.unwrap();
    assert!(s["state"].as_str().unwrap().starts_with("Waiting for "), "{s}");
    assert!(c.ui_call("attention", json!({})).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());

    eng.refused_for_test(
        id,
        "failed to get root: couldn't fetch token: invalid_grant: maybe token expired? - try refreshing with \"rclone config reconnect onedrive:\"",
    );
    assert_eq!(
        c.ui_call("status", json!({})).await.unwrap()["state"],
        "Attention needed"
    );
    let a = c.ui_call("attention", json!({})).await.unwrap();
    let items = a["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{a}");
    assert_eq!(items[0]["kind"], "sign_in");
    assert_eq!(items[0]["drive_id"], id);
    let title = items[0]["title"].as_str().unwrap();
    assert!(title.starts_with("Sign in to ") && title.ends_with(" again"), "{title}");
    let text = items[0]["text"].as_str().unwrap();
    assert!(text.contains("Nothing has been changed or removed"), "{text}");
    for word in ["rclone", "remote", "token", "invalid_grant"] {
        assert!(
            !format!("{title} {text}").to_lowercase().contains(word),
            "{word} in: {title} {text}"
        );
    }

    eng.forget_holds_for_test();
    assert!(c.ui_call("attention", json!({})).await.unwrap()["items"]
        .as_array()
        .unwrap()
        .is_empty());
}

/// Retest item 8 (1 Dec): on first run, before any cloud is added, the
/// Synclone folder can be put elsewhere; afterwards it cannot. The choice
/// is written to the state folder, where the restarted service reads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_synclone_folder_is_chosen_on_first_run_only() {
    let d = daemon().await;
    let c = &d.client;
    let s = c.ui_call("settings.get", json!({})).await.unwrap();
    assert_eq!(s["sync_root_can_change"], true);
    // Outside the temp folder (Windows refuses sync roots there).
    let base = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("loc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("busy")).unwrap();
    std::fs::write(base.join("busy/x.txt"), b"x").unwrap();
    // GitHub's Windows runners build on a ReFS drive (a Dev Drive). The
    // owner's rule is NTFS only, so there the refusal is the file system's.
    let probe = c
        .ui_call("location.check", json!({"path": base.join("new")}))
        .await
        .unwrap();
    if probe["ok"] == false {
        let why = probe["reason"].as_str().unwrap();
        assert!(
            why.contains("Cloud files work only on drives formatted as NTFS"),
            "{probe}"
        );
        eprintln!("NOTE: the build folder is not on NTFS ({why}); the rest needs an NTFS drive");
        let _ = std::fs::remove_dir_all(&base);
        return;
    }
    let r = c
        .ui_call("location.set", json!({"path": base.join("busy")}))
        .await
        .unwrap();
    assert_eq!(r["ok"], false);
    assert!(r["reason"].as_str().unwrap().contains("not empty"), "{r}");
    if cfg!(windows) {
        let r = c.ui_call("location.check", json!({"path": "C:\\"})).await.unwrap();
        assert!(r["reason"].as_str().unwrap().contains("not the whole drive"), "{r}");
    }
    // The current folder: nothing to change.
    let r = c.ui_call("location.set", json!({"path": d.root()})).await.unwrap();
    assert_eq!((r["ok"].clone(), r["changed"].clone()), (json!(true), json!(false)));
    // A new folder: written down for the next start.
    let chosen = base.join("Synclone");
    let r = c.ui_call("location.set", json!({"path": chosen})).await.unwrap();
    assert_eq!(
        (r["ok"].clone(), r["changed"].clone()),
        (json!(true), json!(true)),
        "{r}"
    );
    assert!(chosen.is_dir());
    assert_eq!(
        synclone_daemon::chosen_location(&d.config.state_dir),
        Some(chosen.clone())
    );
    // The service then starts again on it, in its own process (D-039):
    // `run` returns, and `run_from_env` starts it with the chosen folder.
    // This test's service runs from an explicit config, so do that here.
    let t = std::time::Instant::now();
    while synclone_app::daemon::is_running(c).await {
        assert!(
            t.elapsed() < std::time::Duration::from_secs(20),
            "the service never let go"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let mut again = d.config.clone();
    again.sync_root = chosen.clone();
    let restarted = synclone_daemon::Daemon::start(again).await.expect("starts again");
    tokio::spawn(restarted.clone().run());
    synclone_app::daemon::wait_for_folder(c, &chosen.display().to_string())
        .await
        .expect("answers from the chosen folder");
    // Once a cloud is added it stays where it is.
    c.add_drive(
        json!({"type": "alias", "name": "Cloud", "params": {"remote": d.cloud().display().to_string()}}),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        c.ui_call("settings.get", json!({})).await.unwrap()["sync_root_can_change"],
        false
    );
    let err = c
        .ui_call("location.set", json!({"path": base.join("Other")}))
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("only before the first cloud"), "{err:#}");
    let _ = std::fs::remove_dir_all(&base);
}

/// N7 of the 6 Dec retest: "Downloaded Deck Photos/PXL_....jpg" could be
/// either drive, since both have a Deck Photos folder. Every line the
/// Recent activity window shows names its cloud drive; the file's size is
/// under the entry, not in the line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recent_activity_lines_name_their_cloud_drive() {
    let d = daemon().await;
    let c = &d.client;
    let mut folders = Vec::new();
    for name in ["OneDrive_test", "Drime_test"] {
        let cloud = d.cloud().join(name);
        std::fs::create_dir_all(cloud.join("Deck Photos")).unwrap();
        let added = c
            .add_drive(
                json!({"type": "alias", "name": name, "params": {"remote": cloud.display().to_string()}}),
                &mut |_| {},
            )
            .await
            .unwrap();
        folders.push(std::path::PathBuf::from(added["folder"].as_str().unwrap()));
    }
    c.ui_call("sync", json!({})).await.unwrap();
    for f in &folders {
        std::fs::create_dir_all(f.join("Deck Photos")).unwrap();
        std::fs::write(f.join("Deck Photos").join("photo.jpg"), vec![1u8; 2048]).unwrap();
    }
    let lines = || async {
        c.ui_call("activity", json!({"limit": 200}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    };
    wait_for("both uploads in Recent activity", 40, || async {
        let l = lines().await;
        ["OneDrive_test", "Drime_test"].iter().all(|n| {
            l.iter()
                .any(|a| a["line"] == format!("{n}: Uploaded Deck Photos/photo.jpg"))
        })
    })
    .await;
    for a in lines().await {
        let line = a["line"].as_str().unwrap();
        if let Some(drive) = a["drive"].as_str() {
            assert!(line.contains(drive), "{line:?} does not name {drive}");
            assert_eq!(line.matches(drive).count(), 1, "{line:?} names it twice");
        }
        assert!(!line.contains("bytes") && !line.contains(" KB"), "a size in {line:?}");
        if a["message"] == "Uploaded Deck Photos/photo.jpg" {
            assert_eq!(a["details"], "Size: 2.00 KB (2,048 bytes)");
        }
    }
}

/// N6 and N5 of the 6 Dec retest. A copy for everyone was uninstalled from
/// another account while a person's Synclone was running: `rclone.exe`
/// stayed in Program Files, and `state.db-shm` and `state.db-wal` in that
/// person's data folder, because both programs were still running when
/// the files were deleted. And after an uninstall that deletes the
/// settings, an empty data folder stayed.
///
/// Here a program runs from the install folder, as the other person's
/// rclone did, and holds a file of the data folder open. With the box
/// ticked the uninstall stops it, waits until it has exited, and leaves
/// neither the files nor the empty folder.
#[cfg(windows)]
#[test]
fn uninstall_stops_what_runs_from_the_install_folder_and_leaves_no_empty_data_folder() {
    use std::process::{Command, Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("Program Files").join("Synclone");
    let state = tmp.path().join("state");
    std::fs::create_dir_all(&install).unwrap();
    std::fs::create_dir_all(state.join("logs")).unwrap();
    std::fs::write(state.join("state.db"), b"db").unwrap();
    std::fs::write(state.join("logs").join("daemon.log"), b"log").unwrap();
    std::fs::write(tmp.path().join("rclone.conf"), "[x]\ntype = alias\n").unwrap();
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::fs::copy(
        std::path::Path::new(&sys).join(r"System32\cmd.exe"),
        install.join("rclone.exe"),
    )
    .unwrap();
    // Waits for ever on its input, with state.db-wal open for writing.
    let mut left_running = Command::new(install.join("rclone.exe"))
        .args(["/d", "/c", "pause"])
        .stdin(Stdio::piped())
        .stdout(std::fs::File::create(state.join("state.db-wal")).unwrap())
        .spawn()
        .unwrap();
    let uninstall = |extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_Synclone"))
            .arg("--uninstall")
            .args(extra)
            .env(
                "SYNCLONE_SOCKET",
                format!(r"\.\pipe\synclone-app-n6-{}", std::process::id()),
            )
            .env("SYNCLONE_STATE_DIR", &state)
            .env("SYNCLONE_ROOT", tmp.path().join("root"))
            .env("SYNCLONE_RCLONE_CONFIG", tmp.path().join("rclone.conf"))
            .env("RCLONE_CONFIG", tmp.path().join("rclone.conf"))
            .env("SYNCLONE_PROVIDER", "stub")
            .env("SYNCLONE_SYNC_ROOT_ACCOUNT", format!("test-{}-n6", std::process::id()))
            .env("SYNCLONE_UNINSTALL_PROGRAM_DIR", &install)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    let log = uninstall(&["--delete-data"]);
    let exited = left_running.try_wait().unwrap().is_some();
    if !exited {
        let _ = left_running.kill();
    }
    let _ = left_running.wait();
    assert!(exited, "the program in the install folder was left running: {log}");
    std::fs::remove_file(install.join("rclone.exe")).expect("its file can be deleted");
    std::fs::remove_dir(&install).expect("and the install folder");
    assert!(
        !state.exists(),
        "the data folder is gone, not left empty: {:?}\n{log}",
        std::fs::read_dir(&state).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
    );
    assert!(tmp.path().join("rclone.conf").exists(), "sign-ins kept");

    // With something recovered in it, the folder stays, with only that.
    std::fs::create_dir_all(state.join("Recovered")).unwrap();
    std::fs::write(state.join("Recovered").join("kept.txt"), b"recovered").unwrap();
    std::fs::write(state.join("state.db"), b"db").unwrap();
    uninstall(&["--delete-data"]);
    let left: Vec<_> = std::fs::read_dir(&state)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(left, ["Recovered"]);
    assert_eq!(
        std::fs::read(state.join("Recovered").join("kept.txt")).unwrap(),
        b"recovered"
    );
    // An empty Recovered folder is nothing to keep.
    std::fs::remove_file(state.join("Recovered").join("kept.txt")).unwrap();
    uninstall(&["--delete-data"]);
    assert!(!state.exists());
}
