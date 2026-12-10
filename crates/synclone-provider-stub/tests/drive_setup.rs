//! Setting up drives (D-030): Synclone's own Google client goes into new
//! Drive remotes, the user's own client wins, nothing leaks the secret;
//! and `only_remotes` limits which existing remotes become drives.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use synclone_core::db::Db;
use synclone_core::oauth::OAuthClient;
use synclone_core::*;
use synclone_provider_stub::StubProvider;
use synclone_rclone::config_flow::Answer;
use synclone_rclone::{MockRclone, RcloneApi};

fn engine(mock: &MockRclone, tmp: &tempfile::TempDir, settings: EngineSettings) -> Arc<Engine> {
    let stub = Arc::new(StubProvider::new(
        tmp.path().join("Synclone"),
        tmp.path().join("recycle"),
    ));
    Engine::new(
        Arc::new(Db::open(&tmp.path().join("state.db")).unwrap()),
        Arc::new(mock.clone()) as Arc<dyn RcloneApi>,
        stub,
        Arc::new(TestClock::new(1_000_000)),
        settings,
        tmp.path().join("state"),
    )
}

fn fake_client() -> OAuthClient {
    OAuthClient {
        client_id: "111-fake.apps.googleusercontent.com".into(),
        client_secret: "GOCSPX-fake-secret".into(),
    }
}

/// Add a Drive drive, approving the mock's browser sign-in; returns the
/// stored config of the new remote.
async fn add_drive(mock: &MockRclone, eng: &Engine, params: Map<String, Value>) -> Map<String, Value> {
    let approver = {
        let mock = mock.clone();
        tokio::spawn(async move {
            for _ in 0..200 {
                if mock.oauth_pending().is_some() {
                    mock.complete_oauth(true);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("no sign-in was started");
        })
    };
    let d = eng
        .add_drive(
            "drive",
            Some("Google Drive"),
            params,
            "",
            &mut |_| Answer::Cancel,
            &mut |_| {},
        )
        .await
        .unwrap();
    approver.await.unwrap();
    mock.config_get(&d.remote_name).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_google_drive_remotes_use_synclones_client() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    let eng = engine(
        &mock,
        &tmp,
        EngineSettings {
            google_client: Some(fake_client()),
            ..Default::default()
        },
    );
    let cfg = add_drive(&mock, &eng, Map::new()).await;
    assert_eq!(cfg["client_id"], "111-fake.apps.googleusercontent.com");
    assert_eq!(cfg["client_secret"], "GOCSPX-fake-secret");
    // The user's own client (wizard, advanced options) wins.
    let own = json!({"client_id": "my-own-id", "client_secret": "my-own-secret"});
    let cfg = add_drive(&mock, &eng, own.as_object().unwrap().clone()).await;
    assert_eq!(cfg["client_id"], "my-own-id");
    assert_eq!(cfg["client_secret"], "my-own-secret");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_built_in_client_nothing_is_added() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    let eng = engine(
        &mock,
        &tmp,
        EngineSettings {
            google_client: None,
            ..Default::default()
        },
    );
    let cfg = add_drive(&mock, &eng, Map::new()).await;
    assert!(
        cfg.get("client_id").is_none() && cfg.get("client_secret").is_none(),
        "{cfg:?}"
    );
}

#[tokio::test]
async fn a_failed_setup_does_not_show_the_secret() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    let eng = engine(
        &mock,
        &tmp,
        EngineSettings {
            google_client: Some(fake_client()),
            ..Default::default()
        },
    );
    // rclone echoing the parameters back in an error.
    mock.fail_next_with(
        "config/create",
        synclone_rclone::ErrorKind::BadRequest,
        "invalid client: client_secret GOCSPX-fake-secret rejected",
    );
    let e = eng
        .add_drive("drive", None, Map::new(), "", &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap_err();
    let text = format!("{e:#} {e:?}");
    assert!(!text.contains("GOCSPX-fake-secret"), "{text}");
    assert!(text.contains("<redacted>"), "{text}");
    assert!(!format!("{:?}", eng.settings).contains("GOCSPX-fake-secret"));
}

#[tokio::test]
async fn only_listed_remotes_are_imported() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    for r in ["gdrive-personal", "gdrive-test1", "onedrive", "onedrive-test"] {
        mock.add_remote(r);
    }
    let eng = engine(
        &mock,
        &tmp,
        EngineSettings {
            only_remotes: Some(vec!["gdrive-test1".into(), "onedrive-test".into()]),
            ..Default::default()
        },
    );
    let added = eng.import_remotes().await.unwrap();
    let mut names: Vec<_> = added.iter().map(|d| d.remote_name.clone()).collect();
    names.sort();
    assert_eq!(names, vec!["gdrive-test1", "onedrive-test"]);
    assert!(eng.import_remotes().await.unwrap().is_empty(), "idempotent");
    assert_eq!(mock.remote_write_calls(), 0);
    // The others stay untouched in the rclone config, and are not hidden:
    // without the filter they would be imported as usual.
    assert_eq!(mock.list_remotes_sync().len(), 4);
    let tmp2 = tempfile::tempdir().unwrap();
    let all = engine(&mock, &tmp2, EngineSettings::default());
    assert_eq!(all.import_remotes().await.unwrap().len(), 4);
}

/// A distribution build made without Synclone's Google client (D-036):
/// Google Drive is clearly unavailable, never a broken half sign-in with
/// rclone's retiring shared client. The user's own client still works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_google_client_a_distribution_build_refuses_google_drive_plainly() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = MockRclone::new();
    let eng = engine(
        &mock,
        &tmp,
        EngineSettings {
            google_client: None,
            google_needs_own_client: true,
            ..Default::default()
        },
    );
    assert!(!eng.google_available());
    let err = eng
        .add_drive("drive", None, Map::new(), "", &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("Google Drive is not available in this copy"),
        "{err:#}"
    );
    assert_eq!(mock.count("config/create"), 0, "nothing half made");
    // Other services are unaffected.
    let mut t = Map::new();
    t.insert("access_token".into(), json!("x"));
    eng.add_drive("drime", None, t, "", &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap();
    // With the user's own client, Google Drive works.
    let own = json!({"client_id": "own.apps.googleusercontent.com", "client_secret": "own"});
    let cfg = add_drive(&mock, &eng, own.as_object().unwrap().clone()).await;
    assert_eq!(cfg["client_id"], "own.apps.googleusercontent.com");
    // A developer build without a client keeps rclone's shared one (D-030).
    let tmp2 = tempfile::tempdir().unwrap();
    let dev = engine(
        &mock,
        &tmp2,
        EngineSettings {
            google_client: None,
            google_needs_own_client: false,
            ..Default::default()
        },
    );
    assert!(dev.google_available());
}

/// What the wizard's sign-in step is given when a sign-in fails (O2 of the
/// 10 Dec round): a plain sentence first, the technical text after
/// "Details:".
async fn failed_sign_in(mock: &MockRclone, kind: &str) -> (String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let eng = engine(mock, &tmp, EngineSettings::default());
    let approver = {
        let mock = mock.clone();
        tokio::spawn(async move {
            for _ in 0..100 {
                if mock.oauth_pending().is_some() {
                    mock.complete_oauth(true);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    let e = eng
        .sign_in(kind, "Cloud", Map::new(), &mut |_| Answer::Cancel, &mut |_| {})
        .await
        .unwrap_err();
    approver.abort();
    let text = format!("{e:#}");
    let (plain, details) = text
        .split_once(synclone_core::engine::drives::DETAILS_MARK)
        .unwrap_or_else(|| panic!("no Details part in: {text}"));
    (plain.to_string(), details.to_string())
}

fn assert_plain(plain: &str) {
    for word in [
        "config/",
        "rclone",
        "HTTP",
        "remote",
        "backend",
        "400",
        "b!",
        "{",
        "ObjectHandle",
        "failed:",
    ] {
        assert!(!plain.contains(word), "{word:?} in the plain sentence: {plain}");
    }
    assert!(
        plain.len() < 260 && !plain.contains('\n'),
        "short, one paragraph: {plain}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_onedrive_that_cannot_be_opened_is_said_plainly_with_the_details_kept() {
    let mock = MockRclone::new();
    mock.set_onedrive_drives(vec![synclone_rclone::MockOneDrive {
        id: "b!uPDBgBQwQUGvbM3OSFSodj".into(),
        name: "OneDrive".into(),
        drive_type: "personal".into(),
        root_readable: false,
    }]);
    let (plain, details) = failed_sign_in(&mock, "onedrive").await;
    assert_plain(&plain);
    assert!(
        plain.contains("OneDrive") && plain.contains("Nothing was connected"),
        "{plain}"
    );
    assert!(plain.contains("try again"), "says what to try: {plain}");
    assert!(
        details.contains("ObjectHandle is Invalid") && details.contains("400"),
        "{details}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn any_other_failed_sign_in_is_said_plainly_too() {
    for (message, expect) in [
        ("dial tcp: lookup api.drime.cloud: no such host", "internet"),
        ("couldn't list files: 401 Unauthorized: bad token", "not accepted"),
        ("something nobody has seen before (code 0x1234)", "could not connect"),
    ] {
        let mock = MockRclone::new();
        mock.fail_next_with("config/create", synclone_rclone::ErrorKind::Other, message);
        let (plain, details) = failed_sign_in(&mock, "drime").await;
        assert_plain(&plain);
        assert!(plain.contains(expect), "{expect:?} expected in: {plain}");
        assert!(plain.contains("Drime"), "{plain}");
        assert!(details.contains(message), "{details}");
    }
}
