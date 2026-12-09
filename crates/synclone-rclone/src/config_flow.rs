//! Creating a remote through rclone's non-interactive config protocol,
//! including the browser sign-in (OAuth) hand-off.
//!
//! `config/create` with `nonInteractive` returns one question at a time.
//! Synclone answers the ones it knows, asks the caller about the rest, and
//! continues with `config/update` + `continue`. Answering `config_is_local`
//! with `true` makes rclone start its local OAuth server and block until the
//! browser flow ends, so that call runs as an async rc job while
//! `config/oauthstatus` is polled for the URL to open (verified against
//! rclone v1.76.0; see DECISIONS.md).

use std::time::Duration;

use serde_json::{Map, Value};

use crate::api::RcloneApi;
use crate::error::{ErrorKind, RcloneError, Result};
use crate::types::{ConfigOpts, ConfigQuestion, ConfigStep};

/// Options that could make deleting on a connected drive permanent, or
/// otherwise bypass Synclone's delete queue. Requests that set them are
/// rejected (PLAN.md §6.4).
pub fn unsafe_parameter(kind: &str, key: &str, value: &Value) -> bool {
    let truthy = match value {
        Value::Bool(b) => *b,
        Value::String(s) => matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
        _ => false,
    };
    let falsy = match value {
        Value::Bool(b) => !*b,
        Value::String(s) => matches!(s.to_ascii_lowercase().as_str(), "false" | "0" | "no"),
        _ => false,
    };
    match key {
        "hard_delete" | "permanent_delete" | "delete_permanently" => truthy,
        "use_trash" if kind == "drive" => falsy,
        _ => false,
    }
}

pub fn check_parameters(kind: &str, params: &Map<String, Value>) -> Result<()> {
    for (k, v) in params {
        if unsafe_parameter(kind, k, v) {
            return Err(RcloneError::new(
                ErrorKind::BadRequest,
                "config/create",
                format!("the option \"{k}\" would delete files permanently and is not allowed"),
            ));
        }
    }
    Ok(())
}

/// What to say to a question rclone asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Value(String),
    Cancel,
}

/// Progress reported while a remote is being set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowEvent {
    /// The user must open this URL to sign in.
    OpenBrowser(String),
    /// rclone answered a question for itself or we used its default.
    AutoAnswered { question: String, answer: String },
}

/// Answers Synclone gives without asking anyone.
pub fn auto_answer(q: &ConfigQuestion) -> Option<String> {
    match q.name.as_str() {
        // Browser sign-in on this machine.
        "config_is_local" => Some("true".into()),
        // Google's shared client ID still works during 2026; users can set
        // their own client_id in the wizard's advanced options (see DECISIONS.md).
        "config_shared_client_id" => Some("true".into()),
        // Don't wander into shared drives / advanced config by default.
        "config_change_team_drive" | "config_fs_advanced" | "config_advanced" => Some("false".into()),
        _ => {
            // Use rclone's default where it has a meaningful one.
            match &q.default {
                Value::Bool(b) => Some(b.to_string()),
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => q
                    .examples
                    .as_ref()
                    .filter(|e| q.exclusive && e.len() == 1)
                    .map(|e| e[0].value.clone()),
            }
        }
    }
}

/// rclone's question "Select drive you want to use" for OneDrive.
pub const ONEDRIVE_DRIVE_QUESTION: &str = "config_driveid";

/// Which of an account's drives to connect next.
///
/// rclone's own default is always the first of Microsoft's list, and it
/// checks the choice by reading the drive's root; when that fails it
/// reports the error and starts its questions again. Synclone took the
/// default and the sign-in failed (O1 of the 10 Dec round, D-052).
///
/// Seen on 10 Dec with a personal account made the day before: four
/// drives, three of them named by a GUID with an ID starting "b!" whose
/// root cannot be read ("ObjectHandle is Invalid"), and, third in the
/// list, "OneDrive" with a 16-character ID: the one that holds the files.
/// So: a drive whose ID does not start with "b!" comes first, then the
/// rest in Microsoft's order; each is tried once, and the first one rclone
/// can read is connected. On a work or school account every ID starts
/// with "b!", and the order is Microsoft's, as before.
pub fn next_onedrive_drive(q: &ConfigQuestion, tried: &[String]) -> Option<String> {
    let ids: Vec<&String> = q.examples.as_ref()?.iter().map(|e| &e.value).collect();
    let library = |id: &&&String| id.starts_with("b!");
    ids.iter()
        .filter(|id| !library(id))
        .chain(ids.iter().filter(library))
        .find(|id| !tried.contains(id))
        .map(|id| (*id).clone())
}

/// The page rclone's sign-in listener shows when the browser comes back
/// (a Go template; rclone fills `.OK`, `.Name` and `.Description`). Its own
/// says "Please go back to rclone" (finding 5 of the 4 Dec retest).
/// One line: rclone refuses parameter values with line breaks.
pub const SIGN_IN_PAGE: &str = concat!(
    r#"<!DOCTYPE html><html lang="en"><head><meta charset="utf-8">"#,
    r#"<title>{{ if .OK }}Signed in{{ else }}Sign-in did not finish{{ end }}</title>"#,
    r#"<style>body{font:16px/1.5 "Segoe UI",system-ui,sans-serif;margin:4em auto;max-width:34em;padding:0 1em;color:#222}</style>"#,
    r#"</head><body>{{ if .OK }}<h1>You are signed in</h1><p>You can close this tab and go back to Synclone.</p>"#,
    r#"{{ else }}<h1>Sign-in did not finish</h1><p>{{ .Name }}{{ if .Description }}: {{ .Description }}{{ end }}</p>"#,
    r#"<p>Close this tab, go back to Synclone and try again.</p>{{ end }}</body></html>"#,
);

/// Settings for rclone's browser sign-in, sent with every step of the
/// flow. They start with `config_`, so rclone never writes them to its
/// config file.
/// - `config_auth_no_browser`: rclone does not open the browser itself.
///   Synclone opens the page once ([`FlowEvent::OpenBrowser`]); both doing
///   it gave two tabs, and the second one failed once the first had
///   finished (finding 5 of the 4 Dec retest).
/// - `config_template`: [`SIGN_IN_PAGE`].
pub fn sign_in_parameters() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("config_auth_no_browser".into(), Value::String("true".into()));
    m.insert("config_template".into(), Value::String(SIGN_IN_PAGE.into()));
    m
}

pub struct FlowSettings {
    /// How long to wait for the user to finish signing in.
    pub oauth_timeout: Duration,
    pub poll_interval: Duration,
    /// Safety limit on the number of questions.
    pub max_steps: usize,
}

impl Default for FlowSettings {
    fn default() -> Self {
        Self {
            oauth_timeout: Duration::from_secs(600),
            poll_interval: Duration::from_millis(100),
            max_steps: 50,
        }
    }
}

/// Create remote `name` of type `kind`. `ask` is called for questions
/// Synclone cannot answer itself; `events` receives progress (the browser
/// URL above all). On failure or cancel the half-made remote is removed.
pub async fn create_remote(
    api: &dyn RcloneApi,
    name: &str,
    kind: &str,
    parameters: Map<String, Value>,
    ask: &mut (dyn FnMut(&ConfigQuestion) -> Answer + Send),
    events: &mut (dyn FnMut(FlowEvent) + Send),
    settings: &FlowSettings,
) -> Result<()> {
    check_parameters(kind, &parameters)?;
    if api.list_remotes().await?.iter().any(|r| r == name) {
        return Err(RcloneError::new(
            ErrorKind::BadRequest,
            "config/create",
            format!("\"{name}\" already exists"),
        ));
    }
    let opts = ConfigOpts {
        obscure: true,
        non_interactive: true,
        continue_with: None,
    };
    let mut parameters = parameters;
    for (k, v) in sign_in_parameters() {
        parameters.entry(k).or_insert(v);
    }
    let result = async {
        let mut step = api.config_create(name, kind, parameters, &opts).await?;
        // OneDrive: the drives already chosen, and what rclone said of the
        // last one. See `next_onedrive_drive`.
        let mut drives_tried: Vec<String> = Vec::new();
        let mut drive_error: Option<String> = None;
        let mut last_question = String::new();
        for _ in 0..settings.max_steps {
            if !step.error.is_empty() {
                if kind == "onedrive" && last_question == ONEDRIVE_DRIVE_QUESTION && !step.state.is_empty() {
                    // That drive cannot be used. rclone goes back to its
                    // first question; go along and choose another.
                    tracing::info!("sign-in for {name}: that drive cannot be read; trying another");
                    drive_error = Some(step.error.clone());
                    last_question.clear();
                    let again = ConfigOpts {
                        obscure: true,
                        non_interactive: true,
                        continue_with: Some((step.state.clone(), String::new())),
                    };
                    step = api.config_update(name, sign_in_parameters(), &again).await?;
                    continue;
                }
                return Err(RcloneError::new(
                    ErrorKind::BadRequest,
                    "config/create",
                    step.error.clone(),
                ));
            }
            let Some(q) = step.option.clone() else {
                if step.is_done() {
                    return Ok(());
                }
                return Err(RcloneError::new(
                    ErrorKind::Other,
                    "config/create",
                    "rclone stopped without a question",
                ));
            };
            last_question = q.name.clone();
            let chosen_drive = if kind == "onedrive" && q.name == ONEDRIVE_DRIVE_QUESTION {
                if drives_tried.is_empty() {
                    // Microsoft's list, in its order, for the log (D-052).
                    // An ID is shown by its start and length only.
                    for (i, e) in q.examples.iter().flatten().enumerate() {
                        tracing::info!(
                            "sign-in for {name}: drive {} of {}: {}, ID {}... ({} characters)",
                            i + 1,
                            q.examples.as_ref().map(Vec::len).unwrap_or(0),
                            e.help,
                            e.value.chars().take(6).collect::<String>(),
                            e.value.chars().count()
                        );
                    }
                }
                match next_onedrive_drive(&q, &drives_tried) {
                    Some(id) => {
                        drives_tried.push(id.clone());
                        let place = q
                            .examples
                            .iter()
                            .flatten()
                            .position(|e| e.value == id)
                            .map_or(0, |i| i + 1);
                        tracing::info!("sign-in for {name}: trying drive {place} of the list");
                        Some(id)
                    }
                    // Every drive of the account was tried.
                    None if drive_error.is_some() => {
                        return Err(RcloneError::new(
                            ErrorKind::BadRequest,
                            "config/create",
                            drive_error.clone().unwrap_or_default(),
                        ));
                    }
                    None => None,
                }
            } else {
                None
            };
            let answer = match chosen_drive.or_else(|| auto_answer(&q)) {
                Some(a) => {
                    events(FlowEvent::AutoAnswered {
                        question: q.name.clone(),
                        answer: a.clone(),
                    });
                    a
                }
                None => match ask(&q) {
                    Answer::Value(v) => v,
                    Answer::Cancel => {
                        return Err(RcloneError::new(ErrorKind::Other, "config/create", "cancelled"));
                    }
                },
            };
            step = continue_step(api, name, &step, &q, answer, events, settings).await?;
        }
        Err(RcloneError::new(
            ErrorKind::Other,
            "config/create",
            "too many questions",
        ))
    }
    .await;
    if result.is_err() {
        let _ = api.config_delete(name).await;
    }
    result
}

async fn continue_step(
    api: &dyn RcloneApi,
    name: &str,
    step: &ConfigStep,
    q: &ConfigQuestion,
    answer: String,
    events: &mut (dyn FnMut(FlowEvent) + Send),
    settings: &FlowSettings,
) -> Result<ConfigStep> {
    let opts = ConfigOpts {
        obscure: true,
        non_interactive: true,
        continue_with: Some((step.state.clone(), answer.clone())),
    };
    let starts_oauth = q.name == "config_is_local" && answer == "true";
    // rclone does not keep `config_` settings between steps: send them again.
    let update = api.config_update(name, sign_in_parameters(), &opts);
    if !starts_oauth {
        return update.await;
    }
    // Run the blocking update while watching for the sign-in URL.
    tokio::pin!(update);
    let deadline = tokio::time::Instant::now() + settings.oauth_timeout;
    let mut announced = false;
    loop {
        tokio::select! {
            r = &mut update => {
                match &r {
                    Ok(_) => tracing::info!("sign-in for {name}: the browser came back; signed in"),
                    // No message: it could quote what the browser sent back.
                    Err(e) => tracing::info!("sign-in for {name} did not finish ({:?})", e.kind),
                }
                return r;
            }
            _ = tokio::time::sleep(settings.poll_interval) => {
                if tokio::time::Instant::now() > deadline {
                    let _ = api.oauth_stop().await;
                    // Let the update finish with its cancellation error.
                    let _ = (&mut update).await;
                    return Err(RcloneError::new(ErrorKind::Other, "config/update", "sign-in timed out"));
                }
                if !announced {
                    if let Ok(st) = api.oauth_status().await {
                        if let (true, Some(url)) = (st.is_running(), st.auth_url) {
                            tracing::info!("sign-in for {name}: the sign-in page is ready; opening it once");
                            events(FlowEvent::OpenBrowser(url));
                            announced = true;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockRclone;
    use std::sync::{Arc, Mutex};

    #[test]
    fn rejects_hard_delete() {
        assert!(unsafe_parameter("drime", "hard_delete", &Value::String("true".into())));
        assert!(unsafe_parameter("drive", "use_trash", &Value::Bool(false)));
        assert!(!unsafe_parameter("drive", "use_trash", &Value::Bool(true)));
        assert!(!unsafe_parameter(
            "onedrive",
            "hard_delete",
            &Value::String("false".into())
        ));
    }

    #[tokio::test]
    async fn oauth_flow_reports_url_and_completes() {
        let mock = MockRclone::new();
        let m2 = mock.clone();
        let urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let u2 = urls.clone();
        let u3 = urls.clone();
        let approver = tokio::spawn(async move {
            loop {
                // Approve only once the user has been shown the URL.
                if m2.oauth_pending().is_some() && !u3.lock().unwrap().is_empty() {
                    m2.complete_oauth(true);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = move |e: FlowEvent| {
            if let FlowEvent::OpenBrowser(u) = e {
                u2.lock().unwrap().push(u);
            }
        };
        let settings = FlowSettings {
            poll_interval: Duration::from_millis(5),
            ..Default::default()
        };
        create_remote(&mock, "gd", "drive", Map::new(), &mut ask, &mut ev, &settings)
            .await
            .unwrap();
        approver.await.unwrap();
        assert!(urls.lock().unwrap()[0].contains("/auth?state="));
        assert!(mock.list_remotes().await.unwrap().contains(&"gd".to_string()));
        assert!(mock.config_get("gd").await.unwrap().contains_key("token"));
    }

    #[tokio::test]
    async fn denied_oauth_removes_half_made_remote() {
        let mock = MockRclone::new();
        let m2 = mock.clone();
        tokio::spawn(async move {
            loop {
                if m2.oauth_pending().is_some() {
                    m2.complete_oauth(false);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = |_e: FlowEvent| {};
        let settings = FlowSettings {
            poll_interval: Duration::from_millis(5),
            ..Default::default()
        };
        let err = create_remote(&mock, "od", "onedrive", Map::new(), &mut ask, &mut ev, &settings)
            .await
            .unwrap_err();
        assert!(err.message.contains("cancelled"), "{err}");
        assert!(!mock.list_remotes().await.unwrap().contains(&"od".to_string()));
    }

    fn approve_sign_in(mock: &MockRclone) {
        let m2 = mock.clone();
        tokio::spawn(async move {
            loop {
                if m2.oauth_pending().is_some() {
                    m2.complete_oauth(true);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
    }

    fn one_drive(id: &str, readable: bool) -> crate::mock::MockOneDrive {
        crate::mock::MockOneDrive {
            id: id.into(),
            name: "OneDrive".into(),
            drive_type: "personal".into(),
            root_readable: readable,
        }
    }

    const UNREADABLE: &str = "b!uPDBgBQwQUGvbM3OSFSodjlAgh4QM8pEIqfFYZvlz1Vke8cUGgWsT4eiZpxgQvHw";

    async fn sign_in_to_onedrive(mock: &MockRclone) -> Result<()> {
        approve_sign_in(mock);
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = |_e: FlowEvent| {};
        let settings = FlowSettings {
            poll_interval: Duration::from_millis(5),
            ..Default::default()
        };
        create_remote(mock, "od", "onedrive", Map::new(), &mut ask, &mut ev, &settings).await
    }

    /// O1 of the 10 Dec round: a new personal Microsoft account lists two
    /// drives, and the first one's root cannot be read. rclone's default
    /// is the first; Synclone took it and the sign-in failed. The drive
    /// that can be read is the one to connect.
    #[tokio::test]
    async fn onedrive_connects_to_the_drive_that_can_be_read() {
        let mock = MockRclone::new();
        mock.set_onedrive_drives(vec![one_drive(UNREADABLE, false), one_drive("9f2c41d07a3be865", true)]);
        sign_in_to_onedrive(&mock).await.unwrap();
        let cfg = mock.config_get("od").await.unwrap();
        assert_eq!(cfg.get("drive_id"), Some(&Value::String("9f2c41d07a3be865".into())));
        assert_eq!(cfg.get("drive_type"), Some(&Value::String("personal".into())));
    }

    /// An account with one drive, and one whose first drive works, connect
    /// to the first as before.
    #[tokio::test]
    async fn onedrive_keeps_the_first_drive_when_it_can_be_read() {
        let mock = MockRclone::new();
        mock.set_onedrive_drives(vec![one_drive("1111111111111111", true), one_drive(UNREADABLE, false)]);
        sign_in_to_onedrive(&mock).await.unwrap();
        let cfg = mock.config_get("od").await.unwrap();
        assert_eq!(cfg.get("drive_id"), Some(&Value::String("1111111111111111".into())));
    }

    /// The list as Microsoft gave it for the account in the test machine
    /// (10 Dec): the drive with the files is third, and it is tried first.
    /// Also when a "b!" drive before it could be read.
    #[tokio::test]
    async fn onedrive_takes_the_personal_drive_before_the_libraries() {
        for libraries_readable in [false, true] {
            let mock = MockRclone::new();
            mock.set_onedrive_drives(vec![
                one_drive(UNREADABLE, libraries_readable),
                one_drive("b!uPDBsecond", libraries_readable),
                one_drive("a5b84c0000000000", true),
                one_drive("b!uPDBfourth", libraries_readable),
            ]);
            sign_in_to_onedrive(&mock).await.unwrap();
            let cfg = mock.config_get("od").await.unwrap();
            assert_eq!(cfg.get("drive_id"), Some(&Value::String("a5b84c0000000000".into())));
            // One question about which drive, and no drive refused.
            assert_eq!(
                mock.count("config/update"),
                4,
                "libraries_readable={libraries_readable}"
            );
        }
    }

    /// When rclone refuses a drive and starts its questions again,
    /// Synclone goes along and takes the next (here both are libraries, as
    /// on a work account, so the order is Microsoft's).
    #[tokio::test]
    async fn onedrive_moves_on_from_a_drive_that_cannot_be_read() {
        let mock = MockRclone::new();
        mock.set_onedrive_drives(vec![one_drive(UNREADABLE, false), one_drive("b!readable", true)]);
        sign_in_to_onedrive(&mock).await.unwrap();
        let cfg = mock.config_get("od").await.unwrap();
        assert_eq!(cfg.get("drive_id"), Some(&Value::String("b!readable".into())));
    }

    /// No drive can be read: the failure is reported once every drive was
    /// tried, each once, and no half-made sign-in is left.
    #[tokio::test]
    async fn onedrive_with_no_readable_drive_fails_after_trying_each_once() {
        let mock = MockRclone::new();
        mock.set_onedrive_drives(vec![one_drive(UNREADABLE, false), one_drive("b!another", false)]);
        let err = sign_in_to_onedrive(&mock).await.unwrap_err();
        assert!(err.message.contains("Failed to query root"), "{err}");
        assert!(mock.list_remotes().await.unwrap().is_empty());
        assert!(mock.count("config/update") <= 8, "{}", mock.count("config/update"));
    }

    #[tokio::test]
    async fn oauth_timeout_stops_server_and_cleans_up() {
        let mock = MockRclone::new();
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = |_e: FlowEvent| {};
        let settings = FlowSettings {
            oauth_timeout: Duration::from_millis(50),
            poll_interval: Duration::from_millis(5),
            max_steps: 10,
        };
        let err = create_remote(&mock, "gd", "drive", Map::new(), &mut ask, &mut ev, &settings)
            .await
            .unwrap_err();
        assert!(err.message.contains("timed out"));
        assert_eq!(mock.count("config/oauthstop"), 1);
        assert!(mock.list_remotes().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn token_provider_needs_no_browser() {
        let mock = MockRclone::new();
        let mut p = Map::new();
        p.insert("access_token".into(), Value::String("secret".into()));
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = |_e: FlowEvent| {};
        create_remote(&mock, "drime", "drime", p, &mut ask, &mut ev, &FlowSettings::default())
            .await
            .unwrap();
        assert_eq!(mock.count("config/oauthstatus"), 0);
        let mut bad = Map::new();
        bad.insert("hard_delete".into(), Value::String("true".into()));
        assert!(
            create_remote(&mock, "d2", "drime", bad, &mut ask, &mut ev, &FlowSettings::default())
                .await
                .is_err()
        );
        assert_eq!(mock.count("config/create"), 1);
    }

    #[tokio::test]
    async fn duplicate_name_is_refused_without_touching_existing() {
        let mock = MockRclone::new();
        mock.add_remote("x");
        let mut ask = |_: &ConfigQuestion| Answer::Cancel;
        let mut ev = |_e: FlowEvent| {};
        assert!(create_remote(
            &mock,
            "x",
            "memory",
            Map::new(),
            &mut ask,
            &mut ev,
            &FlowSettings::default()
        )
        .await
        .is_err());
        assert!(mock.list_remotes().await.unwrap().contains(&"x".to_string()));
        assert_eq!(mock.count("config/delete"), 0);
    }
}
