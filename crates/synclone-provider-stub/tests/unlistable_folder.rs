//! One folder in a cloud that can never be listed (OneDrive's locked
//! Personal Vault: "ObjectHandle is Invalid", seen in the 4 Dec retest's
//! logs). Every full check of the cloud failed on it, so nothing else in
//! that cloud was checked for changes either.

mod common;

use common::*;
use synclone_core::*;

#[tokio::test]
async fn a_folder_that_cannot_be_listed_does_not_stop_the_check() {
    let h = harness().await;
    h.put("docs/a.txt", b"a");
    h.put("Personal Vault/secret.txt", b"s");
    h.mock.set_unlistable(FS, "Personal Vault");
    let r = h
        .eng
        .poll_drive(h.d.id)
        .await
        .expect("the check goes on past the folder");
    assert!(h.item("docs/a.txt").is_some(), "{r:?}");
    assert!(h.item("Personal Vault").is_some(), "the folder itself is known");
    // A later change elsewhere is still seen.
    h.put("docs/b.txt", b"b");
    h.eng.poll_drive(h.d.id).await.unwrap();
    assert!(h.item("docs/b.txt").is_some());
    // Nothing under the folder is ever read as deleted.
    assert!(h.eng.trash_list().unwrap().is_empty());
    // Said once in Recent activity, in plain words.
    let notes: Vec<_> = h
        .eng
        .db
        .activity(50)
        .unwrap()
        .into_iter()
        .filter(|a| a.message.contains("Personal Vault"))
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(!notes[0].message.contains("ObjectHandle"), "{}", notes[0].message);
}
