//! Changes on Drime detected without reading files back (D-048).
//!
//! PR #19 (D-047) made a new time on the same file ID and size safe by
//! reading the cloud's copy back and comparing it: after every upload that
//! Drime restamped, after every rename, and before the Trash deleted.
//! Safe, and one full read of the file each time, which large files make
//! expensive.
//!
//! Drime's own API names the stored content of each file (`file_name`).
//! Measured on the real service on 2026-12-08: the name is new after every
//! content change, a same-size save in the website's editor included, and
//! the same through a rename, a move, a metadata write, the trash and
//! back, and the minutes after an upload. Here the fake cloud answers that
//! question as Drime does, and nothing is read back; when it does not
//! answer, everything falls back to the comparison of D-047, which
//! `dec7_retest.rs` and `dec6_retest.rs` keep testing on a drive without
//! the answer.

mod common;

use common::*;
use synclone_core::*;
use synclone_rclone::{ErrorKind, MockRclone, RcloneApi};

const SYNCED: &[u8] = b"cloud edit here";
const EDITED: &[u8] = b"cloud edit HERE";
const ASK: &str = "drime/file-entry";

async fn drime() -> H {
    harness_with(MockRclone::new().like_drime().with_content_tags(), None).await
}

fn lines(h: &H) -> Vec<String> {
    h.eng.db.activity(500).unwrap().into_iter().map(|a| a.message).collect()
}

fn local_fp(h: &H, p: &str) -> LocalFingerprint {
    match h.status(p) {
        LocalStatus::File(fp) => fp,
        other => panic!("{p}: {other:?}"),
    }
}

/// Transfers among the calls the fake cloud saw, as (from the cloud to
/// this computer, from this computer to the cloud).
fn transfers(h: &H) -> (Vec<String>, Vec<String>) {
    // Each transfer is noted twice: where from, then where to.
    let all: Vec<_> = h
        .mock
        .addressed()
        .into_iter()
        .filter(|a| a.method == "operations/copyfile")
        .collect();
    let (mut down, mut up) = (Vec::new(), Vec::new());
    for c in all.chunks(2).filter(|c| c.len() == 2) {
        if c[0].fs == FS && c[1].fs != FS {
            down.push(c[0].path.clone());
        } else if c[1].fs == FS {
            up.push(c[1].path.clone());
        }
    }
    (down, up)
}

fn reads(h: &H) -> Vec<String> {
    transfers(h).0
}

fn uploads(h: &H) -> Vec<String> {
    transfers(h).1
}

/// Drime moving a file's time by itself, `secs` later.
fn restamp(h: &H, p: &str, secs: i64) {
    let id = h.mock.id_of(FS, p).unwrap();
    let t = h.mock.store(FS).files[p].mod_time;
    h.mock
        .set_mtime(FS, p, t.timestamp_nanos_opt().unwrap() + secs * 1_000_000_000);
    assert_eq!(h.mock.id_of(FS, p).unwrap(), id);
}

fn edit_on_the_website(h: &H, p: &str, data: &[u8]) {
    let id = h.mock.id_of(FS, p).unwrap();
    assert_eq!(h.remote(p).unwrap().len(), data.len(), "a same-size edit");
    h.mock.edit_in_place(FS, p, data, 8 * 60);
    assert_eq!(h.mock.id_of(FS, p).unwrap(), id, "the editor keeps the ID");
}

fn edited_here(h: &H, p: &str, data: &[u8]) {
    h.write_local(p, data);
    h.eng
        .handle_event(ProviderEvent::LocalModified {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
}

/// conf-d.txt uploaded from here and in sync.
async fn synced_conf_d() -> H {
    let h = drime().await;
    h.write_local("conf-d.txt", SYNCED);
    h.write_local("other.txt", b"something else");
    h.sync().await;
    assert_eq!(h.remote("conf-d.txt").unwrap(), SYNCED);
    h
}

/// After an upload, Drime moves the file's time (n4b.jpg: seven seconds
/// after it arrived). With PR #19 that cost a read of the whole file. Now
/// the name of its content is noted when it is uploaded, and the new time
/// is settled by one small question.
#[tokio::test]
async fn nothing_is_read_back_after_an_upload_that_drime_restamps() {
    let h = synced_conf_d().await;
    assert!(
        h.item("conf-d.txt").unwrap().synced_tag.is_some(),
        "the upload noted the name of what it sent: {:?}",
        h.mock.calls()
    );
    let before = local_fp(&h, "conf-d.txt");
    let lines_before = lines(&h);
    restamp(&h, "conf-d.txt", 7);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "nothing is read back: {:?}", h.mock.calls());
    assert!(uploads(&h).is_empty(), "{:?}", h.mock.calls());
    assert_eq!(h.mock.count(ASK), 1, "one question settles it: {:?}", h.mock.calls());
    assert_eq!(local_fp(&h, "conf-d.txt"), before, "the local file is untouched");
    assert_eq!(lines(&h), lines_before, "nothing new in Recent activity");
    // The new time is now the synced version's: later checks ask nothing.
    h.mock.clear_calls();
    for _ in 0..2 {
        h.clock.advance(60_000);
        h.sync().await;
    }
    assert_eq!(h.mock.count(ASK), 0, "{:?}", h.mock.calls());
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
    assert!(h.conflict_copies("").is_empty());
}

/// A rename keeps the ID and moves the time (D-046): made in the cloud or
/// made here, it costs no read of the file.
#[tokio::test]
async fn nothing_is_read_back_after_a_rename() {
    // Renamed on the website.
    let h = synced_conf_d().await;
    h.mock.clear_calls();
    h.clock.advance(60_000);
    // The rename is stamped with Drime's time of that moment.
    h.mock.set_clock_offset(50);
    h.mock.movefile(FS, "conf-d.txt", FS, "renamed.txt").await.unwrap();
    h.mock.clear_calls();
    h.sync().await;
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("renamed.txt").unwrap(), SYNCED, "{:?}", lines(&h));
    assert!(h.read_local("conf-d.txt").is_none());
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    assert!(uploads(&h).is_empty(), "{:?}", h.mock.calls());
    assert!(h.conflict_copies("").is_empty());

    // Renamed here.
    let h = synced_conf_d().await;
    h.clock.advance(60_000);
    h.mock.set_clock_offset(50);
    std::fs::rename(h.local("conf-d.txt"), h.local("mine.txt")).unwrap();
    h.eng
        .handle_event(ProviderEvent::LocalRenamed {
            drive: h.d.id,
            from: rp("conf-d.txt"),
            to: rp("mine.txt"),
        })
        .unwrap();
    h.mock.clear_calls();
    h.eng.run_until_idle(true, 50).await.unwrap();
    for _ in 0..2 {
        h.clock.advance(60_000);
        h.sync().await;
    }
    assert_eq!(h.remote("mine.txt").unwrap(), SYNCED, "{:?}", lines(&h));
    assert!(h.remote("conf-d.txt").is_none());
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    assert!(
        uploads(&h).is_empty(),
        "renamed in the cloud, not sent again: {:?}",
        h.mock.calls()
    );
    assert!(h.conflict_copies("").is_empty());
}

/// T1 of the 7 Dec retest still holds on the new path: a same-size save in
/// the website's editor is seen and fetched. The one read is the download.
#[tokio::test]
async fn a_same_size_edit_in_drimes_editor_is_still_downloaded() {
    let h = synced_conf_d().await;
    edit_on_the_website(&h, "conf-d.txt", EDITED);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
    assert_eq!(h.remote("conf-d.txt").unwrap(), EDITED);
    assert_eq!(
        reads(&h),
        ["conf-d.txt"],
        "read once, to download it: {:?}",
        h.mock.calls()
    );
    assert!(uploads(&h).is_empty());
    assert!(h.conflict_copies("").is_empty());
    assert!(
        lines(&h).iter().any(|m| m.ends_with("Downloaded conf-d.txt")),
        "{:?}",
        lines(&h)
    );
    // What was fetched has its name on record: Drime restamping it later
    // costs nothing, and a second edit is seen again.
    restamp(&h, "conf-d.txt", 30);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    edit_on_the_website(&h, "conf-d.txt", SYNCED);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED, "{:?}", lines(&h));
}

/// Saving the same bytes again in the editor is still a save: Drime stores
/// the content anew. It is fetched (one read), and nothing else happens.
#[tokio::test]
async fn a_save_of_the_same_bytes_is_taken_as_a_change_and_harms_nothing() {
    let h = synced_conf_d().await;
    edit_on_the_website(&h, "conf-d.txt", SYNCED);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    assert!(uploads(&h)
        .iter()
        .all(|p| p != "conf-d.txt" || h.remote("conf-d.txt").unwrap() == SYNCED));
    assert!(h.conflict_copies("").is_empty(), "{:?}", lines(&h));
}

/// An edit here on top of an edit made in place there: both are kept, and
/// the website's version is never uploaded over.
#[tokio::test]
async fn an_edit_here_against_an_in_place_edit_there_still_makes_a_conflict_copy() {
    for mine in [&b"local edit made"[..], &b"a longer local edit"[..]] {
        let h = synced_conf_d().await;
        edit_on_the_website(&h, "conf-d.txt", EDITED);
        h.mock.clear_calls();
        edited_here(&h, "conf-d.txt", mine);
        h.eng.run_until_idle(true, 50).await.unwrap();
        h.clock.advance(60_000);
        h.sync().await;
        assert_eq!(
            h.remote("conf-d.txt").unwrap(),
            EDITED,
            "the website's version stays: {:?}",
            lines(&h)
        );
        assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
        let copies = h.conflict_copies("");
        assert_eq!(copies.len(), 1, "{copies:?} {:?}", lines(&h));
        assert_eq!(h.read_local(&copies[0]).unwrap(), mine);
        assert!(
            !uploads(&h).contains(&"conf-d.txt".to_string()),
            "never uploaded over the website's edit: {:?}",
            h.mock.calls()
        );
    }
}

/// The check before every upload uses the same answer: an edit here after
/// Drime restamped the file uploads as an edit, with nothing read back and
/// no conflict copy.
#[tokio::test]
async fn an_edit_here_after_a_restamp_uploads_with_nothing_read_back() {
    let h = synced_conf_d().await;
    restamp(&h, "conf-d.txt", 4);
    h.mock.clear_calls();
    edited_here(&h, "conf-d.txt", b"edited here, longer");
    h.eng.run_until_idle(true, 50).await.unwrap();
    assert_eq!(
        h.remote("conf-d.txt").unwrap(),
        b"edited here, longer",
        "{:?}",
        lines(&h)
    );
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    assert_eq!(uploads(&h), ["conf-d.txt"]);
    assert!(h.conflict_copies("").is_empty(), "{:?}", h.conflict_copies(""));
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    // And the edit that was uploaded has its own name on record.
    restamp(&h, "conf-d.txt", 9);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
}

/// The Trash's check before it deletes from the cloud uses it too: a file
/// edited in place meanwhile comes back instead; one only restamped is
/// deleted as asked, with nothing read.
#[tokio::test]
async fn the_trash_asks_the_same_question_before_it_deletes() {
    for edited in [true, false] {
        let h = synced_conf_d().await;
        std::fs::remove_file(h.local("conf-d.txt")).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp("conf-d.txt"),
            })
            .unwrap();
        h.eng.run_until_idle(true, 50).await.unwrap();
        assert_eq!(h.eng.trash_list().unwrap().len(), 1, "{:?}", lines(&h));
        if edited {
            edit_on_the_website(&h, "conf-d.txt", EDITED);
        } else {
            restamp(&h, "conf-d.txt", 60);
        }
        h.mock.clear_calls();
        let entry = h.eng.trash_list().unwrap().pop().unwrap();
        h.eng.empty_trash_entry(entry.id).await.unwrap();
        if edited {
            assert_eq!(h.remote("conf-d.txt").as_deref(), Some(EDITED), "{:?}", lines(&h));
            assert!(h.eng.trash_list().unwrap().is_empty(), "restored, not waiting");
        } else {
            assert!(h.remote("conf-d.txt").is_none(), "{:?}", lines(&h));
            assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
        }
    }
}

/// A cloud-only file that is opened is downloaded with its content's name:
/// a restamp afterwards costs nothing, an edit in place is fetched.
#[tokio::test]
async fn a_file_opened_from_the_cloud_is_followed_without_reads() {
    let h = drime().await;
    h.put("docs/big.bin", &vec![7u8; 4096]);
    h.sync().await;
    h.open("docs/big.bin").await;
    assert_eq!(h.read_local("docs/big.bin").unwrap(), vec![7u8; 4096]);
    assert!(h.item("docs/big.bin").unwrap().synced_tag.is_some());
    restamp(&h, "docs/big.bin", 600);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    h.mock.edit_in_place(FS, "docs/big.bin", &vec![8u8; 4096], 60);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(
        h.read_local("docs/big.bin").unwrap(),
        vec![8u8; 4096],
        "{:?}",
        lines(&h)
    );
}

/// Files synced before names were kept (or adopted, or opened through
/// Windows) have none on record. The next check of their folder asks for
/// each, once, and reads nothing; from then on they are as any other.
#[tokio::test]
async fn names_are_learned_for_files_already_in_sync_without_reading_them() {
    let h = synced_conf_d().await;
    h.eng.db.forget_synced_tags_for_test(h.d.id).unwrap();
    assert!(h.item("conf-d.txt").unwrap().synced_tag.is_none());
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.mock.count(ASK), 2, "one question per file: {:?}", h.mock.calls());
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    assert!(h.item("conf-d.txt").unwrap().synced_tag.is_some());
    assert!(h.item("other.txt").unwrap().synced_tag.is_some());
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.mock.count(ASK), 0, "and only once: {:?}", h.mock.calls());
    restamp(&h, "conf-d.txt", 30);
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
}

/// A file whose name is not on record and whose time has already moved:
/// nothing but the content can show it is unchanged. It is read once (the
/// fallback), its name is kept, and the next restamp costs nothing.
#[tokio::test]
async fn a_restamp_with_no_name_on_record_is_read_once_then_never_again() {
    let h = synced_conf_d().await;
    h.eng.db.forget_synced_tags_for_test(h.d.id).unwrap();
    restamp(&h, "conf-d.txt", 30);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(reads(&h), ["conf-d.txt"], "{:?}", h.mock.calls());
    assert_eq!(h.read_local("conf-d.txt").unwrap(), SYNCED);
    assert!(h.item("conf-d.txt").unwrap().synced_tag.is_some());
    restamp(&h, "conf-d.txt", 30);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert!(reads(&h).is_empty(), "{:?}", h.mock.calls());
    // The same with an edit made in place while no name was on record.
    h.eng.db.forget_synced_tags_for_test(h.d.id).unwrap();
    edit_on_the_website(&h, "conf-d.txt", EDITED);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
}

/// Safety never depends on the answer. When the question fails (no
/// network to Drime's API, a token it refuses), everything is settled as
/// in PR #19: a restamp by one read that changes nothing, an in-place
/// edit by a download, an edit here against it by a conflict copy. The
/// service is not asked over and over meanwhile, and is asked again later.
#[tokio::test]
async fn when_drime_does_not_answer_the_content_is_compared_as_before() {
    let h = synced_conf_d().await;
    let before = local_fp(&h, "conf-d.txt");
    let lines_before = lines(&h);
    h.mock.fail_next(ASK, ErrorKind::Network, 1);
    restamp(&h, "conf-d.txt", 7);
    restamp(&h, "other.txt", 7);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    let mut read = reads(&h);
    read.sort();
    assert_eq!(
        read,
        ["conf-d.txt", "other.txt"],
        "each compared by reading it: {:?}",
        h.mock.calls()
    );
    assert_eq!(
        h.mock.count(ASK),
        1,
        "asked once, not per file, while it fails: {:?}",
        h.mock.calls()
    );
    assert_eq!(local_fp(&h, "conf-d.txt"), before);
    assert_eq!(lines(&h), lines_before);
    assert!(uploads(&h).is_empty());

    // Still failing: an edit in place is found by its content.
    edit_on_the_website(&h, "conf-d.txt", EDITED);
    h.mock.clear_calls();
    edited_here(&h, "conf-d.txt", b"local edit made");
    h.eng.run_until_idle(true, 50).await.unwrap();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.mock.count(ASK), 0, "{:?}", h.mock.calls());
    assert_eq!(h.remote("conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
    assert_eq!(h.conflict_copies("").len(), 1, "{:?}", lines(&h));

    // Later it is asked again, and answers.
    h.clock.advance(11 * 60_000);
    restamp(&h, "other.txt", 7);
    h.mock.clear_calls();
    h.sync().await;
    assert!(h.mock.count(ASK) >= 1, "{:?}", h.mock.calls());
    assert!(
        reads(&h).is_empty(),
        "other.txt kept its name from before: {:?}",
        h.mock.calls()
    );
}

/// A drive whose service gives no answer at all (the fake cloud's Drime
/// mode without it, as a remote wrapped in another would be): one question
/// finds that out, and the rest is PR #19's behaviour, unchanged.
#[tokio::test]
async fn a_drive_without_the_answer_behaves_as_in_pr_19() {
    let h = harness_with(MockRclone::new().like_drime(), None).await;
    h.write_local("conf-d.txt", SYNCED);
    h.write_local("other.txt", b"something else");
    h.sync().await;
    assert!(h.item("conf-d.txt").unwrap().synced_tag.is_none());
    for _ in 0..3 {
        h.clock.advance(60_000);
        h.sync().await;
    }
    assert_eq!(h.mock.count(ASK), 1, "{:?}", h.mock.calls());
    restamp(&h, "conf-d.txt", 7);
    h.mock.clear_calls();
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(reads(&h), ["conf-d.txt"], "{:?}", h.mock.calls());
    edit_on_the_website(&h, "conf-d.txt", EDITED);
    h.clock.advance(60_000);
    h.sync().await;
    assert_eq!(h.read_local("conf-d.txt").unwrap(), EDITED, "{:?}", lines(&h));
}

/// The question is a read: it is never among the calls that change the
/// cloud, and removing a drive still makes none of those.
#[tokio::test]
async fn asking_is_never_a_write() {
    let h = synced_conf_d().await;
    h.mock.clear_calls();
    restamp(&h, "conf-d.txt", 7);
    h.clock.advance(60_000);
    h.sync().await;
    assert!(h.mock.count(ASK) >= 1);
    assert_eq!(h.mock.remote_write_calls(), 0, "{:?}", h.mock.calls());
    assert!(!synclone_rclone::REMOTE_WRITE_CALLS.contains(&ASK));
}
