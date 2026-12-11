//! OneDrive's locked Personal Vault on a whole-cloud drive (rounds of
//! 10 Dec): every check listed it again, and each listing put two errors
//! in rclone's log (42 in one round's log). It is now listed once; then
//! left alone while OneDrive reports the folder unchanged, and tried again
//! when it changes, after a day, or when Synclone starts again. People
//! hear of it only when it hides files: OneDrive reports a folder's total
//! size, and an empty vault hides nothing.

mod common;

use common::*;

const VAULT: &str = "Personal Vault";

fn notes(h: &H) -> usize {
    h.eng
        .db
        .activity(100)
        .unwrap()
        .into_iter()
        .filter(|a| a.message.contains(VAULT))
        .count()
}

async fn checks(h: &H, n: usize) {
    for _ in 0..n {
        h.clock.advance(60_000);
        h.eng.poll_drive(h.d.id).await.unwrap();
    }
}

#[tokio::test]
async fn an_empty_locked_vault_is_listed_once_and_not_shown() {
    let h = harness().await;
    h.put("docs/a.txt", b"a");
    synclone_rclone::RcloneApi::mkdir(&h.mock, FS, VAULT).await.unwrap();
    h.mock.set_folder_size(VAULT, 0);
    h.mock.set_unlistable(FS, VAULT);
    checks(&h, 10).await;
    assert_eq!(h.mock.listings_of(VAULT), 1, "listed at every check");
    assert_eq!(notes(&h), 0, "an empty vault hides nothing: nothing to tell");
    // The rest is still checked.
    h.put("docs/b.txt", b"b");
    checks(&h, 1).await;
    assert!(h.item("docs/b.txt").is_some());
}

#[tokio::test]
async fn a_locked_vault_with_files_is_said_once() {
    let h = harness().await;
    h.put(&format!("{VAULT}/secret.txt"), b"s");
    h.mock.set_folder_size(VAULT, 1);
    h.mock.set_unlistable(FS, VAULT);
    checks(&h, 10).await;
    assert_eq!(h.mock.listings_of(VAULT), 1);
    assert_eq!(notes(&h), 1, "said once, as it hides files");
}

#[tokio::test]
async fn the_vault_is_tried_again_when_it_changes_or_after_a_day() {
    let h = harness().await;
    synclone_rclone::RcloneApi::mkdir(&h.mock, FS, VAULT).await.unwrap();
    h.mock.set_folder_size(VAULT, 0);
    h.mock.set_unlistable(FS, VAULT);
    checks(&h, 3).await;
    assert_eq!(h.mock.listings_of(VAULT), 1);
    // Something was put in it: OneDrive reports a new size.
    h.mock.set_folder_size(VAULT, 2048);
    checks(&h, 3).await;
    assert_eq!(h.mock.listings_of(VAULT), 2, "tried again once it changed");
    assert_eq!(notes(&h), 1, "now it hides files: said");
    // A day on, it is tried again; unlocked, its files come in.
    h.put(&format!("{VAULT}/kept.txt"), b"k");
    h.mock.set_listable(FS, VAULT);
    h.clock.advance(24 * 3600 * 1000);
    checks(&h, 1).await;
    assert_eq!(h.mock.listings_of(VAULT), 3);
    assert!(h.item(&format!("{VAULT}/kept.txt")).is_some());
}
