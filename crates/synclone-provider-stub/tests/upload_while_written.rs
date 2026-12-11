//! A file still being written when its step looked at it: the step took
//! its size and time, then asked whether the file was open, and the
//! program writing it had just closed it. The upload went ahead with the
//! size and time of the file half-written, so afterwards the file looked
//! changed and was sent again. Check 12 on Drime, 11 Dec: a 4097 MB file
//! recorded as 4262461440 bytes, the step still busy minutes after
//! "Uploaded" and the icon never a tick. The file is uploaded once, whole,
//! and recorded as it is.

mod common;

use common::*;
use synclone_core::provider::ProviderEvent;

async fn settle(h: &H) {
    for _ in 0..6 {
        h.clock.advance(5_000);
        h.sync().await;
    }
}

async fn uploaded_once_when_the_writer_finishes_during_the_look(h: H) {
    let p = "c12/large.bin";
    let whole: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    h.write_local(p, &whole[..200_000]);
    let rest = whole.clone();
    let path = h.local(p);
    // The writer finishes just as Synclone asks whether the file is open.
    h.stub.when_asked_if_open(h.d.id, &rp(p), move || {
        std::fs::write(&path, &rest).unwrap();
    });
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp(p),
        })
        .unwrap();
    settle(&h).await;
    assert_eq!(h.remote(p).as_deref(), Some(&whole[..]), "the cloud has the whole file");
    assert_eq!(
        h.mock.count("operations/copyfile"),
        1,
        "uploaded once, not again for the bytes written meanwhile"
    );
    let it = h.item(p).unwrap();
    assert!(!it.dirty, "recorded as it is: {it:?}");
    assert_eq!(it.local_base.map(|l| l.size), Some(whole.len() as i64));
    assert!(h.eng.db.ops(None).unwrap().is_empty(), "{:?}", h.eng.db.ops(None));
}

#[tokio::test]
async fn a_file_finished_during_the_look_is_uploaded_once_where_the_content_decides() {
    let h = harness_with(
        synclone_rclone::MockRclone::new().like_drime().with_content_tags(),
        None,
    )
    .await;
    uploaded_once_when_the_writer_finishes_during_the_look(h).await;
}

#[tokio::test]
async fn a_file_finished_during_the_look_is_uploaded_once() {
    uploaded_once_when_the_writer_finishes_during_the_look(harness().await).await;
}
