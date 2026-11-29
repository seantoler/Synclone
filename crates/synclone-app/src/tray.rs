//! What the tray menu's drive entries do, apart from the menu itself, so
//! tests can run exactly the calls the menu makes.

use anyhow::Result;
use serde_json::{json, Value};

use crate::Client;

/// "Connect again" on a disconnected drive's entry: that drive, with its
/// own account and cloud folder (by ID, never by account name; bug 1 of
/// the alpha.1 trial).
pub async fn connect_again(client: &Client, drive_id: i64) -> Result<Value> {
    client.call("drive.connect", json!({ "drive_id": drive_id })).await
}
