//! What the rounds of 10 Dec in the test machine found (D-055), against
//! the fake cloud:
//!
//! * 2a on OneDrive, twice: making a folder inside a folder made a moment
//!   before was answered with "itemNotFound: Item not found" (Microsoft
//!   did not know the new parent yet). Synclone read "not found" as final,
//!   and the folder stood in "What needs attention" until the next look
//!   made it. An answer that passes by itself must never end there.
//! * For some hours Microsoft answered every call for the test account
//!   with "accessDenied", later with "invalid_grant" for its sign-in, and
//!   then let go. The drive said "Syncing" all the while, every step was
//!   "tried again" towards its fifty tries, and nothing said why.

mod common;

use common::*;

/// What OneDrive answered on 10 Dec (rclone.log of round 20261209-192312):
/// rc's status 500 with this text.
const ONEDRIVE_PARENT_NOT_KNOWN_YET: &str = "failed to make directory: itemNotFound: Item not found";
/// Google Drive's words for a parent it does not know (yet).
const GOOGLE_PARENT_NOT_KNOWN_YET: &str =
    "failed to make directory: googleapi: Error 404: File not found: 1AbCdEfGhIjK., notFound";
/// A plain 404, as a service behind rclone's HTTP client gives it (Drime).
const PLAIN_404: &str = "failed to make directory: 404 Not Found";

fn could_not_lines(h: &H) -> Vec<String> {
    h.eng
        .db
        .activity(500)
        .unwrap()
        .into_iter()
        .map(|a| a.message)
        .filter(|m| m.starts_with("Could not"))
        .collect()
}

async fn a_new_folder_is_made_quietly_when_the_cloud_first_answers(status: u16, message: &str, times: usize) {
    let h = harness().await;
    h.write_local("c2/a/report final.txt", b"the report");
    h.mock.answer_next("operations/mkdir", status, message, times);
    for _ in 0..8 {
        h.sync().await;
        assert!(
            h.eng.failed_steps().unwrap().is_empty(),
            "nothing may stand in What needs attention while the cloud catches up: {:#?}",
            h.eng.failed_steps().unwrap()
        );
        h.clock.advance(400_000);
    }
    assert_eq!(h.remote("c2/a/report final.txt").unwrap(), b"the report");
    assert!(h.mock.exists(FS, "c2/a"), "the folder is in the cloud");
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert!(
        could_not_lines(&h).is_empty(),
        "nothing was shown as failing: {:#?}",
        could_not_lines(&h)
    );
}

/// The 10 Dec case, with OneDrive's own answer, given once.
#[tokio::test]
async fn onedrive_not_knowing_a_new_parent_folder_yet_does_not_need_attention() {
    a_new_folder_is_made_quietly_when_the_cloud_first_answers(500, ONEDRIVE_PARENT_NOT_KNOWN_YET, 1).await;
}

/// The same answer twice running: still made, still quiet.
#[tokio::test]
async fn onedrive_not_knowing_a_new_parent_folder_twice_running_does_not_need_attention() {
    a_new_folder_is_made_quietly_when_the_cloud_first_answers(500, ONEDRIVE_PARENT_NOT_KNOWN_YET, 2).await;
}

#[tokio::test]
async fn google_drive_not_knowing_a_new_parent_folder_yet_does_not_need_attention() {
    a_new_folder_is_made_quietly_when_the_cloud_first_answers(500, GOOGLE_PARENT_NOT_KNOWN_YET, 1).await;
}

#[tokio::test]
async fn a_plain_not_found_for_a_new_folder_does_not_need_attention() {
    a_new_folder_is_made_quietly_when_the_cloud_first_answers(404, PLAIN_404, 1).await;
}

/// A cloud that goes on answering "not found" for a new folder is tried
/// again at the usual pace and never dropped as hopeless at the first
/// answer; while it is tried, What needs attention stays empty.
#[tokio::test]
async fn a_new_folder_the_cloud_keeps_refusing_is_tried_again_and_not_given_up_at_once() {
    let h = harness().await;
    h.write_local("c2/a/report final.txt", b"the report");
    h.mock
        .answer_next("operations/mkdir", 500, ONEDRIVE_PARENT_NOT_KNOWN_YET, 6);
    h.sync().await;
    assert!(
        h.eng.failed_steps().unwrap().is_empty(),
        "{:#?}",
        h.eng.failed_steps().unwrap()
    );
    for _ in 0..12 {
        h.clock.advance(400_000);
        h.sync().await;
        assert!(
            h.eng.failed_steps().unwrap().is_empty(),
            "{:#?}",
            h.eng.failed_steps().unwrap()
        );
    }
    assert_eq!(h.remote("c2/a/report final.txt").unwrap(), b"the report");
}

/// What Microsoft answered for the whole drive on 10 Dec, first so...
const ONEDRIVE_ACCESS_DENIED: &str = "failed to get root: accessDenied: Access denied";
/// ...and later so.
const ONEDRIVE_INVALID_GRANT: &str = "failed to get root: Get \"https://graph.microsoft.com/v1.0/drives/a5b84c99c87c9e84/root\": couldn't fetch token: invalid_grant: maybe token expired? - try refreshing with \"rclone config reconnect onedrive:\"";

/// What the service's loops do, each on its own: look at the folder,
/// look at the cloud, run what is waiting. One failing does not stop the
/// others.
async fn look(h: &H) {
    let _ = h.eng.scan_drive(h.d.id);
    let _ = h.eng.poll_drive(h.d.id).await;
    let _ = h.eng.run_until_idle(false, 5).await;
}

async fn a_hold_by_the_service_is_waited_out(message: &str) {
    let h = harness().await;
    h.write_local("kept/here.txt", b"made here before");
    h.put("kept/cloud only.txt", b"in the cloud before");
    h.sync().await;
    assert!(h.eng.waiting_for_service(h.d.id).is_none());

    // The service starts refusing. Meanwhile: a new file here, an edit
    // here, and a file opened that is only in the cloud.
    h.mock.set_refusing(Some(message));
    h.write_local("kept/new during the hold.txt", b"made while the service refused");
    h.write_local("kept/here.txt", b"edited while the service refused, and longer");
    h.mock.clear_calls();
    // A day, looked at every five minutes as the service's loops do:
    // more than the fifty tries a failing step has.
    for round in 0..288 {
        look(&h).await;
        assert!(
            h.eng.failed_steps().unwrap().is_empty(),
            "round {round}: nothing is failed for good while the service refuses: {:#?}",
            h.eng.failed_steps().unwrap()
        );
        h.clock.advance(300_000);
    }
    let why = h
        .eng
        .waiting_for_service(h.d.id)
        .expect("the drive says it is waiting for the service");
    assert!(
        why.contains("is not letting Synclone")
            && why.contains("by itself")
            && !why.contains("accessDenied")
            && !why.contains("invalid_grant"),
        "plain words, no technical text: {why}"
    );
    assert!(
        could_not_lines(&h).is_empty(),
        "no step is shown as failing: {:#?}",
        could_not_lines(&h)
    );
    let said: Vec<String> = h
        .eng
        .db
        .activity(500)
        .unwrap()
        .into_iter()
        .map(|a| a.message)
        .filter(|m| m.contains("is not letting Synclone"))
        .collect();
    assert_eq!(said.len(), 1, "said once in Recent activity: {said:#?}");
    // Everything is kept.
    assert_eq!(
        h.read_local("kept/new during the hold.txt").unwrap(),
        b"made while the service refused"
    );
    assert_eq!(
        h.read_local("kept/here.txt").unwrap(),
        b"edited while the service refused, and longer"
    );
    assert!(
        h.item("kept/cloud only.txt").is_some(),
        "what is only in the cloud is still listed here"
    );
    assert!(h.recycled().is_empty());
    // And the service was not hammered: a question now and then, not one
    // per waiting step per look.
    let asked = h.mock.calls().iter().filter(|c| c.starts_with("operations/")).count();
    assert!(asked <= 600, "{asked} calls in a day of being refused");

    // The service lets go: everything carries on by itself.
    h.mock.set_refusing(None);
    for _ in 0..4 {
        h.clock.advance(300_000);
        look(&h).await;
    }
    assert!(h.eng.waiting_for_service(h.d.id).is_none(), "no longer waiting");
    assert_eq!(
        h.remote("kept/new during the hold.txt").unwrap(),
        b"made while the service refused"
    );
    assert_eq!(
        h.remote("kept/here.txt").unwrap(),
        b"edited while the service refused, and longer"
    );
    assert!(h.eng.failed_steps().unwrap().is_empty());
    assert!(could_not_lines(&h).is_empty(), "{:#?}", could_not_lines(&h));
    assert!(
        h.eng
            .db
            .activity(500)
            .unwrap()
            .iter()
            .any(|a| a.message.contains("again") && !a.is_error),
        "Recent activity says that syncing goes on"
    );
}

#[tokio::test]
async fn a_drive_whose_service_answers_access_denied_for_hours_waits_and_carries_on_by_itself() {
    a_hold_by_the_service_is_waited_out(ONEDRIVE_ACCESS_DENIED).await;
}

#[tokio::test]
async fn a_drive_whose_sign_in_is_not_accepted_for_hours_waits_and_carries_on_by_itself() {
    a_hold_by_the_service_is_waited_out(ONEDRIVE_INVALID_GRANT).await;
}

/// "Access denied" for one file or folder is not the service refusing the
/// account: the drive is not held for it.
#[tokio::test]
async fn access_denied_for_one_folder_does_not_hold_the_drive() {
    let h = harness().await;
    h.write_local("a/one.txt", b"one");
    h.mock
        .answer_next("operations/copyfile", 500, "accessDenied: Access denied", 1);
    h.sync().await;
    assert!(h.eng.waiting_for_service(h.d.id).is_none());
}
