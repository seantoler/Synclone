//! Engine behaviour beyond the conflict table: trash queue lifecycle,
//! pin/free recursion, drive lifecycle, debounce, backoff, ignore list,
//! unsyncable names, remote renames.

mod common;
use common::*;
use synclone_core::provider::NameRules;
use synclone_core::*;
use synclone_rclone::ErrorKind;

// ---------------------------------------------------------------- trash

#[tokio::test]
async fn local_delete_goes_to_trash_and_nothing_is_sent() {
    let h = harness().await;
    h.put("a.txt", b"hello");
    h.sync().await;
    h.open("a.txt").await;
    h.mock.clear_calls();
    std::fs::remove_file(h.local("a.txt")).unwrap();
    h.sync().await;
    assert_eq!(h.mock.remote_write_calls(), 0, "no remote write or delete");
    assert_eq!(h.remote("a.txt").unwrap(), b"hello");
    let t = h.eng.trash_list().unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].size, 5);
    assert_eq!(h.eng.trash_summary().unwrap().total_size, 5);
}

#[tokio::test]
async fn trash_restore_brings_back_placeholder() {
    let h = harness().await;
    h.put("a.txt", b"hello");
    h.sync().await;
    std::fs::remove_file(h.local("a.txt.sclstub")).unwrap();
    h.sync().await;
    let id = h.eng.trash_list().unwrap()[0].id;
    h.eng.restore_trash(id, None).unwrap();
    assert!(h.is_placeholder("a.txt"));
    assert!(h.eng.trash_list().unwrap().is_empty());
    h.sync().await;
    assert!(h.is_placeholder("a.txt"));
    assert_eq!(h.remote("a.txt").unwrap(), b"hello");
}

#[tokio::test]
async fn empty_trash_deletes_from_cloud() {
    let h = harness().await;
    h.put("a.txt", b"hello");
    h.put("b.txt", b"world");
    h.sync().await;
    std::fs::remove_file(h.local("a.txt.sclstub")).unwrap();
    h.sync().await;
    let s = h.eng.request_empty_trash().unwrap();
    assert_eq!((s.count, s.total_size), (1, 5));
    h.eng.run_until_idle(true, 10).await.unwrap();
    assert!(h.remote("a.txt").is_none());
    assert_eq!(h.remote("b.txt").unwrap(), b"world");
    assert!(h.item("a.txt").is_none());
    assert_eq!(h.eng.db.trash(None).unwrap()[0].status, "emptied");
    h.sync().await;
    assert_eq!(h.status("a.txt"), LocalStatus::Absent, "stays gone");
}

#[tokio::test]
async fn empty_trash_keeps_file_changed_after_delete() {
    let h = harness().await;
    h.put("a.txt", b"hello");
    h.sync().await;
    std::fs::remove_file(h.local("a.txt.sclstub")).unwrap();
    h.sync().await;
    // Changed remotely but not yet polled.
    h.put("a.txt", b"newer content");
    h.eng.request_empty_trash().unwrap();
    h.eng.run_until_idle(true, 10).await.unwrap();
    assert_eq!(h.remote("a.txt").unwrap(), b"newer content", "not deleted");
    assert!(h.is_placeholder("a.txt"), "restored");
    assert_eq!(h.mock.count("operations/deletefile"), 0);
}

#[tokio::test]
async fn folder_trash_purges_when_unchanged() {
    let h = harness().await;
    h.put("dir/a.txt", b"1");
    h.put("dir/sub/b.txt", b"2");
    h.put("keep.txt", b"3");
    h.sync().await;
    std::fs::remove_dir_all(h.local("dir")).unwrap();
    h.sync().await;
    let t = h.eng.trash_list().unwrap();
    assert_eq!(t.len(), 1, "one entry for the folder");
    assert!(t[0].is_dir);
    assert_eq!(h.mock.remote_write_calls(), 0);
    h.eng.request_empty_trash().unwrap();
    h.eng.run_until_idle(true, 10).await.unwrap();
    assert_eq!(h.mock.count("operations/purge"), 1);
    assert!(!h.mock.exists(FS, "dir"));
    assert_eq!(h.remote("keep.txt").unwrap(), b"3");
}

#[tokio::test]
async fn folder_trash_keeps_new_and_changed_files() {
    let h = harness().await;
    h.put("dir/a.txt", b"1");
    h.put("dir/b.txt", b"2");
    h.sync().await;
    std::fs::remove_dir_all(h.local("dir")).unwrap();
    h.sync().await;
    h.put("dir/b.txt", b"changed");
    h.put("dir/new.txt", b"new");
    h.eng.request_empty_trash().unwrap();
    h.eng.run_until_idle(true, 10).await.unwrap();
    assert_eq!(h.mock.count("operations/purge"), 0, "no purge over unseen data");
    assert!(h.remote("dir/a.txt").is_none(), "unchanged file deleted");
    assert_eq!(h.remote("dir/b.txt").unwrap(), b"changed");
    assert_eq!(h.remote("dir/new.txt").unwrap(), b"new");
    h.sync().await;
    assert!(h.is_placeholder("dir/b.txt"));
    assert!(h.is_placeholder("dir/new.txt"));
    assert_eq!(h.status("dir/a.txt"), LocalStatus::Absent);
}

#[tokio::test]
async fn deleting_never_uploaded_file_is_plain_local_delete() {
    let h = harness().await;
    h.sync().await;
    h.write_local("draft.txt", b"x");
    // Deleted before the debounce let it upload.
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("draft.txt"),
        })
        .unwrap();
    std::fs::remove_file(h.local("draft.txt")).unwrap();
    h.sync().await;
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert!(h.remote("draft.txt").is_none());
    assert!(h.item("draft.txt").is_none());
}

// ---------------------------------------------------------------- pin / free

#[tokio::test]
async fn pin_folder_downloads_recursively_and_new_children_follow() {
    let h = harness().await;
    h.put("music/a.mp3", b"a");
    h.put("music/album/b.mp3", b"bb");
    h.put("music/album/deep/c.mp3", b"ccc");
    h.put("other.txt", b"o");
    h.sync().await;
    h.eng
        .handle_event(ProviderEvent::PinRequested {
            drive: h.d.id,
            path: rp("music"),
            recursive: true,
        })
        .unwrap();
    h.eng.run_until_idle(true, 20).await.unwrap();
    assert_eq!(h.read_local("music/a.mp3").unwrap(), b"a");
    assert_eq!(h.read_local("music/album/b.mp3").unwrap(), b"bb");
    assert_eq!(h.read_local("music/album/deep/c.mp3").unwrap(), b"ccc");
    assert!(h.is_placeholder("other.txt"));
    // New remote children of a pinned folder download automatically.
    h.put("music/album/new.mp3", b"new");
    h.put("music/newdir/x.mp3", b"x");
    h.sync().await;
    assert_eq!(h.read_local("music/album/new.mp3").unwrap(), b"new");
    assert_eq!(h.read_local("music/newdir/x.mp3").unwrap(), b"x");
}

#[tokio::test]
async fn free_folder_recursively_keeps_dirty_files() {
    let h = harness().await;
    h.put("d/a.txt", b"a");
    h.put("d/s/b.txt", b"b");
    h.sync().await;
    h.eng.pin(h.d.id, &rp("d"), true).await.unwrap();
    h.eng.run_until_idle(true, 20).await.unwrap();
    assert_eq!(h.read_local("d/s/b.txt").unwrap(), b"b");
    h.write_local("d/a.txt", b"unsynced edit");
    let kept = h.eng.free(h.d.id, &rp("d"), true).unwrap();
    assert_eq!(kept, vec![rp("d/a.txt")]);
    assert!(h.is_placeholder("d/s/b.txt"));
    assert_eq!(h.read_local("d/a.txt").unwrap(), b"unsynced edit");
    assert_eq!(h.remote("d/s/b.txt").unwrap(), b"b", "cloud copy untouched");
    // Free does not unpin-and-redownload: a later sync leaves it freed.
    h.sync().await;
    assert!(h.is_placeholder("d/s/b.txt"));
    assert_eq!(h.remote("d/a.txt").unwrap(), b"unsynced edit", "the edit still uploads");
}

#[tokio::test]
async fn downloads_stay_until_freed() {
    let h = harness().await;
    h.put("a.txt", b"x");
    h.sync().await;
    h.open("a.txt").await;
    for _ in 0..3 {
        h.sync().await;
    }
    assert_eq!(h.read_local("a.txt").unwrap(), b"x");
}

// ---------------------------------------------------------------- uploads

#[tokio::test]
async fn new_local_files_and_folders_upload() {
    let h = harness().await;
    h.sync().await;
    std::fs::create_dir_all(h.local("new/empty")).unwrap();
    h.write_local("new/file.txt", b"data");
    h.sync().await;
    assert_eq!(h.remote("new/file.txt").unwrap(), b"data");
    assert!(h.mock.exists(FS, "new/empty"), "empty folder created remotely");
    assert!(!h.item("new/file.txt").unwrap().dirty);
}

#[tokio::test]
async fn ignored_files_are_never_uploaded() {
    let h = harness().await;
    h.sync().await;
    for n in [
        "~$doc.docx",
        "x.tmp",
        ".DS_Store",
        "Thumbs.db",
        "dl.crdownload",
        "desktop.ini",
        ".~lock.a.odt#",
    ] {
        h.write_local(n, b"junk");
    }
    h.write_local("real.txt", b"ok");
    h.sync().await;
    let files: Vec<_> = h.mock.store(FS).files.keys().cloned().collect();
    assert_eq!(files, vec!["real.txt"]);
}

#[tokio::test]
async fn local_changes_are_debounced() {
    let h = harness().await;
    h.sync().await;
    h.write_local("a.txt", b"1");
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("a.txt"),
        })
        .unwrap();
    h.clock.advance(1_000);
    h.write_local("a.txt", b"12");
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("a.txt"),
        })
        .unwrap();
    h.clock.advance(2_500);
    h.eng.run_due().await.unwrap();
    assert!(h.remote("a.txt").is_none(), "less than 3 s since the last change");
    h.clock.advance(600);
    h.eng.run_due().await.unwrap();
    assert_eq!(h.remote("a.txt").unwrap(), b"12");
    assert_eq!(h.mock.count("operations/copyfile"), 1, "one upload for two edits");
}

#[tokio::test]
async fn open_file_is_not_uploaded_until_closed() {
    let h = harness().await;
    h.sync().await;
    h.write_local("big.wav", b"partial");
    h.stub.set_open(h.d.id, &rp("big.wav"), true);
    h.sync().await;
    assert!(h.remote("big.wav").is_none());
    h.write_local("big.wav", b"complete file");
    h.stub.set_open(h.d.id, &rp("big.wav"), false);
    h.sync().await;
    assert_eq!(h.remote("big.wav").unwrap(), b"complete file");
}

#[tokio::test]
async fn failed_upload_is_retried_with_backoff_not_dropped() {
    let h = harness().await;
    h.sync().await;
    h.mock.fail_next("operations/copyfile", ErrorKind::RateLimited, 2);
    h.write_local("a.txt", b"x");
    h.eng.scan_drive(h.d.id).unwrap();
    h.clock.advance(3_100);
    h.eng.run_due().await.unwrap();
    let ops = h.eng.db.ops(Some("pending")).unwrap();
    assert_eq!(ops.len(), 1, "kept in the journal");
    let first_delay = ops[0].not_before - h.clock.now_ms();
    assert!(first_delay >= 8_000, "rate limits back off longer: {first_delay}");
    h.clock.advance(first_delay);
    h.eng.run_due().await.unwrap();
    let ops = h.eng.db.ops(Some("pending")).unwrap();
    let second_delay = ops[0].not_before - h.clock.now_ms();
    assert!(
        second_delay > first_delay,
        "exponential: {second_delay} > {first_delay}"
    );
    h.clock.advance(second_delay);
    h.eng.run_due().await.unwrap();
    assert_eq!(h.remote("a.txt").unwrap(), b"x");
    assert!(h.eng.db.ops(None).unwrap().is_empty());
}

#[tokio::test]
async fn failed_listing_deletes_nothing() {
    let h = harness().await;
    h.put("a/x.txt", b"1");
    h.put("b/y.txt", b"2");
    h.sync().await;
    let before = h.eng.db.count_items(h.d.id).unwrap();
    h.mock.fail_next("operations/list", ErrorKind::Network, 1);
    assert!(h.eng.poll_drive(h.d.id).await.is_err());
    assert_eq!(h.eng.db.count_items(h.d.id).unwrap(), before);
    assert!(h.is_placeholder("a/x.txt"));
}

// ---------------------------------------------------------------- remote index

#[tokio::test]
async fn remote_rename_detected_by_id_keeps_downloaded_copy() {
    let h = harness().await;
    h.put("folder/song.mp3", b"audio");
    h.sync().await;
    h.open("folder/song.mp3").await;
    h.mock.clear_calls();
    h.mock.rename(FS, "folder", "renamed");
    h.sync().await;
    assert_eq!(h.read_local("renamed/song.mp3").unwrap(), b"audio");
    assert_eq!(h.status("folder"), LocalStatus::Absent);
    assert_eq!(h.mock.count("operations/copyfile"), 0, "no re-download");
    assert_eq!(h.item("renamed/song.mp3").unwrap().local_state, LocalState::Downloaded);
}

#[tokio::test]
async fn unsyncable_names_are_listed_not_synced() {
    let mock = synclone_rclone::MockRclone::new();
    let h = harness_with(mock, None).await;
    // Rebuild with Windows rules on the provider.
    drop(h);
    let tmp = tempfile::tempdir().unwrap();
    let mock = synclone_rclone::MockRclone::new();
    mock.add_remote("r");
    let stub = std::sync::Arc::new(
        synclone_provider_stub::StubProvider::new(tmp.path().join("root"), tmp.path().join("rec"))
            .with_rules(NameRules::WINDOWS),
    );
    let db = std::sync::Arc::new(synclone_core::db::Db::open_in_memory().unwrap());
    let eng = Engine::new(
        db,
        std::sync::Arc::new(mock.clone()),
        stub.clone(),
        std::sync::Arc::new(TestClock::new(0)),
        EngineSettings::default(),
        tmp.path().join("state"),
    );
    let d = eng.connect_remote("r", None).await.unwrap();
    mock.put(FS, "ok.txt", b"1");
    mock.put(FS, "bad:name.txt", b"2");
    mock.put(FS, "CON.txt", b"3");
    mock.put(FS, "Case.txt", b"4");
    mock.put(FS, "case.txt", b"5");
    eng.sync_drive_now(d.id).await.unwrap();
    let bad: Vec<String> = eng
        .db
        .unsyncable_items(d.id)
        .unwrap()
        .into_iter()
        .map(|i| i.path.as_str().to_string())
        .collect();
    assert_eq!(bad, vec!["CON.txt", "Case.txt", "bad:name.txt", "case.txt"]);
    assert_eq!(stub.local_status(&d, &rp("ok.txt")).unwrap(), LocalStatus::Placeholder);
    assert_eq!(stub.local_status(&d, &rp("Case.txt")).unwrap(), LocalStatus::Absent);
    assert_eq!(mock.store(FS).files.len(), 5, "remote files are never renamed");
}

// ---------------------------------------------------------------- drives

/// Disconnect keeps what is on this computer, in place (the owner's rule
/// of 29 Nov, item 12; D-037): downloaded files and unsynced edits stay as
/// ordinary files in the drive's folder, cloud-only placeholders go, and
/// nothing at all is sent to the cloud.
#[tokio::test]
async fn disconnect_issues_zero_remote_calls_and_keeps_local_files() {
    let h = harness().await;
    h.put("a.txt", b"1");
    h.put("d/b.txt", b"2");
    h.put("d/c.txt", b"3");
    h.sync().await;
    h.open("a.txt").await;
    std::fs::remove_file(h.local("d/b.txt.sclstub")).unwrap();
    h.sync().await;
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    h.mock.clear_calls();
    h.eng.disconnect(h.d.id, false).await.unwrap();
    assert_eq!(h.mock.remote_write_calls(), 0, "calls: {:?}", h.mock.calls());
    assert!(
        h.mock.calls().is_empty(),
        "no remote calls at all: {:?}",
        h.mock.calls()
    );
    assert!(h.stub.drive_dir(&h.d).exists(), "the folder stays");
    assert_eq!(
        h.read_local("a.txt").as_deref(),
        Some(&b"1"[..]),
        "downloaded file kept"
    );
    assert!(!h.local("d/c.txt.sclstub").exists(), "cloud-only placeholder removed");
    assert_eq!(h.remote("a.txt").unwrap(), b"1");
    assert_eq!(h.remote("d/b.txt").unwrap(), b"2", "trash queue was not emptied");
    assert_eq!(h.eng.drive(h.d.id).unwrap().state, DriveState::Disconnected);
    // Its trash entry waits for the drive to come back.
    assert!(h.eng.trash_list().unwrap().is_empty());
    // Reconnect: everything as it was, no copies, nothing uploaded again.
    h.mock.clear_calls();
    let d = h.eng.connect_remote("r", None).await.unwrap();
    assert_eq!(d.id, h.d.id);
    h.sync().await;
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
    assert!(h.is_placeholder("d/c.txt"));
    assert_eq!(h.read_local("a.txt").as_deref(), Some(&b"1"[..]));
    assert_eq!(h.eng.trash_list().unwrap().len(), 1);
    assert!(h.conflict_copies("").is_empty());
}

/// Item 12: while disconnected, changes on both sides pile up; reconnecting
/// the same cloud and folder applies the usual three-way rules.
#[tokio::test]
async fn reconnecting_resumes_with_the_three_way_rules() {
    let h = harness().await;
    for p in [
        "local-edit.txt",
        "cloud-edit.txt",
        "both.txt",
        "same.txt",
        "deleted-here.txt",
    ] {
        h.put(p, p.as_bytes());
    }
    h.put("ph.txt", b"placeholder");
    h.sync().await;
    for p in [
        "local-edit.txt",
        "cloud-edit.txt",
        "both.txt",
        "same.txt",
        "deleted-here.txt",
    ] {
        h.open(p).await;
    }
    h.write_local("unsynced.txt", b"saved before disconnecting");
    h.eng.disconnect(h.d.id, false).await.unwrap();
    assert_eq!(
        h.read_local("unsynced.txt").as_deref(),
        Some(&b"saved before disconnecting"[..])
    );
    // Meanwhile:
    h.write_local("local-edit.txt", b"edited here");
    h.put("cloud-edit.txt", b"edited in the cloud");
    h.write_local("both.txt", b"both: here");
    h.put("both.txt", b"both: in the cloud");
    h.write_local("added-here.txt", b"new while disconnected");
    std::fs::remove_file(h.local("deleted-here.txt")).unwrap();
    // Back.
    h.eng.reconnect(h.d.id).await.unwrap();
    h.sync().await;
    h.sync().await;
    assert_eq!(
        h.remote("local-edit.txt").unwrap(),
        b"edited here",
        "changed only here: uploaded"
    );
    assert_eq!(
        h.read_local("cloud-edit.txt").unwrap(),
        b"edited in the cloud",
        "changed only there: downloaded"
    );
    assert_eq!(h.read_local("both.txt").unwrap(), b"both: in the cloud");
    assert_eq!(h.conflict_copies("").len(), 1, "changed on both: a conflict copy");
    assert_eq!(h.remote("added-here.txt").unwrap(), b"new while disconnected");
    assert_eq!(h.remote("unsynced.txt").unwrap(), b"saved before disconnecting");
    let trash = h.eng.trash_list().unwrap();
    assert_eq!(trash.len(), 1, "{trash:?}");
    assert_eq!(trash[0].path, rp("deleted-here.txt"));
    assert!(h.remote("deleted-here.txt").is_some(), "only in Synclone's trash");
    assert!(h.is_placeholder("ph.txt"), "placeholders come back");
    assert_eq!(h.read_local("same.txt").unwrap(), b"same.txt");
    let remote_names: Vec<String> = h.mock.store(FS).files.keys().cloned().collect();
    assert_eq!(h.remote_conflict_copies().len(), 1, "no other copies: {remote_names:?}");
}

/// Item 12: a real offline period (the network down, the drive still
/// connected) syncs by the same rules once the network is back.
#[tokio::test]
async fn edits_made_offline_sync_by_the_same_rules_when_back() {
    let h = harness().await;
    for p in ["local-edit.txt", "cloud-edit.txt", "both.txt"] {
        h.put(p, p.as_bytes());
    }
    h.sync().await;
    for p in ["local-edit.txt", "cloud-edit.txt", "both.txt"] {
        h.open(p).await;
    }
    h.mock.set_offline(true);
    h.write_local("local-edit.txt", b"edited offline");
    h.write_local("both.txt", b"both: offline here");
    h.write_local("new.txt", b"new offline");
    h.eng.scan_drive(h.d.id).unwrap();
    let _ = h.eng.run_until_idle(true, 20).await;
    // The cloud changes too, by other means.
    h.mock.set_offline(false);
    h.put("cloud-edit.txt", b"edited in the cloud");
    h.put("both.txt", b"both: in the cloud");
    h.mock.set_offline(true);
    let _ = h.eng.poll_drive(h.d.id).await;
    let _ = h.eng.run_until_idle(true, 20).await;
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    h.mock.set_offline(false);
    h.eng.db.retry_failed(None).unwrap();
    h.sync().await;
    h.sync().await;
    assert_eq!(h.remote("local-edit.txt").unwrap(), b"edited offline");
    assert_eq!(h.read_local("cloud-edit.txt").unwrap(), b"edited in the cloud");
    assert_eq!(h.remote("new.txt").unwrap(), b"new offline");
    assert_eq!(h.read_local("both.txt").unwrap(), b"both: in the cloud");
    assert_eq!(h.conflict_copies("").len(), 1);
    assert_eq!(h.remote_conflict_copies().len(), 1);
}

#[tokio::test]
async fn deleting_drive_folder_is_disconnect_not_delete() {
    let h = harness().await;
    h.put("a.txt", b"1");
    h.put("b/c.txt", b"2");
    h.sync().await;
    h.mock.clear_calls();
    std::fs::remove_dir_all(h.stub.drive_dir(&h.d)).unwrap();
    h.sync().await;
    assert_eq!(h.mock.remote_write_calls(), 0);
    assert!(h.eng.trash_list().unwrap().is_empty(), "nothing in the trash queue");
    assert_eq!(h.eng.drive(h.d.id).unwrap().state, DriveState::Disconnected);
    assert_eq!(h.mock.store(FS).files.len(), 2);
}

#[tokio::test]
async fn import_existing_remotes_and_dedupe_names() {
    let h = harness().await;
    h.mock.add_remote("gdrive");
    h.mock.add_remote("work");
    let added = h.eng.import_remotes().await.unwrap();
    let names: Vec<_> = added.iter().map(|d| d.remote_name.as_str()).collect();
    assert_eq!(names, vec!["gdrive", "work"]);
    assert!(added.iter().all(|d| d.imported));
    assert!(h.eng.import_remotes().await.unwrap().is_empty(), "idempotent");
    assert_eq!(h.eng.unique_display_name("gdrive").unwrap(), "gdrive 2");
    // A forgotten imported remote is not re-imported.
    let w = h.eng.drive_by_name("work").unwrap();
    h.eng.forget_drive(w.id, false).await.unwrap();
    assert!(h.eng.import_remotes().await.unwrap().is_empty());
    assert!(h.mock.list_remotes_sync().contains(&"work".to_string()), "sign-in kept");
}

#[tokio::test]
async fn local_move_whose_source_was_replaced_by_a_cloud_rename_keeps_both() {
    // Found by the property test on macOS CI. A new local file is renamed
    // onto `d/e/f.txt` and back while, in the cloud, a different (synced)
    // file is renamed to `d/e/f.txt`. The journaled local move must not
    // treat the user's file as that cloud file.
    let h = harness().await;
    h.put("d/c.txt", b"cloud file");
    h.sync().await;
    h.open("d/c.txt").await;
    h.write_local("a.txt", b"my new file");
    std::fs::create_dir_all(h.local("d/e")).unwrap();
    std::fs::rename(h.local("a.txt"), h.local("d/e/f.txt")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("a.txt"),
            to: rp("d/e/f.txt"),
        })
        .unwrap();
    h.eng.free(h.d.id, &rp("d/c.txt"), true).unwrap();
    std::fs::rename(h.local("d/e/f.txt"), h.local("a.txt")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("d/e/f.txt"),
            to: rp("a.txt"),
        })
        .unwrap();
    h.mock.rename(FS, "d/c.txt", "d/e/f.txt");
    for _ in 0..3 {
        h.sync().await;
    }
    let contents: Vec<Vec<u8>> = h.mock.store(FS).files.values().map(|o| (*o.data).clone()).collect();
    assert!(
        contents.contains(&b"cloud file".to_vec()),
        "cloud file kept: {:?}",
        h.mock.store(FS).files.keys()
    );
    assert!(contents.contains(&b"my new file".to_vec()), "new file uploaded");
}

// ---------------------------------------------------------------- OS-driven hydration (D-021)

/// Windows fills a placeholder itself when a program opens it. The engine
/// records that as a downloaded copy of the version on record, without
/// transferring anything again, and later cloud changes follow rule 2.
#[tokio::test]
async fn os_hydration_is_recorded_as_a_download() {
    let h = harness().await;
    h.put("doc.txt", b"v1");
    h.sync().await;
    assert!(h.is_placeholder("doc.txt"));
    // What the OS does: the placeholder now has its content.
    std::fs::remove_file(format!(
        "{}{}",
        h.local("doc.txt").display(),
        synclone_provider_stub::STUB_EXT
    ))
    .unwrap();
    std::fs::write(h.local("doc.txt"), b"v1").unwrap();
    let LocalStatus::File(fp) = h.status("doc.txt") else {
        panic!("hydrated")
    };
    h.mock.clear_calls();
    h.eng
        .handle_event(ProviderEvent::Hydrated {
            drive: h.d.id,
            path: rp("doc.txt"),
            size: fp.size,
            mtime_ns: fp.mtime_ns,
            by: None,
            explicit: None,
        })
        .unwrap();
    h.eng.run_until_idle(true, 20).await.unwrap();
    let it = h.item("doc.txt").unwrap();
    assert_eq!(it.local_state, LocalState::Downloaded);
    assert_eq!(it.local_base, Some(fp));
    assert!(it.synced.is_some());
    assert_eq!(h.mock.count("operations/copyfile"), 0, "nothing transferred again");
    assert_eq!(h.mock.remote_write_calls(), 0);
    // Rule 2 now applies: a cloud edit replaces the clean local copy.
    h.put("doc.txt", b"version 2");
    h.sync().await;
    assert_eq!(h.read_local("doc.txt").unwrap(), b"version 2");
    assert!(h.conflict_copies("").is_empty());
}

/// If the file on disk is not what the placeholder described (written to
/// right after it was filled), nothing is assumed: a normal reconcile
/// decides, and no version is lost.
#[tokio::test]
async fn os_hydration_with_a_different_file_is_reconciled_normally() {
    let h = harness().await;
    h.put("doc.txt", b"v1");
    h.sync().await;
    std::fs::remove_file(format!(
        "{}{}",
        h.local("doc.txt").display(),
        synclone_provider_stub::STUB_EXT
    ))
    .unwrap();
    h.write_local("doc.txt", b"edited right away");
    h.eng
        .handle_event(ProviderEvent::Hydrated {
            drive: h.d.id,
            path: rp("doc.txt"),
            size: 2,
            mtime_ns: 1,
            by: None,
            explicit: None,
        })
        .unwrap();
    h.eng.run_until_idle(true, 20).await.unwrap();
    // Both versions survive (rule 9 keeps both when it cannot tell).
    let mut versions = vec![h.remote("doc.txt").unwrap()];
    for c in h.remote_conflict_copies() {
        versions.push(h.remote(&c).unwrap());
    }
    assert!(versions.contains(&b"v1".to_vec()), "{versions:?}");
    assert!(versions.contains(&b"edited right away".to_vec()), "{versions:?}");
}

/// The OS may report every child of a deleted drive folder as deleted
/// before the folder itself goes. That is still a disconnect: nothing goes
/// into the trash queue and nothing is sent to the cloud.
#[tokio::test]
async fn child_deletes_reported_with_the_drive_folder_gone_are_a_disconnect() {
    let h = harness().await;
    h.put("a.txt", b"a");
    h.put("dir/b.txt", b"b");
    h.sync().await;
    h.open("a.txt").await;
    h.mock.clear_calls();
    std::fs::remove_dir_all(h.stub.drive_dir(&h.d)).unwrap();
    for p in ["a.txt", "dir/b.txt", "dir"] {
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp(p),
            })
            .unwrap();
    }
    h.clock.advance(10_000);
    h.eng.run_until_idle(true, 20).await.unwrap();
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert_eq!(h.eng.drive(h.d.id).unwrap().state, DriveState::Disconnected);
    assert_eq!(h.mock.remote_write_calls(), 0, "calls: {:?}", h.mock.calls());
    assert_eq!(h.remote("a.txt").unwrap(), b"a");
}

/// Windows reports a rename both as a rename and, through its watcher, as a
/// change at the old name. Run in the same batch as the move, a reconcile of
/// the old name must not take the renamed item for a delete.
#[tokio::test]
async fn rename_reported_together_with_a_change_at_the_old_name_is_not_a_delete() {
    let h = harness().await;
    h.put("a/one.txt", b"one");
    h.sync().await;
    std::fs::rename(
        format!("{}{}", h.local("a/one.txt").display(), synclone_provider_stub::STUB_EXT),
        format!("{}{}", h.local("a/uno.txt").display(), synclone_provider_stub::STUB_EXT),
    )
    .unwrap();
    for ev in [
        ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("a/one.txt"),
            to: rp("a/uno.txt"),
        },
        ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("a/one.txt"),
        },
        ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp("a/uno.txt"),
        },
    ] {
        h.eng.handle_event(ev).unwrap();
    }
    h.mock.set_latency(30);
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 20).await.unwrap();
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert_eq!(h.remote("a/uno.txt").unwrap(), b"one");
    assert!(h.remote("a/one.txt").is_none());
}

/// Renaming a drive updates its name and its folder one after the other. A
/// scan in between sees no folder under one of the names; that must not
/// disconnect the drive (D-027).
#[tokio::test]
async fn a_scan_during_a_drive_rename_does_not_disconnect_it() {
    let h = harness().await;
    h.put("a.txt", b"a");
    h.sync().await;
    let old_dir = h.stub.drive_dir(&h.d);
    let renamed = h.eng.rename_drive(h.d.id, "Renamed").unwrap();
    // The scan lands before the folder is renamed.
    h.eng.scan_drive(h.d.id).unwrap();
    std::fs::rename(&old_dir, h.stub.drive_dir(&renamed)).unwrap();
    h.clock.advance(10_000);
    h.eng.run_until_idle(true, 20).await.unwrap();
    let d = h.eng.drive(h.d.id).unwrap();
    assert_eq!(d.state, DriveState::Connected);
    assert_eq!(d.display_name, "Renamed");
    assert!(h.stub.drive_dir(&d).join("a.txt.sclstub").exists());
    assert!(h.eng.trash_list().unwrap().is_empty());
}

/// Found while reproducing retest bug 3 (1 Dec): a folder moved into a
/// drive from elsewhere on the same disk arrives as one rename, with no
/// event for anything inside it. Its files waited for the next scan (up to
/// a minute) before uploading. A new folder now queues its contents.
#[tokio::test]
async fn a_folder_that_arrives_whole_uploads_its_contents() {
    let h = harness().await;
    h.sync().await;
    std::fs::create_dir_all(h.local("album/disc 2")).unwrap();
    std::fs::write(h.local("album/a.mp3"), b"track a").unwrap();
    std::fs::write(h.local("album/disc 2/b.mp3"), b"track b").unwrap();
    std::fs::write(h.local("album/desktop.ini"), b"[x]").unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("album"),
        })
        .unwrap();
    // No scan: only what the event queues.
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(h.remote("album/a.mp3").as_deref(), Some(&b"track a"[..]));
    assert_eq!(h.remote("album/disc 2/b.mp3").as_deref(), Some(&b"track b"[..]));
    assert!(h.remote("album/desktop.ini").is_none(), "ignored files stay here");
}

// ---------------------------------------------------------------- pause

/// Retest item 3 (D-039): a paused drive sends nothing to the cloud and
/// takes nothing from it, whatever path the engine is on. Here a step
/// that read the drive before it was paused (as a running op, or a long
/// poll, holds it) still sends nothing: every cloud call reads the paused
/// flag at that moment. Resuming then syncs by the usual rules.
#[tokio::test]
async fn a_step_that_read_the_drive_before_the_pause_sends_nothing() {
    let h = harness().await;
    h.put("a.txt", b"one");
    h.put("b.txt", b"bee");
    h.sync().await;
    h.open("a.txt").await;
    h.open("b.txt").await;
    let before_pause = h.eng.drive(h.d.id).unwrap();
    h.eng.set_paused(h.d.id, true).unwrap();
    h.mock.clear_calls();
    h.write_local("a.txt", b"edited while paused");
    std::fs::rename(h.local("b.txt"), h.local("c.txt")).unwrap();
    let r = h
        .eng
        .reconcile(&before_pause, &rp("a.txt"), synclone_core::engine::sync::Want::Sync)
        .await;
    assert!(
        r.is_err() || matches!(r, Ok(synclone_core::engine::sync::Outcome::Defer { .. })),
        "{r:?}"
    );
    let r = h.eng.apply_local_move(&before_pause, &rp("b.txt"), &rp("c.txt")).await;
    assert!(
        r.is_err() || matches!(r, Ok(synclone_core::engine::sync::Outcome::Defer { .. })),
        "{r:?}"
    );
    // The OS's report of the rename, recorded as an op that waits.
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("b.txt"),
            to: rp("c.txt"),
        })
        .unwrap();
    // A stale copy of the drive written back does not resume it either.
    h.eng.db.update_drive(&before_pause).unwrap();
    assert!(h.eng.drive(h.d.id).unwrap().paused);
    h.eng.run_until_idle(true, 20).await.unwrap();
    assert_eq!(h.mock.remote_write_calls(), 0, "a remote write while paused");
    assert_eq!(h.mock.count("operations/copyfile"), 0, "a transfer while paused");
    assert_eq!(h.remote("a.txt").unwrap(), b"one");

    h.eng.set_paused(h.d.id, false).unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(h.remote("a.txt").unwrap(), b"edited while paused");
    assert_eq!(h.remote("c.txt").unwrap(), b"bee");
    assert!(h.remote("b.txt").is_none());
}
