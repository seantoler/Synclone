//! Bug 4 of the alpha.1 trial: false conflicts, only on Drime. Drime
//! reports no hash and cannot keep modification times; each upload is
//! stamped with the server's time, to the second (measured live, D-037).
//! So "is the local file the same as the cloud's?" could never answer yes,
//! and every situation that asks it made a conflict copy of an unchanged
//! file. The mock's `like_drime` mode behaves the same way.

mod common;

use common::*;
use synclone_rclone::{ErrorKind, MockRclone};

async fn drime() -> H {
    harness_with(MockRclone::new().like_drime(), None).await
}

#[tokio::test]
async fn the_drime_drive_has_no_hash_and_no_kept_times() {
    let h = drime().await;
    assert_eq!(h.d.hash_type, None);
    assert!(!h.d.keeps_mod_times);
}

/// An upload that reached the server but whose answer was lost (a dropped
/// connection, a timeout) is retried. The retry finds the file already in
/// the cloud with no baseline here: that is the same file, not a conflict.
#[tokio::test]
async fn an_upload_whose_answer_was_lost_is_not_a_conflict() {
    let h = drime().await;
    h.write_local("music/song.mp3", &vec![7u8; 50_000]);
    h.mock.fail_after_next("operations/copyfile", ErrorKind::Network);
    h.sync().await;
    h.sync().await;
    assert_eq!(h.remote("music/song.mp3").map(|b| b.len()), Some(50_000));
    assert!(
        h.conflict_copies("music").is_empty(),
        "{:?}",
        h.conflict_copies("music")
    );
    assert!(
        h.remote_conflict_copies().is_empty(),
        "{:?}",
        h.remote_conflict_copies()
    );
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    let it = h.item("music/song.mp3").unwrap();
    assert!(it.synced.is_some() && !it.dirty, "{it:?}");
}

/// Rule 9 with the same content on both sides (for example the same photo
/// copied into the folder that the cloud already has): kept as one file.
#[tokio::test]
async fn the_same_file_on_both_sides_is_one_file() {
    let h = drime().await;
    h.put("photos/a.jpg", b"the same photo");
    h.write_local("photos/a.jpg", b"the same photo");
    h.sync().await;
    assert!(
        h.conflict_copies("photos").is_empty(),
        "{:?}",
        h.conflict_copies("photos")
    );
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    let it = h.item("photos/a.jpg").unwrap();
    assert!(it.synced.is_some() && !it.dirty);
    // Different content still keeps both.
    h.put("photos/b.jpg", b"cloud photo b");
    h.write_local("photos/b.jpg", b"local photo B");
    h.sync().await;
    assert_eq!(h.conflict_copies("photos").len(), 1);
}

/// After uploads, repeated polls and syncs change nothing: no conflicts,
/// no uploads again (the server's time is the baseline).
#[tokio::test]
async fn uploaded_files_stay_in_sync_over_many_polls() {
    let h = drime().await;
    for i in 0..5 {
        h.write_local(&format!("f{i}.jpg"), format!("photo {i}").as_bytes());
    }
    h.sync().await;
    h.mock.clear_calls();
    for _ in 0..5 {
        h.clock.advance(60_000);
        h.sync().await;
    }
    assert_eq!(h.mock.count("operations/copyfile"), 0, "{:?}", h.mock.calls());
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
}
