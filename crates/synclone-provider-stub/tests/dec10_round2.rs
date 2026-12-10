//! What the round `20261209-211610` left open, against the fake cloud.
//!
//! * 8a, three times (rounds 124801, 163552, 211610): two files of the
//!   same size, written in the same tick of the clock, were swapped
//!   between two drives. The file that came in was still waiting to be
//!   looked at when the other left; the drive took "one synced file gone,
//!   one new file of exactly its size and time in the same folder" for a
//!   rename and renamed the file in the cloud. A move to another drive is
//!   a copy: nothing may leave a cloud because of it.

mod common;

use common::*;
use synclone_core::*;
use synclone_rclone::config_flow::Answer;

const FS_B: &str = "s:";

struct Two {
    h: H,
    b: Drive,
}

async fn two_drives() -> Two {
    let h = harness().await;
    h.mock.add_remote("s");
    let b = h.eng.connect_remote("s", Some("Other")).await.unwrap();
    Two { h, b }
}

impl Two {
    fn path(&self, d: &Drive, p: &str) -> std::path::PathBuf {
        self.h.stub.path_of(d, &rp(p))
    }

    /// What Windows reports when a file is moved from one drive's folder
    /// to the other's (filter.rs, `renamed`).
    fn move_across(&self, from: &Drive, to: &Drive, p: &str) {
        let dst = self.path(to, p);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::rename(self.path(from, p), &dst).unwrap();
        self.h
            .eng
            .handle_event(ProviderEvent::LocalMovedOut {
                drive: from.id,
                path: rp(p),
            })
            .unwrap();
        self.h
            .eng
            .handle_event(ProviderEvent::LocalMovedIn {
                drive: to.id,
                path: rp(p),
                from_drive: from.id,
                from: rp(p),
            })
            .unwrap();
    }

    async fn pass(&self, ms: i64) {
        let mut left = ms;
        while left > 0 {
            self.h.clock.advance(100.min(left));
            left -= 100;
            self.h.eng.run_until_idle(false, 20).await.unwrap();
        }
    }
}

/// The order of the three failures: both files uploaded; B's file moved
/// into A; about two seconds later, while that file still waits to be
/// looked at, A's file moved into B.
async fn swap_two_files_of_the_same_size_and_time(gap_ms: i64) {
    let t = two_drives().await;
    let (a, b) = (t.h.d.clone(), t.b.clone());
    let body = b"moved from one cloud drive to the other\r\n";
    for (d, name) in [(&a, "c8/from A.txt"), (&b, "c8/from B.txt")] {
        let p = t.path(d, name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
    }
    // Written in the same tick of the clock: the same modified time.
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    for (d, name) in [(&a, "c8/from A.txt"), (&b, "c8/from B.txt")] {
        let f = std::fs::OpenOptions::new().write(true).open(t.path(d, name)).unwrap();
        f.set_modified(when).unwrap();
    }
    t.h.eng.sync_drive_now(a.id).await.unwrap();
    t.h.eng.sync_drive_now(b.id).await.unwrap();
    assert!(t.h.mock.get(FS, "c8/from A.txt").is_some());
    assert!(t.h.mock.get(FS_B, "c8/from B.txt").is_some());
    let calls_before = t.h.mock.calls().len();

    t.move_across(&b, &a, "c8/from B.txt");
    t.pass(gap_ms).await;
    t.move_across(&a, &b, "c8/from A.txt");
    t.pass(20_000).await;
    t.h.eng.run_until_idle(true, 50).await.unwrap();

    let moves: Vec<String> = t.h.mock.calls()[calls_before..]
        .iter()
        .filter(|c| c.contains("movefile") || c.contains("operations/move") || c.contains("sync/move"))
        .cloned()
        .collect();
    assert!(moves.is_empty(), "nothing is renamed or moved in a cloud: {moves:#?}");
    for (fs, cloud) in [(FS, "A"), (FS_B, "B")] {
        for name in ["c8/from A.txt", "c8/from B.txt"] {
            assert_eq!(
                t.h.mock.get(fs, name).as_deref(),
                Some(&body[..]),
                "{name} is in the cloud of {cloud} afterwards"
            );
        }
    }
    assert!(
        t.h.eng.db.trash(None).unwrap().is_empty(),
        "nothing went into the Trash"
    );
}

#[tokio::test]
async fn two_alike_files_swapped_between_drives_two_seconds_apart_both_stay_in_both_clouds() {
    swap_two_files_of_the_same_size_and_time(2_000).await;
}

#[tokio::test]
async fn two_alike_files_swapped_between_drives_at_once_both_stay_in_both_clouds() {
    swap_two_files_of_the_same_size_and_time(0).await;
}

#[tokio::test]
async fn two_alike_files_swapped_between_drives_four_seconds_apart_both_stay_in_both_clouds() {
    swap_two_files_of_the_same_size_and_time(4_000).await;
}

/// The window of the three failures: the file that came in is looked at
/// after the other has left and before that one's "moved out" is handled.
#[tokio::test]
async fn two_alike_files_swapped_between_drives_the_second_leaving_just_before_the_first_is_looked_at() {
    for gap in [2_100, 2_300, 2_500, 2_700, 2_900] {
        swap_two_files_of_the_same_size_and_time(gap).await;
    }
}

// ---------------------------------------------------------------- 2d

/// 2d on OneDrive, round 20261209-211610: a synced file renamed three
/// times quickly (`synced 0.txt` to 1, 2, 3). The first rename was made
/// in the cloud; two thousandths of a second later the second found no
/// record of `synced 1.txt`, so the last name was uploaded as a new file
/// and `synced 1.txt` stayed in the cloud.
///
/// `listing_lands_ms`: when a look at the folder in the cloud lands,
/// counted from the start of the renames' run; the first rename is done
/// in the cloud at once and answered 300 ms later.
async fn three_quick_renames_of_a_synced_file(listing_lands_ms: Option<u64>) {
    let h = harness().await;
    h.write_local("c2/d/synced 0.txt", b"renamed three times, synced");
    h.sync().await;
    assert!(h.remote("c2/d/synced 0.txt").is_some());
    h.mock.clear_calls();

    for i in 1..=3 {
        let (from, to) = (format!("c2/d/synced {}.txt", i - 1), format!("c2/d/synced {i}.txt"));
        std::fs::rename(h.local(&from), h.local(&to)).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp(&from),
                to: rp(&to),
            })
            .unwrap();
        h.clock.advance(250);
    }
    h.mock.set_rename_answer_latency(300);
    let look = async {
        if let Some(ms) = listing_lands_ms {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            h.eng.index_dir(&h.d, &rp("c2/d")).await.unwrap();
        }
    };
    let run = async {
        h.eng.run_until_idle(true, 50).await.unwrap();
    };
    tokio::join!(run, look);
    h.mock.set_rename_answer_latency(0);
    h.sync().await;

    let mut names: Vec<String> = h
        .mock
        .store(FS)
        .files
        .keys()
        .filter(|k| k.starts_with("c2/d/"))
        .cloned()
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["c2/d/synced 3.txt".to_string()],
        "one copy, final name only"
    );
    assert_eq!(h.mock.count("operations/copyfile"), 0, "nothing is uploaded again");
    assert_eq!(
        h.read_local("c2/d/synced 3.txt").unwrap(),
        b"renamed three times, synced"
    );
    assert!(h.eng.db.trash(None).unwrap().is_empty(), "nothing went into the Trash");
}

#[tokio::test]
async fn three_quick_renames_of_a_synced_file_leave_one_copy() {
    three_quick_renames_of_a_synced_file(None).await;
}

/// The timing of the failure: the folder is looked at in the cloud after
/// the first rename is done there and before its answer is back.
#[tokio::test]
async fn three_quick_renames_with_a_look_at_the_cloud_between_a_rename_and_its_answer_leave_one_copy() {
    for ms in [50, 100, 150, 200, 250] {
        three_quick_renames_of_a_synced_file(Some(ms)).await;
    }
}

/// And at other moments of the chain.
#[tokio::test]
async fn three_quick_renames_with_a_look_at_the_cloud_at_any_moment_leave_one_copy() {
    for ms in [0, 320, 400, 500, 650, 800, 1_000] {
        three_quick_renames_of_a_synced_file(Some(ms)).await;
    }
}

// ------------------------------------------- a sign-in gone for good

const ONEDRIVE_ACCESS_DENIED: &str = "failed to get root: accessDenied: Access denied";
const ONEDRIVE_INVALID_GRANT: &str = "failed to get root: Get \"https://graph.microsoft.com/v1.0/drives/a5b84c99c87c9e84/root\": couldn't fetch token: invalid_grant: maybe token expired? - try refreshing with \"rclone config reconnect onedrive:\"";

/// A drive on a OneDrive sign-in, with one file synced.
async fn onedrive_drive() -> (H, Drive) {
    let h = harness().await;
    let mut cfg = serde_json::Map::new();
    cfg.insert("type".into(), "onedrive".into());
    h.mock.add_remote_with("onedrive", cfg);
    let d = h.eng.connect_remote("onedrive", Some("OneDrive")).await.unwrap();
    let p = h.stub.path_of(&d, &rp("kept/here.txt"));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"here before the hold").unwrap();
    h.eng.sync_drive_now(d.id).await.unwrap();
    assert!(h.mock.get("onedrive:", "kept/here.txt").is_some());
    (h, d)
}

async fn look_at(h: &H, d: &Drive) {
    let _ = h.eng.scan_drive(d.id);
    let _ = h.eng.poll_drive(d.id).await;
    let _ = h.eng.run_until_idle(false, 5).await;
}

/// A hold says nothing about signing in for a day, then asks for it
/// once; and stops asking when the service lets Synclone in after all.
#[tokio::test]
async fn a_hold_longer_than_a_day_asks_the_user_to_sign_in_again() {
    let (h, d) = onedrive_drive().await;
    h.mock.set_refusing(Some(ONEDRIVE_ACCESS_DENIED));
    for _ in 0..(23 * 12) {
        h.clock.advance(300_000);
        look_at(&h, &d).await;
        assert!(h.eng.waiting_for_service(d.id).is_some());
        assert_eq!(h.eng.sign_in_needed(d.id), None, "within a day it is only waited out");
    }
    for _ in 0..(2 * 12) {
        h.clock.advance(300_000);
        look_at(&h, &d).await;
    }
    let text = h
        .eng
        .sign_in_needed(d.id)
        .expect("after a day the user is asked to sign in again");
    assert!(text.contains("OneDrive") && text.contains("Sign in"), "{text}");
    assert!(
        h.eng.failed_steps().unwrap().is_empty(),
        "still nothing failed for good"
    );
    h.mock.set_refusing(None);
    h.clock.advance(300_000);
    look_at(&h, &d).await;
    assert_eq!(h.eng.sign_in_needed(d.id), None);
    assert_eq!(h.eng.waiting_for_service(d.id), None);
}

/// The service says the sign-in itself is no longer valid: asked at once.
#[tokio::test]
async fn a_sign_in_the_service_calls_invalid_asks_the_user_to_sign_in_again_at_once() {
    let (h, d) = onedrive_drive().await;
    h.mock.set_refusing(Some(ONEDRIVE_INVALID_GRANT));
    h.clock.advance(60_000);
    look_at(&h, &d).await;
    let text = h.eng.sign_in_needed(d.id).expect("asked to sign in again");
    assert!(text.contains("no longer accepts"), "{text}");
    assert!(h.eng.failed_steps().unwrap().is_empty());
    // Still waited out as before: it carries on by itself if the service does.
    assert!(h.eng.waiting_for_service(d.id).is_some());
}

/// Synclone was started again during a hold: the day is not counted anew.
#[tokio::test]
async fn a_hold_is_counted_from_its_start_across_a_restart() {
    let (h, d) = onedrive_drive().await;
    h.mock.set_refusing(Some(ONEDRIVE_ACCESS_DENIED));
    h.clock.advance(60_000);
    look_at(&h, &d).await;
    h.clock.advance(20 * 3_600_000);
    // What a restart forgets.
    h.eng.forget_holds_for_test();
    look_at(&h, &d).await;
    assert_eq!(h.eng.sign_in_needed(d.id), None);
    h.clock.advance(5 * 3_600_000);
    look_at(&h, &d).await;
    assert!(h.eng.sign_in_needed(d.id).is_some(), "25 hours in all");
}

async fn approve_the_browser(mock: synclone_rclone::MockRclone) {
    for _ in 0..500 {
        if mock.oauth_pending().is_some() {
            mock.complete_oauth(true);
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no sign-in was started");
}

/// Signing in again: the drive carries on through the new sign-in, with
/// no write or delete in the cloud because of it and nothing lost here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_again_to_the_same_account_carries_on_where_it_stopped() {
    let (h, d) = onedrive_drive().await;
    h.mock.set_refusing(Some(ONEDRIVE_INVALID_GRANT));
    let p = h.stub.path_of(&d, &rp("kept/made during the hold.txt"));
    std::fs::write(&p, b"made while signed out").unwrap();
    h.clock.advance(60_000);
    look_at(&h, &d).await;
    assert!(h.eng.sign_in_needed(d.id).is_some());

    h.mock.next_sign_in_reaches_account_of("onedrive:");
    h.mock.set_refusing(None);
    h.mock.clear_calls();
    let approver = tokio::spawn(approve_the_browser(h.mock.clone()));
    let after = h
        .eng
        .sign_in_again(d.id, &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap();
    approver.await.unwrap();
    assert_ne!(after.remote_name, "onedrive");
    assert_eq!(after.id, d.id);
    assert_eq!(
        h.mock.remote_write_calls(),
        0,
        "signing in again writes nothing to the cloud"
    );
    assert_eq!(h.eng.sign_in_needed(d.id), None);
    assert_eq!(h.eng.waiting_for_service(d.id), None);
    assert!(
        !h.mock.list_remotes_sync().contains(&"onedrive".to_string()),
        "the old sign-in is put away"
    );

    h.eng.sync_drive_now(d.id).await.unwrap();
    let fs = format!("{}:", after.remote_name);
    assert_eq!(
        h.mock.get(&fs, "kept/made during the hold.txt").as_deref(),
        Some(&b"made while signed out"[..])
    );
    assert_eq!(
        h.mock.get(&fs, "kept/here.txt").as_deref(),
        Some(&b"here before the hold"[..])
    );
    assert_eq!(
        std::fs::read(h.stub.path_of(&d, &rp("kept/here.txt"))).unwrap(),
        b"here before the hold"
    );
    assert_eq!(
        h.mock.count("operations/deletefile") + h.mock.count("operations/purge"),
        0
    );
    assert!(h.eng.db.trash(None).unwrap().is_empty());
}

/// A sign-in to some other account changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn signing_in_again_to_another_account_is_refused_and_changes_nothing() {
    let (h, d) = onedrive_drive().await;
    h.mock.set_refusing(Some(ONEDRIVE_INVALID_GRANT));
    h.clock.advance(60_000);
    look_at(&h, &d).await;
    h.mock.set_refusing(None);
    h.mock.clear_calls();
    let approver = tokio::spawn(approve_the_browser(h.mock.clone()));
    let err = h
        .eng
        .sign_in_again(d.id, &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap_err();
    approver.await.unwrap();
    assert!(format!("{err:#}").contains("different OneDrive account"), "{err:#}");
    assert_eq!(h.eng.drive(d.id).unwrap().remote_name, "onedrive");
    assert_eq!(
        h.mock.list_remotes_sync(),
        vec!["onedrive".to_string(), "r".to_string()]
    );
    assert_eq!(h.mock.remote_write_calls(), 0);
    assert_eq!(
        std::fs::read(h.stub.path_of(&d, &rp("kept/here.txt"))).unwrap(),
        b"here before the hold"
    );
}

// ------------------------------------------- the drive's folder deleted

/// CI on #29 (and three times by 8 Dec, D-051): the drive's folder was
/// deleted and the drive never disconnected. Every waiting step that
/// finds the folder gone puts the folder check off by two seconds and
/// waits two and a half itself; with a few such steps out of step, one
/// always runs before the check is due, and the check never runs.
#[tokio::test]
async fn a_deleted_drive_folder_disconnects_the_drive_while_other_steps_keep_waiting() {
    let h = harness().await;
    for p in ["d/x.txt", "y.txt", "z.txt"] {
        h.write_local(p, p.as_bytes());
    }
    h.sync().await;
    let before = h.mock.remote_write_calls();
    std::fs::remove_dir_all(h.local("")).unwrap();
    // Windows' notices of the delete, a few hundred ms apart.
    for p in ["d", "y.txt", "d/x.txt"] {
        h.eng
            .handle_event(ProviderEvent::LocalDeleted {
                drive: h.d.id,
                path: rp(p),
            })
            .unwrap();
        h.clock.advance(300);
    }
    let mut waited = 0;
    while h.eng.drive(h.d.id).unwrap().state != DriveState::Disconnected {
        assert!(
            waited < 20_000,
            "the drive is still connected after 20 s: {:#?}",
            h.eng.db.ops(None).unwrap()
        );
        h.clock.advance(100);
        waited += 100;
        h.eng.run_until_idle(false, 5).await.unwrap();
    }
    assert_eq!(h.mock.remote_write_calls(), before, "nothing changed in the cloud");
    assert!(h.eng.db.trash(None).unwrap().is_empty());
}

// ------------------------------------- 2d on Drime, round 20261209-232213

/// Three renames of a synced file, queued as Windows reports them.
async fn three_renames_queued() -> H {
    let h = harness().await;
    h.write_local("c2/d/synced 0.txt", b"renamed three times, synced");
    h.sync().await;
    for i in 1..=3 {
        let (from, to) = (format!("c2/d/synced {}.txt", i - 1), format!("c2/d/synced {i}.txt"));
        std::fs::rename(h.local(&from), h.local(&to)).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp(&from),
                to: rp(&to),
            })
            .unwrap();
        h.clock.advance(250);
    }
    h.mock.clear_calls();
    h
}

fn only_the_final_name(h: &H) {
    let mut names: Vec<String> = h
        .mock
        .store(FS)
        .files
        .keys()
        .filter(|k| k.starts_with("c2/d/"))
        .cloned()
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["c2/d/synced 3.txt".to_string()],
        "one copy, final name only"
    );
    assert_eq!(h.mock.count("operations/copyfile"), 0, "nothing is uploaded again");
}

/// The first rename takes Drime ten seconds; another runner (the
/// service's own loop beside a Refresh) looks for due steps meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_quick_renames_while_the_first_is_slow_and_two_runners_look_leave_one_copy() {
    let h = three_renames_queued().await;
    h.clock.advance(5_000);
    h.mock.set_rename_answer_latency(400);
    let a = h.eng.run_until_idle(false, 20);
    let b = async {
        for _ in 0..20 {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            h.eng.run_due().await.unwrap();
        }
    };
    let (ra, _) = tokio::join!(a, b);
    ra.unwrap();
    h.mock.set_rename_answer_latency(0);
    h.eng.run_until_idle(true, 50).await.unwrap();
    only_the_final_name(&h);
}

/// The first rename is answered with an error that passes (Drime said
/// "429 Too Many Requests" in the same round) and waits to be tried again;
/// the second must wait for it.
#[tokio::test]
async fn three_quick_renames_when_the_first_has_to_be_tried_again_leave_one_copy() {
    let h = three_renames_queued().await;
    h.mock
        .answer_next("operations/movefile", 429, "429 Too Many Requests", 1);
    for _ in 0..200 {
        h.clock.advance(500);
        h.eng.run_until_idle(false, 5).await.unwrap();
    }
    h.eng.run_until_idle(true, 50).await.unwrap();
    only_the_final_name(&h);
}

/// Another step on the first rename's new name is waiting from before
/// (a look Windows asked for): the runner takes one step per name at a
/// time, so the rename waits a turn; the second rename must wait too.
#[tokio::test]
async fn three_quick_renames_when_another_step_waits_on_the_first_new_name_leave_one_copy() {
    let h = harness().await;
    h.write_local("c2/d/synced 0.txt", b"renamed three times, synced");
    h.sync().await;
    h.eng.enqueue_reconcile(h.d.id, &rp("c2/d/synced 1.txt"), 0).unwrap();
    for i in 1..=3 {
        let (from, to) = (format!("c2/d/synced {}.txt", i - 1), format!("c2/d/synced {i}.txt"));
        std::fs::rename(h.local(&from), h.local(&to)).unwrap();
        h.eng
            .handle_event(ProviderEvent::LocalRenamed {
                drive: h.d.id,
                from: rp(&from),
                to: rp(&to),
            })
            .unwrap();
        h.clock.advance(250);
    }
    h.mock.clear_calls();
    for _ in 0..40 {
        h.clock.advance(500);
        h.eng.run_until_idle(false, 5).await.unwrap();
    }
    h.eng.run_until_idle(true, 50).await.unwrap();
    only_the_final_name(&h);
}
