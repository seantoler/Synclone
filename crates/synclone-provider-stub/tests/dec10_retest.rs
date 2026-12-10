//! What the rounds of 10 Dec in the test machine found (D-055), against
//! the fake cloud:
//!
//! * 2a on OneDrive, twice: making a folder inside a folder made a moment
//!   before was answered with "itemNotFound: Item not found" (Microsoft
//!   did not know the new parent yet). Synclone read "not found" as final,
//!   and the folder stood in "What needs attention" until the next look
//!   made it. An answer that passes by itself must never end there.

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
    h.mock.answer_next("operations/mkdir", 500, ONEDRIVE_PARENT_NOT_KNOWN_YET, 6);
    h.sync().await;
    assert!(h.eng.failed_steps().unwrap().is_empty(), "{:#?}", h.eng.failed_steps().unwrap());
    for _ in 0..12 {
        h.clock.advance(400_000);
        h.sync().await;
        assert!(h.eng.failed_steps().unwrap().is_empty(), "{:#?}", h.eng.failed_steps().unwrap());
    }
    assert_eq!(h.remote("c2/a/report final.txt").unwrap(), b"the report");
}
