//! Tray menu, windows and the commands they call. Everything that talks to
//! the daemon goes through `synclone_app::Client`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use synclone_app::{daemon, Client};
use synclone_core::APP_NAME;
use tauri::image::Image;
use tauri::menu::{Menu, MenuBuilder, MenuItem, SubmenuBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_opener::OpenerExt;

struct AppState {
    client: Client,
    quitting: AtomicBool,
    /// The last menu shown, to rebuild it only when something changed.
    menu_key: std::sync::Mutex<String>,
    /// The newest trash entry already told about (None: not read yet).
    trash_seen: std::sync::Mutex<Option<i64>>,
}

const TRAY: &str = "main";

pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .try_init();
    let open_at_start = page_arg(std::env::args());
    let state = Arc::new(AppState {
        client: Client::from_env(),
        quitting: AtomicBool::new(false),
        menu_key: Default::default(),
        trash_seen: Default::default(),
    });
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second start (e.g. from the Start menu) shows a window instead.
            let page = page_arg(args.into_iter()).unwrap_or_else(|| "settings".into());
            open_page(app, &page, None);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(state.clone())
        .invoke_handler(tauri::generate_handler![
            rpc,
            sign_in,
            sign_in_again,
            open_path,
            reveal_path,
            open_url,
            autostart_get,
            autostart_set,
            open_window,
            close_self,
            quit_app,
            pick_folder,
            wait_service,
            advanced_mode
        ])
        .setup(move |app| {
            let menu = MenuBuilder::new(app)
                .item(&MenuItem::with_id(
                    app,
                    "status",
                    format!("{APP_NAME} — starting…"),
                    false,
                    None::<&str>,
                )?)
                .separator()
                .text("quit", "Quit")
                .build()?;
            TrayIconBuilder::with_id(TRAY)
                .icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?)
                .tooltip(APP_NAME)
                .menu(&menu)
                .show_menu_on_left_click(true)
                .on_menu_event(|app, ev| on_menu(app, ev.id().as_ref()))
                .build(app)?;
            let handle = app.handle().clone();
            let st = state.clone();
            tauri::async_runtime::spawn(async move {
                let started = daemon::ensure_running(&st.client).await;
                if let Err(e) = &started {
                    tracing::error!("{e:#}");
                }
                let first_run = st
                    .client
                    .call("drive.list", json!({}))
                    .await
                    .map(|v| v.as_array().map(|a| a.is_empty()).unwrap_or(false))
                    .unwrap_or(false);
                // A new install (no Synclone folder chosen yet): start at
                // sign-in by default (finding 10 of the 4 Dec retest); the
                // Settings window turns it off. An existing choice is kept,
                // with the entry pointing at this copy of the program (an
                // update can move it, D-044).
                let new_install = st
                    .client
                    .call("settings.get", json!({}))
                    .await
                    .map(|s| s["first_run"] == true)
                    .unwrap_or(false);
                let al = handle.autolaunch();
                if autostart_entry_wanted(new_install, al.is_enabled().unwrap_or(false)) {
                    if let Err(e) = al.enable() {
                        tracing::warn!("starting Synclone at sign-in: {e}");
                    } else if new_install {
                        tracing::info!("new install: Synclone starts when you sign in to this computer");
                    }
                }
                match open_at_start {
                    // `--open=disconnect?id=3` takes a query too.
                    Some(p) => match p.split_once('?') {
                        Some((page, q)) => open_page(&handle, page, Some(q)),
                        None => open_page(&handle, &p, None),
                    },
                    None if first_run => open_page(&handle, "wizard", None),
                    None => {}
                }
                loop {
                    refresh_menu(&handle, &st).await;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("building the app");
    app.run(move |app, ev| {
        if let RunEvent::ExitRequested { api, code, .. } = ev {
            // Closing the last window keeps the tray; only Quit exits.
            let st = app.state::<Arc<AppState>>();
            if code.is_none() && !st.quitting.load(Ordering::SeqCst) {
                api.prevent_exit();
            }
        }
    });
}

/// `--open=<page>` or `--open <page>` (tests, a second start). WebDriver
/// passes arguments as switches, so `--open --wizard` works too.
fn page_arg(args: impl Iterator<Item = String>) -> Option<String> {
    let args: Vec<String> = args.collect();
    for (i, a) in args.iter().enumerate() {
        if let Some(p) = a.strip_prefix("--open=") {
            return Some(p.to_string());
        }
        if a == "--open" {
            return args.get(i + 1).map(|p| p.trim_start_matches('-').to_string());
        }
    }
    None
}

/// Show one window per page, reusing it if it is open.
///
/// Never built on the calling thread: callers are the tray's menu handler
/// and window commands, and building a WebView2 window inside an event
/// handler or a synchronous command deadlocks on Windows (Tauri's own
/// warning on `WebviewWindowBuilder::build`). That was retest bug 1: a
/// blank Conflicts window, and the whole app frozen once it was closed.
fn open_page(app: &AppHandle, page: &str, query: Option<&str>) {
    let (app, page, query) = (app.clone(), page.to_string(), query.map(str::to_string));
    tauri::async_runtime::spawn_blocking(move || open_page_now(&app, &page, query.as_deref()));
}

/// [`open_page`] on the current thread; only ever off the main thread.
fn open_page_now(app: &AppHandle, page: &str, query: Option<&str>) {
    let (title, w, h) = match page {
        "wizard" => ("Add cloud storage", 640.0, 600.0),
        "trash" => ("Trash", 760.0, 520.0),
        "conflicts" => ("Conflicts", 760.0, 480.0),
        "activity" => ("Recent activity", 760.0, 560.0),
        "settings" => ("Settings", 620.0, 600.0),
        "attention" => ("What needs attention", 640.0, 520.0),
        "disconnect" => ("Disconnect", 520.0, 360.0),
        "remove" => ("Remove", 560.0, 440.0),
        "drive" => ("Cloud drive", 560.0, 470.0),
        "quit" => ("Quit", 460.0, 220.0),
        _ => return,
    };
    let label = match query {
        Some(q) => format!("{page}-{}", q.replace(|c: char| !c.is_ascii_alphanumeric(), "")),
        None => page.to_string(),
    };
    if let Some(w) = app.get_webview_window(&label) {
        // Asked for again while open: a page that keeps a question or a
        // note on screen starts over (T3 of the 7 Dec retest).
        let _ = w.eval("window.onReopen && window.onReopen()");
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        return;
    }
    let url = match query {
        Some(q) => format!("{page}.html?{q}"),
        None => format!("{page}.html"),
    };
    if let Err(e) = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title(format!("{title} — {APP_NAME}"))
        .inner_size(w, h)
        .min_inner_size(420.0, 300.0)
        .center()
        .build()
    {
        tracing::warn!("opening {page}: {e}");
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let st = app.state::<Arc<AppState>>().inner().clone();
    let app2 = app.clone();
    let id = id.to_string();
    match id.as_str() {
        "add" => open_page(app, "wizard", None),
        "trash" => open_page(app, "trash", None),
        "conflicts" => open_page(app, "conflicts", None),
        "activity" => open_page(app, "activity", None),
        "settings" => open_page(app, "settings", None),
        // The top line, when something needs attention (bug 9).
        "status" => open_page(app, "attention", None),
        // Asks first (retest item 6). Signing out of Windows or shutting
        // down never comes through here, so it does not ask.
        "quit" => open_page(app, "quit", None),
        _ => {
            tauri::async_runtime::spawn(async move {
                let r = match id.as_str() {
                    "pause_all" | "resume_all" => st.client.call(&id, json!({})).await,
                    other => drive_action(&app2, &st, other).await,
                };
                if let Err(e) = r {
                    tracing::warn!("{id}: {e:#}");
                }
                refresh_menu(&app2, &st).await;
            });
        }
    }
}

/// `drive:<id>:<action>` from a drive's submenu.
async fn drive_action(app: &AppHandle, st: &AppState, id: &str) -> anyhow::Result<Value> {
    let mut parts = id.splitn(3, ':');
    let (Some("drive"), Some(n), Some(action)) = (parts.next(), parts.next(), parts.next()) else {
        return Ok(Value::Null);
    };
    let drive_id: i64 = n.parse()?;
    let p = json!({ "drive_id": drive_id });
    match action {
        "open" => {
            let drives = st.client.call("drive.list", json!({})).await?;
            if let Some(f) = drives
                .as_array()
                .and_then(|a| a.iter().find(|d| d["id"] == drive_id))
                .and_then(|d| d["folder"].as_str())
            {
                app.opener().open_path(f, None::<&str>)?;
            }
            Ok(Value::Null)
        }
        "refresh" => st.client.call("sync", p).await,
        "pause" => st.client.call("drive.pause", p).await,
        "resume" => st.client.call("drive.resume", p).await,
        "connect" => synclone_app::tray::connect_again(&st.client, drive_id).await,
        "disconnect" => {
            open_page(app, "disconnect", Some(&format!("id={drive_id}")));
            Ok(Value::Null)
        }
        "remove" => {
            open_page(app, "remove", Some(&format!("id={drive_id}")));
            Ok(Value::Null)
        }
        "details" => {
            open_page(app, "drive", Some(&format!("id={drive_id}")));
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

/// Rebuild the tray menu from the daemon's status (PLAN.md §6.1).
async fn refresh_menu(app: &AppHandle, st: &AppState) {
    let status = st.client.call("status", json!({})).await;
    let drives = st.client.call("drive.list", json!({})).await.unwrap_or(json!([]));
    let (headline, trash, conflicts, all_paused) = match &status {
        Ok(s) => {
            let state = s["state"].as_str().unwrap_or("");
            let pending = s["pending"].as_i64().unwrap_or(0);
            let head = match state {
                // Bytes moving: what and how far (D-062).
                "Syncing" if s["transfer_line"].is_string() => {
                    format!("{APP_NAME} — {}", s["transfer_line"].as_str().unwrap_or(""))
                }
                "Syncing" => format!(
                    "{APP_NAME} — Syncing {pending} item{}…",
                    if pending == 1 { "" } else { "s" }
                ),
                other => format!("{APP_NAME} — {other}"),
            };
            (
                head,
                s["trash"]["count"].as_i64().unwrap_or(0),
                s["conflicts"].as_i64().unwrap_or(0),
                state == "Paused",
            )
        }
        Err(_) => (format!("{APP_NAME} — not running"), 0, 0, false),
    };
    if let Ok(s) = &status {
        notify_new_trash(app, st, s["trash_latest"].as_i64().unwrap_or(0));
    }
    let key = format!("{headline}|{trash}|{conflicts}|{all_paused}|{drives}");
    {
        let mut last = st.menu_key.lock().unwrap();
        if *last == key {
            return;
        }
        *last = key;
    }
    match build_menu(app, &headline, &drives, trash, conflicts, all_paused) {
        Ok(menu) => {
            if let Some(t) = app.tray_by_id(TRAY) {
                let _ = t.set_menu(Some(menu));
                let _ = t.set_tooltip(Some(&headline));
            }
        }
        Err(e) => tracing::warn!("tray menu: {e}"),
    }
}

/// After a file is deleted here (item 16): say where it went. Once per
/// new trash entry; nothing for those that were there when the app started.
fn notify_new_trash(app: &AppHandle, st: &AppState, latest: i64) {
    use tauri_plugin_notification::NotificationExt;
    let mut seen = st.trash_seen.lock().unwrap();
    let next = latest.max(seen.unwrap_or(0));
    let before = seen.replace(next);
    if let Some(b) = before {
        if latest > b {
            let _ = app
                .notification()
                .builder()
                .title(APP_NAME)
                .body("Moved to Synclone Trash. Nothing has been deleted from the cloud.")
                .show();
        }
    }
}

fn build_menu(
    app: &AppHandle,
    headline: &str,
    drives: &Value,
    trash: i64,
    conflicts: i64,
    all_paused: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    // The top line opens an explanation when something needs attention
    // (bug 9 of the alpha.1 trial); otherwise it is just a status line.
    let attention = headline.ends_with("Attention needed");
    let mut m = MenuBuilder::new(app)
        .item(&MenuItem::with_id(app, "status", headline, attention, None::<&str>)?)
        .separator();
    for d in drives.as_array().into_iter().flatten() {
        let id = d["id"].as_i64().unwrap_or(0);
        let name = d["name"].as_str().unwrap_or("?");
        let connected = d["state"] == "connected";
        let paused = d["paused"].as_bool().unwrap_or(false);
        let attention = d["attention"].is_string();
        // The service refuses the account for now (D-055).
        let waiting = d["waiting"].is_string();
        let label = match (connected, paused) {
            (false, _) => format!("{name} (disconnected)"),
            (true, _) if attention => format!("{name} (attention needed)"),
            (true, true) => format!("{name} (paused)"),
            (true, false) if waiting => {
                format!("{name} (waiting for {})", d["service"].as_str().unwrap_or("the cloud"))
            }
            _ => name.to_string(),
        };
        let mut sub = SubmenuBuilder::new(app, label);
        // The account the drive is signed in to, as plain text (D-061).
        if let Some(account) = d["account"].as_str() {
            sub = sub.item(&MenuItem::with_id(
                app,
                format!("drive:{id}:account"),
                format!("Signed in as {account}"),
                false,
                None::<&str>,
            )?);
            sub = sub.separator();
        }
        if connected {
            sub = sub
                .text(format!("drive:{id}:open"), "Open folder")
                .text(format!("drive:{id}:refresh"), "Refresh");
            sub = if paused {
                sub.text(format!("drive:{id}:resume"), "Resume")
            } else {
                sub.text(format!("drive:{id}:pause"), "Pause")
            };
            sub = sub
                .separator()
                .text(format!("drive:{id}:details"), "Details…")
                .text(format!("drive:{id}:disconnect"), "Disconnect…")
                .text(format!("drive:{id}:remove"), "Remove…");
        } else {
            sub = sub
                .text(format!("drive:{id}:connect"), "Connect again")
                .text(format!("drive:{id}:remove"), "Remove…");
        }
        m = m.item(&sub.build()?);
    }
    if drives.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
        m = m.separator();
    }
    m = m
        .text("add", "Add cloud storage…")
        .separator()
        .text("trash", format!("Trash ({trash})…"))
        .text("conflicts", format!("Conflicts ({conflicts})…"))
        .text("activity", "Recent activity…")
        .separator();
    m = if all_paused {
        m.text("resume_all", "Resume all syncing")
    } else {
        m.text("pause_all", "Pause all syncing")
    };
    m.text("settings", "Settings…").text("quit", "Quit").build()
}

// ---------------------------------------------------------------- commands

#[tauri::command]
async fn rpc(state: State<'_, Arc<AppState>>, method: String, params: Option<Value>) -> Result<Value, String> {
    state
        .client
        .ui_call(&method, params.unwrap_or(json!({})))
        .await
        .map_err(|e| synclone_app::window_error(&e))
}

/// Sign in to a service; the sign-in page, if any, opens in the browser and
/// is also sent to the window ("signin-url") so it can offer a link. The
/// window connects the drive afterwards (whole cloud or one folder).
#[tauri::command]
async fn sign_in(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    params: Value,
) -> Result<Value, String> {
    browser_sign_in(app, window, state, params, false).await
}

/// Sign in again for a connected cloud (What needs attention, D-056):
/// the same browser sign-in; the cloud's folder carries on afterwards.
#[tauri::command]
async fn sign_in_again(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    params: Value,
) -> Result<Value, String> {
    browser_sign_in(app, window, state, params, true).await
}

async fn browser_sign_in(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Arc<AppState>>,
    params: Value,
    again: bool,
) -> Result<Value, String> {
    let no_browser = synclone_core::dev_env_os("SYNCLONE_NO_BROWSER").is_some();
    let (app2, window2) = (app.clone(), window.clone());
    let mut on_browser = move |url: String| {
        let _ = window.emit("signin-url", url.clone());
        if !no_browser {
            let _ = app.opener().open_url(url, None::<&str>);
        }
    };
    let r = if again {
        state.client.sign_in_again(params, &mut on_browser).await
    } else {
        state.client.sign_in(params, &mut on_browser).await
    }
    .map_err(|e| format!("{e:#}"));
    // Back from the browser: bring the wizard to the front (the owner's
    // decision, 29 Nov). Windows lets a background app only flash its
    // taskbar button, so it goes on top for a moment as well.
    if let Some(w) = app2.get_webview_window(window2.label()) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let _ = w.set_always_on_top(false);
        // Windows refuses to bring a background program's window forward
        // (finding 6 of the 4 Dec retest: the wizard stayed behind the
        // browser); joining the input of the window in front lets it.
        #[cfg(windows)]
        {
            let w2 = w.clone();
            let _ = app2.run_on_main_thread(move || force_foreground(&w2));
        }
        tracing::info!(
            "sign-in finished ({}); the window is brought to the front",
            if r.is_ok() { "signed in" } else { "not signed in" }
        );
    }
    r
}

/// Whether to write the start-at-sign-in entry at start: on by default for
/// a new install (finding 10), and rewritten when it is on so it points at
/// this copy of the program. Off stays off.
fn autostart_entry_wanted(new_install: bool, enabled: bool) -> bool {
    new_install || enabled
}

/// Bring `w` in front of the window that has the keyboard (the browser,
/// after a sign-in): Windows allows `SetForegroundWindow` to a thread that
/// shares the foreground thread's input for the moment.
#[cfg(windows)]
fn force_foreground(w: &WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    let Ok(h) = w.hwnd() else { return };
    let hwnd = HWND(h.0 as _);
    unsafe {
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return;
        }
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != me
            && windows::Win32::System::Threading::AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd).as_bool();
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = windows::Win32::System::Threading::AttachThreadInput(me, fg_thread, false);
        }
        tracing::info!(
            "bringing the window to the front: {}",
            if ok { "done" } else { "Windows refused" }
        );
    }
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> Result<(), String> {
    // Tests drive the windows without Explorer popping up.
    if synclone_core::dev_env_os("SYNCLONE_NO_OPEN").is_some() {
        return Ok(());
    }
    app.opener().open_path(path, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal_path(app: AppHandle, path: String) -> Result<(), String> {
    app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_url(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("only https links open from here".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn autostart_get(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
fn autostart_set(app: AppHandle, on: bool) -> Result<bool, String> {
    let al = app.autolaunch();
    if on { al.enable() } else { al.disable() }.map_err(|e| e.to_string())?;
    al.is_enabled().map_err(|e| e.to_string())
}

/// "Quit" in the Quit window: stop the service, then the app.
#[tauri::command]
async fn quit_app(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.quitting.store(true, Ordering::SeqCst);
    daemon::stop(&state.client).await;
    app.exit(0);
    Ok(())
}

/// Windows' own folder picker (the wizard's first-run step, item 8).
/// `None` when the user cancels it.
#[tauri::command]
async fn pick_folder(app: AppHandle, start: Option<String>) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let mut d = app.dialog().file().set_title("Where should the Synclone folder be?");
    if let Some(dir) = start
        .map(std::path::PathBuf::from)
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
    {
        d = d.set_directory(dir);
    }
    tauri::async_runtime::spawn_blocking(move || d.blocking_pick_folder())
        .await
        .ok()
        .flatten()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

/// After a new Synclone folder was chosen: the service moves onto it by
/// itself, in the same process (D-039). Wait until it answers from there.
/// The error, if any, is in plain words for the window.
#[tauri::command]
async fn wait_service(state: State<'_, Arc<AppState>>, path: String) -> Result<(), String> {
    synclone_app::daemon::wait_for_folder(&state.client, &path).await
}

// Async, so neither runs on the main thread inside WebView2's callback.
#[tauri::command]
async fn open_window(app: AppHandle, page: String, drive_id: Option<i64>) {
    // A window about one drive (Remove from What needs attention).
    let query = drive_id.map(|id| format!("id={id}"));
    open_page(&app, &page, query.as_deref());
}

#[tauri::command]
async fn close_self(window: WebviewWindow) {
    let _ = window.close();
}

/// SYNCLONE_ADVANCED=1 also offers rclone's wrapper services (alias, crypt,
/// union...) in the wizard: the start of advanced mode (§6.4).
#[tauri::command]
fn advanced_mode() -> bool {
    synclone_core::dev_env("SYNCLONE_ADVANCED").as_deref() == Some("1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_at_sign_in_is_on_for_new_installs_and_off_stays_off() {
        assert!(autostart_entry_wanted(true, false), "a new install starts at sign-in");
        assert!(autostart_entry_wanted(false, true), "kept on, pointing at this copy");
        assert!(!autostart_entry_wanted(false, false), "turned off stays off");
    }
}
