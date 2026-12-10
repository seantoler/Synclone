//! O3 of the 10 Dec round: with a whole OneDrive connected, the locked
//! Personal Vault is passed over quietly. Nothing about it ever shows as
//! "Attention needed", whatever looks at it (the full check, the check of
//! open folders, Explorer opening it, Refresh, a pin), and the rest of the
//! drive goes on syncing in both directions.

mod common;

use common::*;
use synclone_core::provider::ProviderEvent;
use synclone_core::*;

const VAULT: &str = "Personal Vault";

fn nothing_needs_attention(h: &H, when: &str) {
    let failed = h.eng.failed_steps().unwrap();
    assert!(failed.is_empty(), "{when}: failed steps {failed:#?}");
    assert!(
        h.eng.db.unsyncable_items(h.d.id).unwrap().is_empty(),
        "{when}: {:?}",
        h.eng.db.unsyncable_items(h.d.id).unwrap()
    );
    let d = h.eng.drive(h.d.id).unwrap();
    assert_eq!(d.attention, None, "{when}");
    assert_eq!(d.state, DriveState::Connected, "{when}");
    assert!(h.eng.open_conflicts().unwrap().is_empty(), "{when}");
}

async fn settle(h: &H) {
    for _ in 0..8 {
        h.clock.advance(400_000);
        h.sync().await;
    }
}

#[tokio::test]
async fn the_personal_vault_is_passed_over_quietly_and_the_rest_keeps_syncing() {
    let h = harness().await;
    h.put("docs/a.txt", b"a");
    h.put(&format!("{VAULT}/secret.txt"), b"s");
    h.mock.set_unlistable(FS, VAULT);
    settle(&h).await;
    nothing_needs_attention(&h, "after the first checks");
    assert!(h.item("docs/a.txt").is_some());

    // Explorer opens the folder; it stays open (a hot folder).
    h.eng
        .handle_event(ProviderEvent::FolderEnumerated {
            drive: h.d.id,
            path: rp(VAULT),
        })
        .unwrap();
    h.stub.set_open_folders(vec![(h.d.id, rp(VAULT))]);
    for _ in 0..4 {
        h.clock.advance(60_000);
        let _ = h.eng.poll_hot(h.d.id).await;
        h.sync().await;
    }
    nothing_needs_attention(&h, "with the folder open in Explorer");

    // "Always keep on this device" on the folder, and Refresh.
    h.eng
        .handle_event(ProviderEvent::PinRequested {
            drive: h.d.id,
            path: rp(VAULT),
            recursive: true,
        })
        .unwrap();
    settle(&h).await;
    let report = h
        .eng
        .refresh(&[h.d.id], std::time::Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(report.failed, 0, "{report:?}");
    settle(&h).await;
    nothing_needs_attention(&h, "after pinning the folder and Refresh");

    // The rest of the drive syncs, both ways.
    h.put("docs/new in the cloud.txt", b"from the cloud");
    h.write_local("docs/new here.txt", b"from this computer");
    h.eng
        .handle_event(ProviderEvent::LocalCreated {
            drive: h.d.id,
            path: rp("docs/new here.txt"),
        })
        .unwrap();
    settle(&h).await;
    assert!(h.item("docs/new in the cloud.txt").is_some());
    assert_eq!(h.remote("docs/new here.txt").unwrap(), b"from this computer");
    h.open("docs/new in the cloud.txt").await;
    assert_eq!(h.read_local("docs/new in the cloud.txt").unwrap(), b"from the cloud");
    nothing_needs_attention(&h, "at the end");

    // Nothing in the vault was touched, here or in the cloud.
    assert_eq!(h.remote(&format!("{VAULT}/secret.txt")).unwrap(), b"s");
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert_eq!(
        h.mock.count("operations/purge") + h.mock.count("operations/deletefile"),
        0
    );
}
