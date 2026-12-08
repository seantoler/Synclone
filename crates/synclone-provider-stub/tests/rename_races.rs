//! Renames that arrive while an earlier step for the same file is still
//! queued or running (finding 8 of the 4 Dec retest). Whatever the timing,
//! a renamed file must end as exactly one file in the cloud, under its
//! newest name, with nothing left in Synclone's Trash.
//!
//! The retest: a new text file uploaded as "New Text Document.txt", was
//! renamed to "pause-test.txt" (moved in the cloud), then within seconds to
//! "pause-test.txt.txt", which was uploaded as a new file. Drime then had
//! both names, and the old one came back here as a cloud-only file.

mod common;

use std::time::Duration;

use common::*;
use synclone_core::*;

/// The cloud's files, sorted.
fn cloud_files(h: &H) -> Vec<String> {
    let mut v: Vec<String> = h.mock.store(FS).files.keys().cloned().collect();
    v.sort();
    v
}

fn rename(h: &H, from: &str, to: &str) {
    std::fs::rename(h.local(from), h.local(to)).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp(from),
            to: rp(to),
        })
        .unwrap();
}

/// Both renames queued before either ran (they then run in one batch).
#[tokio::test]
async fn renaming_twice_in_a_row_leaves_one_file_in_the_cloud() {
    let h = harness().await;
    h.write_local("New Text Document.txt", b"");
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["New Text Document.txt"]);
    rename(&h, "New Text Document.txt", "pause-test.txt");
    rename(&h, "pause-test.txt", "pause-test.txt.txt");
    h.mock.set_latency(20);
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 50).await.unwrap();
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["pause-test.txt.txt"]);
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert_eq!(
        h.status("pause-test.txt"),
        LocalStatus::Absent,
        "the old name does not come back"
    );
    assert!(matches!(h.status("pause-test.txt.txt"), LocalStatus::File(_)));
}

/// The second rename was queued before the first one ran, and runs after it
/// (the retest's timing: the cloud move happened, then the new name was
/// uploaded as a new file).
#[tokio::test]
async fn a_rename_queued_before_the_previous_one_ran_still_moves() {
    let h = harness().await;
    h.write_local("New Text Document.txt", b"x");
    h.sync().await;
    rename(&h, "New Text Document.txt", "pause-test.txt");
    h.clock.advance(1_000);
    rename(&h, "pause-test.txt", "pause-test.txt.txt");
    // Only the first move is due yet.
    h.clock.advance(2_500);
    h.eng.run_until_idle(false, 50).await.unwrap();
    assert_eq!(cloud_files(&h), vec!["pause-test.txt"], "the first move ran alone");
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 50).await.unwrap();
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["pause-test.txt.txt"]);
    assert_eq!(h.remote("pause-test.txt.txt").unwrap(), b"x");
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert_eq!(h.status("pause-test.txt"), LocalStatus::Absent);
}

/// Renamed while its first upload is still on its way: the upload lands
/// under the old name, and the rename must then move it.
#[tokio::test]
async fn a_rename_during_the_first_upload_leaves_one_file_in_the_cloud() {
    let h = harness().await;
    h.write_local("New Text Document.txt", b"first words");
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("New Text Document.txt"),
        })
        .unwrap();
    h.clock.advance(10_000);
    // Each cloud call takes 300 ms: the copy reads the file after 300 ms,
    // and the check after it takes another 300 ms.
    h.mock.set_latency(300);
    let eng = h.eng.clone();
    let upload = tokio::spawn(async move { eng.run_due().await.unwrap() });
    tokio::time::sleep(Duration::from_millis(450)).await;
    rename(&h, "New Text Document.txt", "notes.txt");
    upload.await.unwrap();
    h.mock.set_latency(0);
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 50).await.unwrap();
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["notes.txt"]);
    assert_eq!(h.remote("notes.txt").unwrap(), b"first words");
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert_eq!(h.status("New Text Document.txt"), LocalStatus::Absent);
}

/// The same with a second rename on top, during the upload.
#[tokio::test]
async fn two_renames_during_the_first_upload_leave_one_file_in_the_cloud() {
    let h = harness().await;
    h.write_local("New Text Document.txt", b"draft");
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("New Text Document.txt"),
        })
        .unwrap();
    h.clock.advance(10_000);
    h.mock.set_latency(300);
    let eng = h.eng.clone();
    let upload = tokio::spawn(async move { eng.run_due().await.unwrap() });
    tokio::time::sleep(Duration::from_millis(450)).await;
    rename(&h, "New Text Document.txt", "a.txt");
    rename(&h, "a.txt", "b.txt");
    upload.await.unwrap();
    h.mock.set_latency(10);
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 50).await.unwrap();
    h.sync().await;
    assert_eq!(cloud_files(&h), vec!["b.txt"]);
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
}

fn event_created(h: &H, p: &str) {
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

fn delete(h: &H, p: &str) {
    std::fs::remove_file(h.local(p)).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalDeleted {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

async fn settle(h: &H) {
    h.clock.advance(10_000);
    h.eng.run_until_idle(false, 50).await.unwrap();
    h.sync().await;
}

/// Found by the retest kit's check 3b (D-049). Windows' ReplaceFile with
/// no backup name: the file is renamed to "name~RFxxxx.TMP", the new
/// version takes its name, the temporary one is deleted. The cloud's file
/// was renamed to the temporary name and stayed there for good, because
/// nothing about a name that is never synced is synced, its delete included.
#[tokio::test]
async fn a_save_that_replaces_the_file_leaves_no_temporary_file_in_the_cloud() {
    let h = harness().await;
    h.write_local("report.txt", b"first version");
    h.sync().await;
    rename(&h, "report.txt", "report.txt~RF1a2b3c.TMP");
    h.write_local("report.txt", b"second version, longer");
    event_created(&h, "report.txt");
    delete(&h, "report.txt~RF1a2b3c.TMP");
    settle(&h).await;
    assert_eq!(cloud_files(&h), vec!["report.txt"]);
    assert_eq!(h.remote("report.txt").unwrap(), b"second version, longer");
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert!(h.eng.open_conflicts().unwrap().is_empty());
}

/// The way Word saves: the new version is written to a temporary file,
/// the document is renamed to another temporary name, the new version is
/// renamed to the document's name, the old one is deleted.
#[tokio::test]
async fn a_save_the_way_word_does_it_leaves_no_temporary_file_in_the_cloud() {
    let h = harness().await;
    h.write_local("letter.docx", b"first version");
    h.sync().await;
    h.write_local("~WRD0001.tmp", b"second version, longer");
    event_created(&h, "~WRD0001.tmp");
    rename(&h, "letter.docx", "~WRL0002.tmp");
    rename(&h, "~WRD0001.tmp", "letter.docx");
    delete(&h, "~WRL0002.tmp");
    settle(&h).await;
    assert_eq!(cloud_files(&h), vec!["letter.docx"]);
    assert_eq!(h.remote("letter.docx").unwrap(), b"second version, longer");
    assert!(h.eng.trash_list().unwrap().is_empty(), "{:?}", h.eng.trash_list());
    assert!(h.eng.open_conflicts().unwrap().is_empty());
}

/// A file renamed to a name that is never synced, and left there: the
/// cloud's copy is not renamed to that name. It is treated as deleted
/// here, so it stays in the cloud, in Synclone's Trash.
#[tokio::test]
async fn a_file_renamed_to_a_never_synced_name_is_not_renamed_in_the_cloud() {
    let h = harness().await;
    h.write_local("notes.txt", b"words");
    h.sync().await;
    rename(&h, "notes.txt", "notes.tmp");
    settle(&h).await;
    assert_eq!(cloud_files(&h), vec!["notes.txt"], "nothing under the temporary name");
    assert_eq!(h.remote("notes.txt").unwrap(), b"words");
    assert!(
        matches!(h.status("notes.tmp"), LocalStatus::File(_)),
        "the file here is untouched"
    );
    let trash = h.eng.trash_list().unwrap();
    assert_eq!(trash.len(), 1, "{trash:?}");
}
