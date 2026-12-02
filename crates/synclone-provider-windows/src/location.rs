//! Where the Synclone folder may live (retest item 8, D-038). Chosen once,
//! on first run, before any cloud is added. The Cloud Files API works only
//! on local NTFS volumes, and the folder becomes Windows' sync root, so:
//! a folder (not a whole drive), empty, on a fixed NTFS drive inside this
//! computer, not inside another cloud's folder or the temp folder.
//!
//! [`facts`] reads the disk; [`judge`] turns facts into a plain reason, so
//! every refusal is tested without a USB stick or a network share.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW, GetVolumePathNameW};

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

/// Whether the volume `drive` ("D:") sits on USB or a memory card, as the
/// device tree tells: the disk holding it hangs off a USB or SD bus
/// device. (Windows reports USB hard disks as fixed drives.)
///
/// This asks Plug and Play, which opens no device. It used to open the
/// volume itself (`\\.\D:`) and query the storage driver with
/// `DeviceIoControl`. Opening a raw volume is what MITRE ATT&CK calls
/// "Direct Volume Access", a defense-evasion technique, and it was new in
/// the build Microsoft Defender flagged as `Behavior:Win32/DefenseEvasion`
/// (D-039).
fn on_usb_or_card(drive: &str) -> bool {
    match disk_device_chain(drive) {
        Some(ids) => ids.iter().any(|id| is_usb_or_card_device(id)),
        None => false,
    }
}

/// A device instance ID names a USB or SD device.
fn is_usb_or_card_device(id: &str) -> bool {
    let id = id.to_ascii_uppercase();
    ["USB\\", "USBSTOR\\", "UASPSTOR\\", "SD\\", "SDBUS\\"]
        .iter()
        .any(|p| id.starts_with(p))
}

mod pnp {
    //! Plug and Play lookups (cfgmgr32). Nothing here opens a device.
    use super::{from_wide, wide};
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_IDW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW, CM_Get_Device_Interface_ListW,
        CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_PropertyW, CM_Get_Parent, CM_Locate_DevNodeW,
        CM_GETIDLIST_FILTER_REMOVALRELATIONS, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL,
        CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{DEVPKEY_Device_InstanceId, DEVPROPTYPE};

    /// GUID_DEVINTERFACE_VOLUME and GUID_DEVINTERFACE_DISK (winioctl.h).
    pub const VOLUME: GUID = GUID::from_u128(0x53f5630d_b6bf_11d0_94f2_00a0c91efb8b);
    pub const DISK: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);

    fn multi_sz(buf: &[u16]) -> Vec<String> {
        buf.split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    /// Present device interfaces of `class`.
    pub fn interfaces(class: &GUID) -> Vec<String> {
        unsafe {
            let mut len = 0u32;
            if CM_Get_Device_Interface_List_SizeW(&mut len, class, PCWSTR::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
                != CR_SUCCESS
            {
                return Vec::new();
            }
            // Never an empty buffer: Windows writes the closing NUL even
            // then, and an empty Vec's pointer points at nothing.
            if len == 0 {
                return Vec::new();
            }
            let mut list = vec![0u16; len as usize + 1];
            if CM_Get_Device_Interface_ListW(class, PCWSTR::null(), &mut list, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
                != CR_SUCCESS
            {
                return Vec::new();
            }
            multi_sz(&list)
        }
    }

    /// The device instance ID behind a device interface.
    pub fn instance_of(iface: &str) -> Option<String> {
        let iw = wide(std::ffi::OsStr::new(iface));
        let mut kind = DEVPROPTYPE::default();
        let mut buf = vec![0u8; 1024];
        let mut size = buf.len() as u32;
        let r = unsafe {
            CM_Get_Device_Interface_PropertyW(
                PCWSTR(iw.as_ptr()),
                &DEVPKEY_Device_InstanceId,
                &mut kind,
                Some(buf.as_mut_ptr()),
                &mut size,
                0,
            )
        };
        if r != CR_SUCCESS {
            return None;
        }
        let n = (size as usize).min(buf.len()) / 2;
        let w: Vec<u16> = (0..n)
            .map(|i| u16::from_le_bytes([buf[2 * i], buf[2 * i + 1]]))
            .collect();
        Some(from_wide(&w))
    }

    /// What goes when `instance` is removed (a disk: its volumes).
    pub fn removal_relations(instance: &str) -> Vec<String> {
        let iw = wide(std::ffi::OsStr::new(instance));
        unsafe {
            let mut len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR(iw.as_ptr()), CM_GETIDLIST_FILTER_REMOVALRELATIONS)
                != CR_SUCCESS
            {
                return Vec::new();
            }
            if len == 0 {
                return Vec::new();
            }
            let mut list = vec![0u16; len as usize + 1];
            if CM_Get_Device_ID_ListW(PCWSTR(iw.as_ptr()), &mut list, CM_GETIDLIST_FILTER_REMOVALRELATIONS)
                != CR_SUCCESS
            {
                return Vec::new();
            }
            multi_sz(&list)
        }
    }

    /// `instance` and every device above it, up to the root.
    pub fn ancestry(instance: &str) -> Vec<String> {
        let iw = wide(std::ffi::OsStr::new(instance));
        let mut node = 0u32;
        let mut chain = Vec::new();
        unsafe {
            if CM_Locate_DevNodeW(&mut node, PCWSTR(iw.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                return chain;
            }
            for _ in 0..32 {
                let mut name = [0u16; 512];
                if CM_Get_Device_IDW(node, &mut name, 0) == CR_SUCCESS {
                    chain.push(from_wide(&name));
                }
                let mut parent = 0u32;
                if CM_Get_Parent(&mut parent, node, 0) != CR_SUCCESS {
                    break;
                }
                node = parent;
            }
        }
        chain
    }
}

/// The device instance IDs from the disk holding volume `drive` ("D:") up
/// to the root of the device tree, or `None` if it is not found.
pub fn disk_device_chain(drive: &str) -> Option<Vec<String>> {
    use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    let volume_name = |mount: &str| -> Option<String> {
        let w = wide(std::ffi::OsStr::new(mount));
        let mut out = [0u16; 64];
        unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(w.as_ptr()), &mut out) }.ok()?;
        Some(from_wide(&out).to_ascii_lowercase())
    };
    let want = volume_name(&format!("{}\\", drive.trim_end_matches('\\')))?;
    let volume = pnp::interfaces(&pnp::VOLUME)
        .into_iter()
        .find(|i| volume_name(&format!("{i}\\")).as_deref() == Some(want.as_str()))
        .and_then(|i| pnp::instance_of(&i))?;
    pnp::interfaces(&pnp::DISK)
        .into_iter()
        .filter_map(|i| pnp::instance_of(&i))
        .find(|disk| {
            pnp::removal_relations(disk)
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&volume))
        })
        .map(|disk| pnp::ancestry(&disk))
}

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
    for (name, at) in registered_sync_roots() {
        if own_root.map(|o| is_under(&at, o) && is_under(o, &at)).unwrap_or(false) {
            continue;
        }
        if is_under(&path, &at) || is_under(&at, &path) {
            f.inside_cloud_folder = Some(name);
            break;
        }
    }
    f
}

/// Every cloud folder registered on this computer (any app, any user):
/// its display name and path. Read from the registry, where Windows keeps
/// them (`SyncRootManager`), rather than through WinRT: on GitHub's
/// Windows image the WinRT list crashed the process when asked from a
/// plain thread (D-039).
pub fn registered_sync_roots() -> Vec<(String, PathBuf)> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_SZ, RRF_RT_REG_SZ,
    };
    const BASE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SyncRootManager";
    let mut out = Vec::new();
    unsafe {
        let mut base = HKEY::default();
        let bw = wide(std::ffi::OsStr::new(BASE));
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(bw.as_ptr()), None, KEY_READ, &mut base).is_err() {
            return out;
        }
        for i in 0..4096u32 {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(
                base,
                i,
                Some(windows::core::PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let id = String::from_utf16_lossy(&name[..len as usize]);
            // The display name, unless it is a resource reference.
            let mut display = [0u16; 512];
            let mut size = (display.len() * 2) as u32;
            let sub = wide(std::ffi::OsStr::new(&id));
            let val = wide(std::ffi::OsStr::new("DisplayNameResource"));
            let shown = if RegGetValueW(
                base,
                PCWSTR(sub.as_ptr()),
                PCWSTR(val.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(display.as_mut_ptr() as *mut _),
                Some(&mut size),
            )
            .is_ok()
            {
                from_wide(&display)
            } else {
                String::new()
            };
            let shown = if shown.is_empty() || shown.starts_with('@') {
                id.split('!').next().unwrap_or(&id).to_string()
            } else {
                shown
            };
            let users = wide(std::ffi::OsStr::new(&format!("{id}\\UserSyncRoots")));
            let mut uk = HKEY::default();
            if RegOpenKeyExW(base, PCWSTR(users.as_ptr()), None, KEY_READ, &mut uk).is_err() {
                continue;
            }
            for j in 0..256u32 {
                let mut vname = [0u16; 256];
                let mut vlen = vname.len() as u32;
                let mut data = [0u8; 2048];
                let mut dlen = data.len() as u32;
                let mut kind = REG_SZ;
                if RegEnumValueW(
                    uk,
                    j,
                    Some(windows::core::PWSTR(vname.as_mut_ptr())),
                    &mut vlen,
                    None,
                    Some(&mut kind.0),
                    Some(data.as_mut_ptr()),
                    Some(&mut dlen),
                )
                .is_err()
                {
                    break;
                }
                if kind != REG_SZ {
                    continue;
                }
                let n = (dlen as usize).min(data.len()) / 2;
                let w: Vec<u16> = (0..n)
                    .map(|k| u16::from_le_bytes([data[2 * k], data[2 * k + 1]]))
                    .collect();
                let at = from_wide(&w);
                if !at.is_empty() {
                    out.push((shown.clone(), normalize(Path::new(&at))));
                }
            }
            let _ = RegCloseKey(uk);
        }
        let _ = RegCloseKey(base);
    }
    out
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

    /// The bus check finds the system drive in the device tree without
    /// opening any device (D-039), and it is not on USB or a card.
    #[test]
    fn the_system_drive_is_found_in_the_device_tree() {
        // Every fixed drive here is looked up without harm (GitHub's runner
        // has a ReFS Dev Drive as D:).
        for letter in 'C'..='Z' {
            let d = format!("{letter}:");
            if std::path::Path::new(&format!("{d}\\")).exists() {
                eprintln!("{d}: {:?} (USB or card: {})", disk_device_chain(&d), on_usb_or_card(&d));
            }
        }
        let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        match disk_device_chain(&sys) {
            Some(chain) => {
                assert!(!chain.is_empty());
                eprintln!("{sys}: {chain:?}");
                assert!(!on_usb_or_card(&sys), "{chain:?}");
            }
            // Some virtual machines and CI images have no disk device node
            // for the volume; the check then says "not USB", as before.
            None => eprintln!("NOTE: no disk device node found for {sys} here"),
        }
        // Other apps' cloud folders, read from the registry: a folder
        // inside one is refused.
        let roots = registered_sync_roots();
        eprintln!("{} cloud folders registered here", roots.len());
        assert!(roots.iter().all(|(_, p)| p.is_absolute()));
        if let Some((name, at)) = roots.iter().find(|(_, p)| p.is_dir()) {
            let f = facts(&at.join("Synclone"), None);
            assert_eq!(f.inside_cloud_folder.as_deref(), Some(name.as_str()), "{f:?}");
        }
        for id in [
            "USBSTOR\\DISK&VEN_SANDISK",
            "USB\\VID_0781",
            "SD\\VID_03",
            "UASPSTOR\\X",
        ] {
            assert!(is_usb_or_card_device(id), "{id}");
        }
        for id in ["SCSI\\DISK&VEN_NVME", "PCI\\VEN_8086", "STORAGE\\VOLUME\\X", "ROOT\\X"] {
            assert!(!is_usb_or_card_device(id), "{id}");
        }
    }
}
