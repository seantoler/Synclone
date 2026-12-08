//! Engine reproductions of what the 5 Dec retest found (D-045), against
//! the stub provider and the mock cloud.

mod common;

use std::time::Duration;

use common::*;
use synclone_core::*;

fn cloud_files(h: &H) -> Vec<String> {
    let mut v: Vec<String> = h.mock.store(FS).files.keys().cloned().collect();
    v.sort();
    v
}

fn activity(h: &H) -> Vec<synclone_core::db::Activity> {
    h.eng.db.activity(200).unwrap()
}

fn uploads_of(h: &H, name: &str) -> usize {
    let want = format!("Uploaded {name}");
    activity(h).iter().filter(|a| a.message == want).count()
}

fn created(h: &H, p: &str) {
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

/// Nothing in Recent activity is marked as a problem, nothing is left as a
/// failed step ("Attention needed"), and nothing is waiting.
fn assert_no_trouble(h: &H) {
    let errors: Vec<_> = activity(h)
        .into_iter()
        .filter(|a| a.is_error)
        .map(|a| a.message)
        .collect();
    assert!(errors.is_empty(), "problems in Recent activity: {errors:?}");
    let failed = h.eng.db.ops(Some("failed")).unwrap();
    assert!(failed.is_empty(), "failed steps (Attention needed): {failed:?}");
}

/// Run the queue while the mock cloud is slow, and call `during` while the
/// first step is on its way.
async fn run_with(h: &H, during: impl FnOnce(&H)) {
    h.mock.set_latency(150);
    h.clock.advance(10_000);
    let eng = h.eng.clone();
    let run = tokio::spawn(async move { eng.run_until_idle(false, 50).await.unwrap() });
    tokio::time::sleep(Duration::from_millis(60)).await;
    during(h);
    run.await.unwrap();
    h.mock.set_latency(0);
    for _ in 0..5 {
        h.clock.advance(120_000);
        h.eng.run_until_idle(false, 50).await.unwrap();
    }
}

/// F6: New > Text Document, then the name typed at normal speed. The
/// upload of "New Text Document.txt" started and the file was renamed under
/// it: "Failed: uploading New Text Document.txt: operations/copyfile
/// failed: object not found", and the tray said "Attention needed".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_renamed_before_its_first_upload_is_not_a_failure() {
    let h = harness().await;
    h.write_local("New Text Document.txt", b"");
    created(&h, "New Text Document.txt");
    run_with(&h, |h| {
        std::fs::rename(h.local("New Text Document.txt"), h.local("notes.txt")).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp("New Text Document.txt"),
                to: rp("notes.txt"),
            })
            .unwrap();
    })
    .await;
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["notes.txt"]);
    assert_no_trouble(&h);
    assert!(h.eng.trash_list().unwrap().is_empty());
}

/// F6: the same with a file that is deleted before its first upload.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_deleted_before_its_first_upload_is_not_a_failure() {
    let h = harness().await;
    h.write_local("draft.txt", b"never mind");
    created(&h, "draft.txt");
    run_with(&h, |h| {
        std::fs::remove_file(h.local("draft.txt")).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp("draft.txt"),
            })
            .unwrap();
    })
    .await;
    h.sync().await;
    assert!(cloud_files(&h).is_empty(), "{:?}", cloud_files(&h));
    assert_no_trouble(&h);
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert!(h.item("draft.txt").is_none());
}

/// F6: copied in and renamed at once, then renamed again while the first
/// name's upload runs (the retest's rename-a.txt).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_renamed_twice_before_its_first_upload_is_not_a_failure() {
    let h = harness().await;
    h.write_local("rename-a.txt", b"some text");
    created(&h, "rename-a.txt");
    run_with(&h, |h| {
        std::fs::rename(h.local("rename-a.txt"), h.local("rename-b.txt")).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp("rename-a.txt"),
                to: rp("rename-b.txt"),
            })
            .unwrap();
    })
    .await;
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["rename-b.txt"]);
    assert_eq!(h.remote("rename-b.txt").unwrap(), b"some text");
    assert_no_trouble(&h);
}

/// F6: a real failure (the file is still here and the cloud refuses it)
/// is still reported, in plain words; rclone's wording is in the details.
#[tokio::test]
async fn a_real_upload_failure_is_reported_in_plain_words() {
    let h = harness().await;
    h.write_local("report.txt", b"numbers");
    created(&h, "report.txt");
    h.mock.fail_next_with(
        "operations/copyfile",
        synclone_rclone::ErrorKind::BadRequest,
        "operations/copyfile failed: didn't find section in config file",
    );
    for _ in 0..12 {
        h.mock.fail_next_with(
            "operations/copyfile",
            synclone_rclone::ErrorKind::BadRequest,
            "operations/copyfile failed: didn't find section in config file",
        );
        h.clock.advance(3_600_000);
        h.eng.run_until_idle(false, 50).await.unwrap();
        if !h.eng.db.ops(Some("failed")).unwrap().is_empty() {
            break;
        }
    }
    let failed = h.eng.db.ops(Some("failed")).unwrap();
    assert_eq!(failed.len(), 1, "a real failure stays for the person to see");
    let problems: Vec<_> = activity(&h).into_iter().filter(|a| a.is_error).collect();
    assert!(!problems.is_empty());
    for a in &problems {
        assert!(
            a.message.starts_with("Could not sync report.txt"),
            "plain words in the list: {:?}",
            a.message
        );
        for word in ["operations/", "copyfile", "config file", "\\\\?\\", "GetFileAttributes"] {
            assert!(!a.message.contains(word), "{word:?} in {:?}", a.message);
        }
        assert!(
            a.details.as_deref().unwrap_or("").contains("operations/copyfile"),
            "the technical text is in the details: {:?}",
            a.details
        );
    }
}

/// F10: one save in Notepad touched the file twice, and the second touch
/// (same bytes, a later time) was uploaded again: three or four "Uploaded"
/// lines and two identical versions on OneDrive.
#[tokio::test]
async fn a_file_touched_without_new_content_is_not_uploaded_again() {
    for drime_like in [false, true] {
        let mock = if drime_like {
            synclone_rclone::MockRclone::new().like_drime()
        } else {
            synclone_rclone::MockRclone::new()
        };
        let h = harness_with(mock, None).await;
        h.write_local("tick-test.txt", b"a line of text 123");
        h.sync().await;
        assert_eq!(uploads_of(&h, "tick-test.txt"), 1);
        let cloud_time = h.mock.store(FS).files["tick-test.txt"].mod_time;
        // Touched: the same bytes, a later time.
        bump_mtime(&h.local("tick-test.txt"));
        h.eng
            .handle_event(ProviderEvent::LocalModified {
                drive: h.d.id,
                path: rp("tick-test.txt"),
            })
            .unwrap();
        h.sync().await;
        h.sync().await;
        assert_eq!(
            uploads_of(&h, "tick-test.txt"),
            1,
            "uploaded again without new content (drime_like={drime_like})"
        );
        assert_eq!(
            h.mock.store(FS).files["tick-test.txt"].mod_time,
            cloud_time,
            "the cloud copy was written again (drime_like={drime_like})"
        );
        let it = h.item("tick-test.txt").unwrap();
        assert!(!it.dirty && it.local_state == LocalState::Downloaded);
        // A real edit of the same size still uploads.
        h.write_local("tick-test.txt", b"a line of text 456");
        h.sync().await;
        assert_eq!(h.remote("tick-test.txt").unwrap(), b"a line of text 456");
        assert_eq!(uploads_of(&h, "tick-test.txt"), 2);
    }
}

/// F9, the engine's side: a freed file that is a file again with exactly
/// the size and time it was freed with, and no download through Synclone,
/// was not edited by anyone. Its bytes are never uploaded: Windows once
/// handed back zeros for such a file. It is checked against the cloud and
/// fetched again when it differs.
#[tokio::test]
async fn a_freed_file_that_reappears_with_other_bytes_is_fetched_not_uploaded() {
    for drime_like in [false, true] {
        let mock = if drime_like {
            synclone_rclone::MockRclone::new().like_drime()
        } else {
            synclone_rclone::MockRclone::new()
        };
        let h = harness_with(mock, None).await;
        h.write_local("tick-test.txt", b"a line of text 123");
        h.sync().await;
        let freed_as = match h.status("tick-test.txt") {
            LocalStatus::File(fp) => fp,
            other => panic!("{other:?}"),
        };
        h.eng.free(h.d.id, &rp("tick-test.txt"), false).unwrap();
        assert!(h.is_placeholder("tick-test.txt"));
        let cloud_time = h.mock.store(FS).files["tick-test.txt"].mod_time;

        // What Windows did: the file is back, same size and time, all zeros.
        let path = h.local("tick-test.txt");
        std::fs::write(&path, [0u8; 18]).unwrap();
        let t = std::time::UNIX_EPOCH + Duration::from_nanos(freed_as.mtime_ns as u64);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let _ = std::fs::remove_file(path.with_file_name("tick-test.txt.sclstub"));
        assert_eq!(h.status("tick-test.txt"), LocalStatus::File(freed_as));
        h.eng
            .handle_event(ProviderEvent::LocalModified {
                drive: h.d.id,
                path: rp("tick-test.txt"),
            })
            .unwrap();
        h.sync().await;
        h.sync().await;

        assert_eq!(
            h.remote("tick-test.txt").unwrap(),
            b"a line of text 123",
            "zeros reached the cloud (drime_like={drime_like})"
        );
        assert_eq!(h.mock.store(FS).files["tick-test.txt"].mod_time, cloud_time);
        assert_eq!(uploads_of(&h, "tick-test.txt"), 1, "drime_like={drime_like}");
        assert_eq!(
            h.read_local("tick-test.txt").unwrap(),
            b"a line of text 123",
            "the real bytes are back on this device"
        );
        assert!(h.remote_conflict_copies().is_empty());
        assert!(h.conflict_copies("").is_empty());
        let it = h.item("tick-test.txt").unwrap();
        assert!(it.local_state == LocalState::Downloaded && !it.dirty);
    }
}

/// F9, the empty file: freeing an empty file leaves nothing to fetch, so
/// the OS shows it as a file again at once. That is not an edit.
#[tokio::test]
async fn a_freed_file_that_reappears_unchanged_is_not_uploaded() {
    let h = harness().await;
    h.write_local("pause-test.txt", b"");
    h.write_local("notes.txt", b"the same bytes");
    h.sync().await;
    for name in ["pause-test.txt", "notes.txt"] {
        let content = h.read_local(name).unwrap();
        let fp = match h.status(name) {
            LocalStatus::File(fp) => fp,
            other => panic!("{other:?}"),
        };
        h.eng.free(h.d.id, &rp(name), false).unwrap();
        let cloud_time = h.mock.store(FS).files[name].mod_time;
        let path = h.local(name);
        std::fs::write(&path, &content).unwrap();
        let t = std::time::UNIX_EPOCH + Duration::from_nanos(fp.mtime_ns as u64);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let _ = std::fs::remove_file(path.with_file_name(format!("{name}.sclstub")));
        h.sync().await;
        h.sync().await;
        assert_eq!(uploads_of(&h, name), 1, "{name} was uploaded again");
        assert_eq!(h.mock.store(FS).files[name].mod_time, cloud_time);
        assert_eq!(h.item(name).unwrap().local_state, LocalState::Downloaded);
    }
    // A file really saved over a freed one still uploads.
    h.eng.free(h.d.id, &rp("notes.txt"), false).unwrap();
    h.write_local("notes.txt", b"a newer version");
    h.sync().await;
    assert_eq!(h.remote("notes.txt").unwrap(), b"a newer version");
}

/// F7: emptying the Trash is the one thing that deletes from the cloud;
/// every item it deletes has a line in Recent activity.
#[tokio::test]
async fn emptying_the_trash_is_in_recent_activity() {
    let h = harness().await;
    h.write_local("new-test.txt", b"12345678");
    h.write_local("old/a.txt", b"a");
    h.write_local("old/b.txt", b"b");
    h.sync().await;
    std::fs::remove_file(h.local("new-test.txt")).unwrap();
    std::fs::remove_dir_all(h.local("old")).unwrap();
    h.sync().await;
    assert_eq!(h.eng.trash_list().unwrap().len(), 2);
    h.eng.request_empty_trash().unwrap();
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert!(cloud_files(&h).is_empty(), "{:?}", cloud_files(&h));
    let acts = activity(&h);
    for want in [
        "Deleted new-test.txt from the cloud (emptied from Synclone's Trash)",
        "Deleted old and everything in it from the cloud (emptied from Synclone's Trash)",
    ] {
        assert!(
            acts.iter().any(|a| a.message == want && !a.is_error),
            "no line {want:?} in {:?}",
            acts.iter().map(|a| &a.message).collect::<Vec<_>>()
        );
    }
}
