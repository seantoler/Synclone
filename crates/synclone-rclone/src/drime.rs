//! The one question Synclone asks Drime directly instead of through
//! rclone: which stored content a file entry points at (D-048).
//!
//! rclone's Drime backend reports no hash, and the time it reports moves
//! at a rename, a move, a trip through Drime's trash and whenever Drime
//! touches the entry. Drime's own API reports, for each entry, the name of
//! the stored object holding its content (`file_name`). Measured on
//! 2026-12-08: that name is new after every content change, including a
//! save in the website's editor that keeps the entry's ID and size, and
//! stays the same through a rename, a move, a metadata write, the trash
//! and back, and eight minutes of waiting after an upload.
//!
//! The request is read-only, and the token is the one the user's rclone
//! entry for the drive already holds. It is sent to Drime's own host only,
//! and never logged: errors carry the path and the status, nothing else.

use std::time::Duration;

use serde_json::Value;

use crate::error::{ErrorKind, RcloneError, Result};
use crate::types::ContentTag;

/// Where rclone's Drime backend talks to as well (it has no option for
/// another host).
pub const API: &str = "https://app.drime.cloud/api/v1";

const CALL: &str = "drime/file-entry";

fn err(kind: ErrorKind, message: impl Into<String>) -> RcloneError {
    RcloneError::new(kind, CALL, message)
}

/// What Drime's API reports about the content of the entry `id`. `None`
/// when the answer does not name a stored object (a folder, an answer in
/// another shape): the caller then has no signal and compares content.
pub async fn content_tag(http: &reqwest::Client, base: &str, token: &str, id: &str) -> Result<Option<ContentTag>> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    let url = format!("{}/file-entries/{id}/model", base.trim_end_matches('/'));
    let resp = http
        .get(&url)
        .bearer_auth(token)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        // Without the URL: nothing of the request is repeated in a log.
        .map_err(|e| err(ErrorKind::Network, e.without_url().to_string()))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let kind = match status {
            404 => ErrorKind::NotFound,
            _ => ErrorKind::Other,
        };
        let mut e = err(kind, format!("Drime answered {status}"));
        e.status = Some(status);
        return Err(e);
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|e| err(ErrorKind::Other, e.without_url().to_string()))?;
    Ok(parse(&v, id))
}

/// Read the answer of `GET file-entries/{id}/model`.
pub fn parse(v: &Value, id: &str) -> Option<ContentTag> {
    let e = v.get("fileEntry")?;
    // Only an answer about the entry that was asked for.
    if e.get("id")?.as_i64()?.to_string() != id || e.get("type")?.as_str()? == "folder" {
        return None;
    }
    let tag = e.get("file_name")?.as_str()?.trim();
    if tag.is_empty() {
        return None;
    }
    let mtime_s = e
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp());
    Some(ContentTag {
        tag: tag.to_string(),
        mtime_s,
        // Drime fills `file_hash` in only when content is saved in place.
        edited_in_place: e
            .get("file_hash")
            .and_then(Value::as_str)
            .is_some_and(|h| !h.is_empty()),
        deleted: e.get("deleted_at").is_some_and(|d| !d.is_null()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry() -> Value {
        // The shape measured on 2026-12-08, with made-up values.
        json!({"status": "success", "fileEntry": {
            "id": 1300000001i64, "name": "a.txt", "type": "text", "file_size": 15,
            "file_name": "oGKySeHBnUIHTdB7CN7it6CK", "file_hash": null,
            "updated_at": "2026-12-08T04:15:28.000000Z", "deleted_at": null
        }})
    }

    #[test]
    fn reads_the_stored_object_name_and_the_time() {
        let t = parse(&entry(), "1300000001").unwrap();
        assert_eq!(t.tag, "oGKySeHBnUIHTdB7CN7it6CK");
        assert_eq!(t.mtime_s, Some(1_796_703_328));
        assert!(!t.edited_in_place && !t.deleted);
    }

    #[test]
    fn a_file_hash_marks_a_save_in_place_and_deleted_at_the_trash() {
        let mut v = entry();
        v["fileEntry"]["file_hash"] = json!("93368a795d1ab408f0e857c3c8c72c07");
        v["fileEntry"]["deleted_at"] = json!("2026-12-08T07:14:00.000000Z");
        let t = parse(&v, "1300000001").unwrap();
        assert!(t.edited_in_place && t.deleted);
    }

    #[test]
    fn no_signal_from_any_other_answer() {
        assert_eq!(parse(&entry(), "7"), None, "another entry's answer");
        let mut folder = entry();
        folder["fileEntry"]["type"] = json!("folder");
        assert_eq!(parse(&folder, "1300000001"), None);
        let mut blank = entry();
        blank["fileEntry"]["file_name"] = json!("");
        assert_eq!(parse(&blank, "1300000001"), None);
        assert_eq!(parse(&json!({"message": "x"}), "1300000001"), None);
    }

    #[tokio::test]
    async fn an_id_that_is_not_a_number_is_never_sent() {
        let http = reqwest::Client::new();
        // An unroutable base: a request would fail, not return `None`.
        let r = content_tag(&http, "http://127.0.0.1:1", "t", "../x").await;
        assert_eq!(r.unwrap(), None);
    }

    /// Against the real Drime, by hand only: `SYNCLONE_DRIME_TOKEN_FILE`
    /// names a file holding a token, `SYNCLONE_DRIME_ENTRY` an entry ID.
    #[tokio::test]
    #[ignore = "live: needs a Drime token; never run in CI"]
    async fn live_content_tag() {
        let file = std::env::var("SYNCLONE_DRIME_TOKEN_FILE").expect("SYNCLONE_DRIME_TOKEN_FILE");
        let id = std::env::var("SYNCLONE_DRIME_ENTRY").expect("SYNCLONE_DRIME_ENTRY");
        let token = std::fs::read_to_string(file).unwrap();
        let token = token.trim().trim_start_matches('\u{feff}');
        let http = reqwest::Client::new();
        let t = content_tag(&http, API, token, &id).await.unwrap().expect("a tag");
        println!(
            "tag {} time {:?} in place {} deleted {}",
            t.tag, t.mtime_s, t.edited_in_place, t.deleted
        );
        let gone = content_tag(&http, API, token, "1").await;
        println!("an entry that is not mine: {gone:?}");
        let bad = content_tag(&http, API, "not-a-token", &id).await.unwrap_err();
        println!("a wrong token: {bad}");
        assert!(!format!("{bad:?}").contains("not-a-token"));
    }
}
