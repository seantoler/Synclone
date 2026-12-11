//! Remove a drive (D-061): nothing in the cloud is touched, the name is
//! free again, unsynced files block it or go to Recovered, downloaded
//! files go to the Recycle Bin, the drive's Trash entries are dropped, the
//! sign-in goes only if Synclone made it. And the account each drive is
//! signed in to, and a new drive whose cloud shows nothing at all.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Map;
use synclone_core::db::Db;
use synclone_core::oauth::OAuthClient;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::config_flow::Answer;
use synclone_rclone::{MockRclone, RcloneApi};

struct W {
    tmp: tempfile::TempDir,
    mock: MockRclone,
    stub: Arc<StubProvider>,
    eng: Arc<Engine>,
}

fn world() -> W {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    let stub = Arc::new(StubProvider::new(
        tmp.path().join("Synclone"),
        tmp.path().join("recycle"),
    ));
    let eng = Engine::new(
        Arc::new(Db::open(&tmp.path().join("state.db")).unwrap()),
        Arc::new(mock.clone()) as Arc<dyn RcloneApi>,
        stub.clone(),
        Arc::new(TestClock::new(1_000_000)),
        EngineSettings {
            google_client: Some(OAuthClient {
                client_id: "111-fake.apps.googleusercontent.com".into(),
                client_secret: "GOCSPX-fake-secret".into(),
            }),
            ..Default::default()
        },
        tmp.path().join("state"),
    );
    W { tmp, mock, stub, eng }
}

/// Add Google Drive through the wizard's flow (a browser sign-in the mock
/// approves), named `name`.
async fn add(w: &W, name: &str) -> Drive {
    let approver = {
        let mock = w.mock.clone();
        tokio::spawn(async move {
            for _ in 0..200 {
                if mock.oauth_pending().is_some() {
                    mock.complete_oauth(true);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("no sign-in was started");
        })
    };
    let d = w
        .eng
        .add_drive(
            "drive",
            Some(name),
            Map::new(),
            "",
            &mut |_| Answer::Cancel,
            &mut |_| {},
        )
        .await
        .unwrap();
    approver.await.unwrap();
    d
}

fn fs(d: &Drive) -> String {
    format!("{}:", d.remote_name)
}

fn rp(s: &str) -> RelPath {
    RelPath::new(s).unwrap()
}

fn cloud(w: &W, d: &Drive) -> BTreeMap<String, Vec<u8>> {
    w.mock
        .store(&fs(d))
        .files
        .iter()
        .map(|(k, v)| (k.clone(), (*v.data).clone()))
        .collect()
}

fn recycled(w: &W) -> Vec<Vec<u8>> {
    let mut v = Vec::new();
    let mut stack = vec![w.stub.recycle_dir().to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                v.push(std::fs::read(e.path()).unwrap());
            }
        }
    }
    v
}

fn non_config_calls(w: &W) -> Vec<String> {
    w.mock
        .calls()
        .into_iter()
        .filter(|c| !c.starts_with("config/") && c != "account" && c != "core/version")
        .collect()
}

/// A drive with a downloaded file, a cloud-only file and an entry waiting
/// in Synclone's Trash.
async fn drive_with_everything(w: &W, name: &str) -> Drive {
    let d = add(w, name).await;
    w.mock.put(&fs(&d), "downloaded.txt", b"downloaded here");
    w.mock.put(&fs(&d), "folder/cloud only.txt", b"only in the cloud");
    w.mock.put(&fs(&d), "deleted here.txt", b"in Synclone's Trash");
    w.eng.sync_drive_now(d.id).await.unwrap();
    w.eng
        .handle_event(ProviderEvent::HydrationRequested {
            drive: d.id,
            path: rp("downloaded.txt"),
        })
        .unwrap();
    w.eng.run_until_idle(true, 20).await.unwrap();
    assert!(w.stub.path_of(&d, &rp("downloaded.txt")).is_file());
    std::fs::remove_file(format!(
        "{}.sclstub",
        w.stub.path_of(&d, &rp("deleted here.txt")).display()
    ))
    .unwrap();
    w.eng.sync_drive_now(d.id).await.unwrap();
    assert_eq!(w.eng.trash_list().unwrap().len(), 1);
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_a_drive_touches_nothing_in_the_cloud_and_frees_its_name() {
    let w = world();
    let d = drive_with_everything(&w, "Google Drive").await;
    let in_cloud = cloud(&w, &d);
    let folder = w.stub.path_of(&d, &RelPath::root());
    let preview = w.eng.remove_preview(d.id).unwrap();
    assert_eq!(preview.trash, 1);
    assert!(preview.unsynced.is_empty(), "{:?}", preview.unsynced);
    assert!(preview.deletes_sign_in, "Synclone made this sign-in");
    let writes = w.mock.remote_write_calls();
    let before = non_config_calls(&w).len();
    let r = w.eng.remove_drive(d.id, false).await.unwrap();
    // Not one call to the cloud, read or write: only rclone's config.
    assert_eq!(w.mock.remote_write_calls(), writes);
    assert_eq!(
        non_config_calls(&w)[before..],
        [] as [String; 0],
        "calls to the cloud while removing"
    );
    assert_eq!(cloud(&w, &d), in_cloud, "the cloud is exactly as it was");
    // The downloaded file is in the Recycle Bin, the folder is gone.
    assert_eq!(r.recycled, 1);
    assert!(recycled(&w).contains(&b"downloaded here".to_vec()));
    assert!(!folder.exists(), "the drive's folder is gone");
    // Its Trash entry is dropped; the file is still in the cloud.
    assert_eq!(r.trash_dropped, 1);
    assert!(w.eng.trash_list().unwrap().is_empty());
    assert!(in_cloud.contains_key("deleted here.txt"));
    // The drive and the sign-in Synclone made are gone.
    assert!(w.eng.drives().unwrap().is_empty());
    assert!(r.deleted_sign_in);
    assert!(!w.mock.list_remotes().await.unwrap().contains(&d.remote_name));
    // Added again with the same name: that exact name, and it works.
    let again = add(&w, "Google Drive").await;
    assert_eq!(again.display_name, "Google Drive", "no \" 2\"");
    assert_eq!(again.remote_name, d.remote_name, "the sign-in's name is free again too");
    w.mock.put(&fs(&again), "after.txt", b"after");
    w.eng.sync_drive_now(again.id).await.unwrap();
    assert!(w.stub.local_status(&again, &rp("after.txt")).unwrap() == LocalStatus::Placeholder);
    assert!(w.stub.local_status(&again, &rp("downloaded.txt")).unwrap() == LocalStatus::Placeholder);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsynced_files_block_removal_until_kept_in_recovered() {
    let w = world();
    let d = drive_with_everything(&w, "Google Drive").await;
    // An edit and a new file, neither uploaded (the drive is paused).
    w.eng.set_paused(d.id, true).unwrap();
    let edited = w.stub.path_of(&d, &rp("downloaded.txt"));
    std::fs::write(&edited, b"edited here, not uploaded").unwrap();
    let new = w.stub.path_of(&d, &rp("folder/new here.txt"));
    std::fs::write(&new, b"new here, never uploaded").unwrap();
    for p in ["downloaded.txt", "folder/new here.txt"] {
        w.eng
            .handle_event(ProviderEvent::LocalModified {
                drive: d.id,
                path: rp(p),
            })
            .unwrap();
    }
    let preview = w.eng.remove_preview(d.id).unwrap();
    assert_eq!(preview.unsynced, vec![rp("downloaded.txt"), rp("folder/new here.txt")]);
    let in_cloud = cloud(&w, &d);
    let e = w.eng.remove_drive(d.id, false).await.unwrap_err().to_string();
    assert!(e.contains("not uploaded yet"), "{e}");
    // Refused: nothing changed.
    let still = w.eng.drive(d.id).unwrap();
    assert_eq!(still.state, DriveState::Connected);
    assert_eq!(std::fs::read(&edited).unwrap(), b"edited here, not uploaded");
    assert_eq!(std::fs::read(&new).unwrap(), b"new here, never uploaded");
    // Kept in Recovered: both files there, and in the Recycle Bin too.
    let r = w.eng.remove_drive(d.id, true).await.unwrap();
    let dir = r.recovered.clone().unwrap();
    assert!(
        dir.starts_with(w.tmp.path().join("state").join("Recovered")),
        "{}",
        dir.display()
    );
    assert_eq!(
        std::fs::read(dir.join("downloaded.txt")).unwrap(),
        b"edited here, not uploaded"
    );
    assert_eq!(
        std::fs::read(dir.join("folder").join("new here.txt")).unwrap(),
        b"new here, never uploaded"
    );
    assert_eq!(r.kept_in_recovered, 2);
    let bin = recycled(&w);
    assert!(bin.contains(&b"edited here, not uploaded".to_vec()));
    assert!(bin.contains(&b"new here, never uploaded".to_vec()));
    assert_eq!(cloud(&w, &d), in_cloud, "the cloud is exactly as it was");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_made_outside_synclone_is_kept_and_does_not_come_back_as_a_drive() {
    let w = world();
    w.mock.add_remote("mine");
    w.mock.put("mine:", "a.txt", b"a");
    let added = w.eng.import_remotes().await.unwrap();
    assert_eq!(added.len(), 1);
    let d = added[0].clone();
    w.eng.sync_drive_now(d.id).await.unwrap();
    assert!(!w.eng.remove_preview(d.id).unwrap().deletes_sign_in);
    let writes = w.mock.remote_write_calls();
    let r = w.eng.remove_drive(d.id, false).await.unwrap();
    assert_eq!(w.mock.remote_write_calls(), writes);
    assert!(!r.deleted_sign_in);
    assert!(
        w.mock.list_remotes().await.unwrap().contains(&"mine".to_string()),
        "the user's own sign-in stays"
    );
    assert!(
        w.eng.import_remotes().await.unwrap().is_empty(),
        "not imported again at the next start"
    );
    assert!(w.eng.drives().unwrap().is_empty());
    // It can still be chosen again.
    let back = w.eng.connect_remote("mine", None).await.unwrap();
    assert_eq!(back.display_name, "mine");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnected_drive_can_be_removed_and_its_kept_files_go_to_the_recycle_bin() {
    let w = world();
    let d = drive_with_everything(&w, "Google Drive").await;
    w.eng.disconnect(d.id, false).await.unwrap();
    assert!(w.stub.path_of(&d, &rp("downloaded.txt")).is_file());
    let in_cloud = cloud(&w, &d);
    let writes = w.mock.remote_write_calls();
    let r = w.eng.remove_drive(d.id, false).await.unwrap();
    assert_eq!(w.mock.remote_write_calls(), writes);
    assert_eq!(cloud(&w, &d), in_cloud);
    assert_eq!(r.recycled, 1);
    assert!(recycled(&w).contains(&b"downloaded here".to_vec()));
    assert!(!w.stub.path_of(&d, &RelPath::root()).exists());
    assert_eq!(add(&w, "Google Drive").await.display_name, "Google Drive");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_drive_shows_the_account_it_is_signed_in_to() {
    let w = world();
    w.mock.add_remote("mine");
    w.mock.set_account("mine", "someone@example.com");
    let d = w.eng.connect_remote("mine", Some("Mine")).await.unwrap();
    let a = w.eng.account_of(&d).unwrap();
    assert_eq!((a.name.as_str(), a.kind.as_str()), ("someone@example.com", "email"));
    // A question that fails keeps the last answer.
    w.mock.set_offline(true);
    assert_eq!(
        w.eng.refresh_account(&d).await.unwrap().unwrap().name,
        "someone@example.com"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drive_whose_cloud_suddenly_shows_nothing_says_so_until_there_is_something() {
    let w = world();
    w.mock.add_remote("mine");
    // A new, empty drive expects nothing: nothing is said.
    let d = w.eng.connect_remote("mine", Some("Mine")).await.unwrap();
    w.eng.sync_drive_now(d.id).await.unwrap();
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), None);
    w.mock.put("mine:", "a.txt", b"a");
    w.mock.put("mine:", "f/b.txt", b"b");
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), None);
    // The sign-in now sees nothing at all, as one for another account would.
    w.mock.remove("mine:", "a.txt");
    w.mock.remove("mine:", "f/b.txt");
    w.mock.remove("mine:", "f");
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), Some(2));
    // Said until anything shows again.
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), Some(2));
    w.mock.put("mine:", "back.txt", b"back");
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), None);
    // Or until the user says they emptied it.
    w.mock.remove("mine:", "back.txt");
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), Some(1));
    w.eng.emptied_on_purpose(d.id).unwrap();
    assert_eq!(w.eng.shows_nothing(&d).unwrap(), None);
    w.eng.poll_drive(d.id).await.unwrap();
    assert_eq!(
        w.eng.shows_nothing(&d).unwrap(),
        None,
        "not said again for the same emptiness"
    );
}
