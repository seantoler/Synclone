//! Where the Synclone folder may live (retest item 8, D-038). Chosen once,
//! on first run, before any cloud is added. The Cloud Files API works only
//! on local NTFS volumes, and the folder becomes Windows' sync root, so:
//! a folder (not a whole drive), empty, on a fixed NTFS drive inside this
//! computer, not inside another cloud's folder or the temp folder.
//!
//! [`facts`] reads the disk; [`judge`] turns facts into a plain reason, so
//! every refusal is tested without a USB stick or a network share.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumePathNameW};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceProperty, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY,
};
use windows::Win32::System::IO::DeviceIoControl;

/// What [`judge`] needs to know about a candidate folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub absolute: bool,
    /// `\\server\share\...`
    pub unc: bool,
    /// "D:" (empty when there is none).
    pub drive: String,
    /// The drive letter names a volume on this computer.
    pub volume_found: bool,
    pub network: bool,
    /// A removable drive, or one on USB or a memory card (Windows reports
    /// USB hard disks as fixed).
    pub removable: bool,
    /// "NTFS", "exFAT", "FAT32", ...
    pub file_system: String,
    pub is_drive_root: bool,
    pub is_file: bool,
    pub not_empty: bool,
    pub in_temp: bool,
    /// Inside (or at) another app's cloud folder: its name.
    pub inside_cloud_folder: Option<String>,
}

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
// STORAGE_BUS_TYPE values (winioctl.h).
const BUS_USB: i32 = 7;
const BUS_SD: i32 = 12;
const BUS_MMC: i32 = 13;

/// The plain reason a folder cannot be the Synclone folder, if any.
pub fn judge(f: &Facts) -> Result<(), String> {
    if !f.absolute {
        return Err("Type a full folder path, such as D:\\Synclone.".into());
    }
    if f.unc || f.network {
        return Err(if f.drive.is_empty() {
            "That is a network location. Choose a folder on a drive inside this computer.".into()
        } else {
            format!(
                "{} is a network drive. Choose a folder on a drive inside this computer.",
                f.drive
            )
        });
    }
    if !f.volume_found {
        return Err(format!("There is no drive {} on this computer.", f.drive));
    }
    if f.removable {
        return Err(format!(
            "{} is a removable drive, such as a USB drive or a memory card. Choose a drive that stays in this computer.",
            f.drive
        ));
    }
    if !f.file_system.eq_ignore_ascii_case("NTFS") {
        return Err(format!(
            "{} is formatted as {}. Cloud files work only on drives formatted as NTFS.",
            f.drive,
            if f.file_system.is_empty() {
                "something else"
            } else {
                &f.file_system
            }
        ));
    }
    if f.is_drive_root {
        return Err(format!(
            "Choose a folder on {}, not the whole drive. For example {}\\Synclone.",
            f.drive, f.drive
        ));
    }
    if f.is_file {
        return Err("That is a file, not a folder.".into());
    }
    if f.in_temp {
        return Err("Windows does not allow this in the folder for temporary files. Choose another place.".into());
    }
    if let Some(other) = &f.inside_cloud_folder {
        return Err(format!(
            "That folder is inside {other}'s folder. Choose a place outside other cloud storage folders."
        ));
    }
    if f.not_empty {
        return Err("That folder is not empty. Choose an empty folder, or type the name of a new one.".into());
    }
    Ok(())
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// The folder as it will be used: absolute, without `..` or a trailing
/// separator.
pub fn normalize(path: &Path) -> PathBuf {
    let p = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn is_under(p: &Path, dir: &Path) -> bool {
    let (p, dir) = (
        p.display().to_string().to_lowercase(),
        dir.display().to_string().to_lowercase(),
    );
    let dir = dir.trim_end_matches('\\');
    p == dir || p.starts_with(&format!("{dir}\\"))
}

/// Whether the volume holding `root` ("D:\") sits on USB or a memory card.
fn on_usb_or_card(drive: &str) -> bool {
    let Ok(f) = std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(3)
        .open(format!("\\\\.\\{drive}"))
    else {
        return false;
    };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut out = vec![0u8; 1024];
    let mut got = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            HANDLE(f.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out.as_mut_ptr() as *mut _),
            out.len() as u32,
            Some(&mut got),
            None,
        )
    };
    if ok.is_err() || (got as usize) < std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return false;
    }
    let d = unsafe { &*(out.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
    matches!(d.BusType.0, BUS_USB | BUS_SD | BUS_MMC)
}

use std::os::windows::fs::OpenOptionsExt;

/// Read what [`judge`] needs about `path` from this computer. `own_root`:
/// Synclone's current folder, which is not "another cloud's folder".
pub fn facts(path: &Path, own_root: Option<&Path>) -> Facts {
    let mut f = Facts {
        absolute: path.is_absolute(),
        ..Default::default()
    };
    if !f.absolute {
        return f;
    }
    let path = normalize(path);
    let s = path.display().to_string();
    if s.starts_with("\\\\") {
        f.unc = true;
        return f;
    }
    let mut vol = vec![0u16; 300];
    let w = wide(path.as_os_str());
    let root = match unsafe { GetVolumePathNameW(PCWSTR(w.as_ptr()), &mut vol) } {
        Ok(()) => from_wide(&vol),
        Err(_) => s.get(..3).unwrap_or("").to_string(),
    };
    f.drive = root.trim_end_matches('\\').to_string();
    if f.drive.starts_with("\\\\") {
        f.unc = true;
        return f;
    }
    let rw = wide(std::ffi::OsStr::new(&root));
    let kind = unsafe { GetDriveTypeW(PCWSTR(rw.as_ptr())) };
    f.volume_found = matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_REMOTE) || kind > DRIVE_REMOTE;
    f.network = kind == DRIVE_REMOTE;
    f.removable = kind == DRIVE_REMOVABLE || (kind == DRIVE_FIXED && on_usb_or_card(&f.drive));
    let mut fs = vec![0u16; 64];
    if unsafe { GetVolumeInformationW(PCWSTR(rw.as_ptr()), None, None, None, None, Some(&mut fs)) }.is_ok() {
        f.file_system = from_wide(&fs);
    }
    f.is_drive_root = path.parent().is_none() || s.trim_end_matches('\\').eq_ignore_ascii_case(&f.drive);
    f.is_file = path.is_file();
    f.not_empty = path.is_dir() && std::fs::read_dir(&path).map(|mut r| r.next().is_some()).unwrap_or(true);
    let temp = normalize(&std::env::temp_dir());
    f.in_temp = is_under(&path, &temp);
    if let Ok(roots) = cloud_filter::root::active_roots() {
        for r in roots {
            let at = r.path();
            if own_root.map(|o| is_under(&at, o) && is_under(o, &at)).unwrap_or(false) {
                continue;
            }
            if is_under(&path, &at) || is_under(&at, &path) {
                f.inside_cloud_folder = Some(r.display_name().to_string_lossy().to_string());
                break;
            }
        }
    }
    f
}

/// Check a folder for the Synclone folder; the folder to use, or why not.
pub fn check(path: &Path, own_root: Option<&Path>) -> Result<PathBuf, String> {
    judge(&facts(path, own_root))?;
    Ok(normalize(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok() -> Facts {
        Facts {
            absolute: true,
            drive: "D:".into(),
            volume_found: true,
            file_system: "NTFS".into(),
            ..Default::default()
        }
    }

    #[test]
    fn each_refusal_has_a_plain_reason() {
        assert_eq!(judge(&ok()), Ok(()));
        let cases: Vec<(Facts, &str)> = vec![
            (
                Facts {
                    absolute: false,
                    ..ok()
                },
                "full folder path",
            ),
            (
                Facts {
                    unc: true,
                    drive: String::new(),
                    ..ok()
                },
                "network location",
            ),
            (Facts { network: true, ..ok() }, "D: is a network drive"),
            (
                Facts {
                    volume_found: false,
                    ..ok()
                },
                "There is no drive D:",
            ),
            (
                Facts {
                    removable: true,
                    ..ok()
                },
                "D: is a removable drive",
            ),
            (
                Facts {
                    file_system: "exFAT".into(),
                    ..ok()
                },
                "formatted as exFAT",
            ),
            (
                Facts {
                    is_drive_root: true,
                    ..ok()
                },
                "not the whole drive",
            ),
            (Facts { is_file: true, ..ok() }, "a file, not a folder"),
            (Facts { in_temp: true, ..ok() }, "temporary files"),
            (
                Facts {
                    inside_cloud_folder: Some("OneDrive".into()),
                    ..ok()
                },
                "inside OneDrive's folder",
            ),
            (
                Facts {
                    not_empty: true,
                    ..ok()
                },
                "not empty",
            ),
        ];
        for (f, want) in cases {
            let r = judge(&f).unwrap_err();
            assert!(r.contains(want), "{f:?}: {r}");
        }
    }

    #[test]
    fn facts_of_this_computer() {
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let root = facts(Path::new(&format!("{sys}\\")), None);
        assert!(root.volume_found && root.is_drive_root, "{root:?}");
        assert!(judge(&root).unwrap_err().contains("not the whole drive"));
        // A new folder in the repository's target folder (local NTFS here).
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/location-test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let fresh = base.join("Synclone");
        let f = facts(&fresh, None);
        if !f.file_system.eq_ignore_ascii_case("NTFS") {
            // GitHub's Windows runners build on a ReFS Dev Drive.
            assert!(check(&fresh, None).unwrap_err().contains("formatted as"), "{f:?}");
            eprintln!("NOTE: {} is {}; the rest needs an NTFS drive", f.drive, f.file_system);
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        assert_eq!(check(&fresh, None), Ok(normalize(&fresh)));
        std::fs::create_dir_all(&fresh).unwrap();
        assert!(check(&fresh, None).is_ok(), "an empty folder is fine");
        std::fs::write(fresh.join("x.txt"), b"x").unwrap();
        assert!(check(&fresh, None).unwrap_err().contains("not empty"));
        assert!(check(&fresh.join("x.txt"), None).unwrap_err().contains("a file"));
        assert!(check(&std::env::temp_dir().join("Synclone"), None)
            .unwrap_err()
            .contains("temporary"));
        assert!(check(Path::new(r"\\server\share\Synclone"), None)
            .unwrap_err()
            .contains("network"));
        assert!(check(Path::new("Synclone"), None).is_err() || Path::new("Synclone").is_absolute());
        let _ = std::fs::remove_dir_all(&base);
    }
}
