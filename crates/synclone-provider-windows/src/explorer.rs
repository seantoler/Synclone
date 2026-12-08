//! Which folders are open in Explorer windows right now (D-031), through
//! the Shell's window list (`IShellWindows`), the same list Explorer
//! itself keeps. Read-only; a failure just means "none".
//!
//! Also which files are selected in those windows (D-047): the one thing
//! that tells a file a person is sending somewhere from a file Explorer
//! reads for its own display.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{IShellFolderViewDual, IShellWindows, IWebBrowser2, PathCreateFromUrlW, ShellWindows};

/// File-system folders shown in open Explorer windows.
pub fn open_folders() -> Vec<PathBuf> {
    // COM is set up per thread; do it on a short-lived thread of our own so
    // the caller's threading model never matters.
    std::thread::spawn(|| unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let out = list().unwrap_or_default();
        if init.is_ok() {
            CoUninitialize();
        }
        out
    })
    .join()
    .unwrap_or_default()
}

unsafe fn list() -> windows::core::Result<Vec<PathBuf>> {
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let n = windows.Count()?;
    let mut out = Vec::new();
    for i in 0..n {
        let Ok(disp) = windows.Item(&VARIANT::from(i)) else {
            continue;
        };
        let Ok(browser) = disp.cast::<IWebBrowser2>() else {
            continue;
        };
        let Ok(url) = browser.LocationURL() else { continue };
        if let Some(p) = path_from_url(&url.to_string()) {
            out.push(p);
        }
    }
    Ok(out)
}

/// How long one look at Explorer's selection is reused. Explorer asks for
/// the same file dozens of times within a few milliseconds.
const SELECTION_KEPT: Duration = Duration::from_millis(300);
/// How long to wait for Explorer's answer. Explorer is the one waiting for
/// the file, so it may not answer at all; then the answer is "no".
const SELECTION_WAIT: Duration = Duration::from_millis(1500);

/// Whether `file` is selected in an Explorer window that shows its folder:
/// what it is when a person right-clicks it and sends it somewhere.
pub fn is_selected(file: &Path) -> bool {
    static SEEN: Mutex<Option<(Instant, Vec<PathBuf>)>> = Mutex::new(None);
    // Held while asking: the requests of one burst share one answer.
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !matches!(&*seen, Some((at, _)) if at.elapsed() < SELECTION_KEPT) {
        *seen = Some((Instant::now(), selected_files()));
    }
    let Some((_, files)) = &*seen else { return false };
    files.iter().any(|f| same_path(f, file))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Files selected in open Explorer windows, each in the window of its own
/// folder. (Not Home, search results or libraries: their location is not
/// a folder on disk.)
pub fn selected_files() -> Vec<PathBuf> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let out = list_selected().unwrap_or_default();
        if init.is_ok() {
            CoUninitialize();
        }
        let _ = tx.send(out);
    });
    rx.recv_timeout(SELECTION_WAIT).unwrap_or_default()
}

unsafe fn list_selected() -> windows::core::Result<Vec<PathBuf>> {
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let n = windows.Count()?;
    let mut out = Vec::new();
    for i in 0..n {
        let Ok(disp) = windows.Item(&VARIANT::from(i)) else {
            continue;
        };
        let Ok(browser) = disp.cast::<IWebBrowser2>() else {
            continue;
        };
        let Some(folder) = browser.LocationURL().ok().and_then(|u| path_from_url(&u.to_string())) else {
            continue;
        };
        let Ok(view) = browser.Document().and_then(|d| d.cast::<IShellFolderViewDual>()) else {
            continue;
        };
        let Ok(items) = view.SelectedItems() else { continue };
        // A person sends a few files, not a folder's worth of "select all".
        for j in 0..items.Count().unwrap_or(0).min(500) {
            let Ok(item) = items.Item(&VARIANT::from(j)) else {
                continue;
            };
            let Ok(path) = item.Path() else { continue };
            let path = PathBuf::from(path.to_string());
            if path.parent().is_some_and(|p| same_path(p, &folder)) {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// `file:///C:/a%20b` → `C:\a b` (the Shell's own decoding).
fn path_from_url(url: &str) -> Option<PathBuf> {
    if !url.to_ascii_lowercase().starts_with("file:") {
        return None;
    }
    let w: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 2048];
    let mut len = buf.len() as u32;
    unsafe {
        PathCreateFromUrlW(PCWSTR(w.as_ptr()), windows::core::PWSTR(buf.as_mut_ptr()), &mut len, 0).ok()?;
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_urls() {
        assert_eq!(
            path_from_url("file:///C:/Users/me/Synclone/My%20Drive/a"),
            Some(PathBuf::from(r"C:\Users\me\Synclone\My Drive\a"))
        );
        assert_eq!(path_from_url("https://example.com/"), None);
        assert_eq!(path_from_url(""), None);
    }

    #[test]
    fn listing_windows_never_fails() {
        // Whatever is open on this machine; must not panic or hang.
        let _ = open_folders();
        let started = Instant::now();
        let _ = selected_files();
        assert!(!is_selected(Path::new(r"C:\no\such\folder\file.txt")));
        assert!(started.elapsed() < SELECTION_WAIT * 3);
    }
}
