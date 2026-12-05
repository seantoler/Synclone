//! Uninstalling while keeping Synclone's data, then installing again
//! (finding 1 of the 4 Dec retest; D-044): the uninstall released the
//! folder (cloud-only placeholders removed, downloads kept as ordinary
//! files); the next start connects the drive again, with the placeholders
//! back and nothing treated as deleted.

mod common;

use common::*;
use synclone_core::engine::drives::mark_released_by_uninstall;
use synclone_core::*;

#[tokio::test]
async fn a_reinstall_carries_on_where_the_uninstall_left_off() {
    let h = harness().await;
    h.put("docs/a.txt", b"downloaded");
    h.put("docs/b.txt", b"only in the cloud");
    h.sync().await;
    h.open("docs/a.txt").await;
    h.sync().await;
    assert!(h.is_placeholder("docs/b.txt"));
    assert_eq!(h.read_local("docs/a.txt").unwrap(), b"downloaded");

    // The uninstall: the cloud-only placeholder goes, the download stays.
    let mut stub = h.local("docs/b.txt").into_os_string();
    stub.push(".sclstub");
    std::fs::remove_file(stub).unwrap();
    let calls_before = h.mock.calls().len();
    let writes_before = h.mock.remote_write_calls();
    let ids = mark_released_by_uninstall(&h.eng.db, h.stub.root(), &[h.local("docs/b.txt")]).unwrap();
    assert_eq!(ids, vec![h.d.id]);
    assert_eq!(h.eng.drive(h.d.id).unwrap().state, DriveState::Disconnected);

    // The next install starts.
    let back = h.eng.resume_after_uninstall().await.unwrap();
    assert_eq!(back.len(), 1);
    h.sync().await;
    assert_eq!(h.eng.drive(h.d.id).unwrap().state, DriveState::Connected);
    assert!(h.is_placeholder("docs/b.txt"), "the cloud-only file is shown again");
    assert_eq!(h.read_local("docs/a.txt").unwrap(), b"downloaded");
    assert!(h.eng.trash_list().unwrap().is_empty(), "nothing is treated as deleted");
    assert_eq!(h.remote("docs/b.txt").unwrap(), b"only in the cloud");
    assert_eq!(
        h.mock.remote_write_calls(),
        writes_before,
        "{:?}",
        &h.mock.calls()[calls_before..]
    );
    // Only once.
    assert!(h.eng.resume_after_uninstall().await.unwrap().is_empty());
}
