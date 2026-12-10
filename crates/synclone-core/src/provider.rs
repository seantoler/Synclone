//! The `Provider` trait: the only way the engine touches the OS
//! (PLAN.md §2.4). Implementations: the stub (plain folders, tests and
//! Linux), Windows Cloud Files API (Phase 4), macOS File Provider (Phase 6).

use std::path::{Path, PathBuf};

use crate::types::*;

pub type ProviderResult<T> = anyhow::Result<T>;

/// Rules for which names the local file system can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameRules {
    /// Reject `<>:"/\|?*`, control characters, trailing dots/spaces and
    /// reserved device names (CON, NUL, COM1...).
    pub windows: bool,
    /// Names differing only in case collide.
    pub case_insensitive: bool,
}

impl NameRules {
    pub const POSIX: NameRules = NameRules {
        windows: false,
        case_insensitive: false,
    };
    pub const WINDOWS: NameRules = NameRules {
        windows: true,
        case_insensitive: true,
    };
    pub const MACOS: NameRules = NameRules {
        windows: false,
        case_insensitive: true,
    };
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderEvent {
    /// The user opened a placeholder.
    HydrationRequested {
        drive: DriveId,
        path: RelPath,
    },
    /// The OS filled a placeholder itself (Windows streams the content when
    /// a program opens it). `size` / `mtime_ns` describe the version the
    /// placeholder stood for, as it is now on disk.
    Hydrated {
        drive: DriveId,
        path: RelPath,
        size: i64,
        mtime_ns: i64,
        /// The program that opened it, as Windows reported it (finding 7
        /// of the 4 Dec retest), for the log and Recent activity.
        by: Option<String>,
        /// Whether Windows asked for the whole file by name, as Explorer
        /// does when a person opens or copies it (true), or a program just
        /// read it (false). `None` where the OS does not say. Shown under
        /// the entry in Recent activity (F3 of the 6 Dec retest).
        explicit: Option<bool>,
    },
    /// "Save to device" / "Always keep on this device".
    PinRequested {
        drive: DriveId,
        path: RelPath,
        recursive: bool,
    },
    /// "Remove from device" / "Free up space".
    FreeRequested {
        drive: DriveId,
        path: RelPath,
        recursive: bool,
    },
    LocalCreated {
        drive: DriveId,
        path: RelPath,
    },
    LocalModified {
        drive: DriveId,
        path: RelPath,
    },
    LocalRenamed {
        drive: DriveId,
        from: RelPath,
        to: RelPath,
    },
    LocalDeleted {
        drive: DriveId,
        path: RelPath,
    },
    /// A file or folder left its drive: to another drive, to the Synclone
    /// folder itself, or out of the Synclone folder. Moving out is copying
    /// (the owner's rule, 29 Nov): the cloud original stays and shows here
    /// again as a placeholder, and nothing goes to Synclone's trash.
    LocalMovedOut {
        drive: DriveId,
        path: RelPath,
    },
    /// A file or folder arrived at `path` from `from` in another drive.
    /// What has content here is uploaded; what was only in the other cloud
    /// (placeholders, folders never opened) is copied cloud to cloud.
    LocalMovedIn {
        drive: DriveId,
        path: RelPath,
        from_drive: DriveId,
        from: RelPath,
    },
    /// The user browsed into a folder.
    FolderEnumerated {
        drive: DriveId,
        path: RelPath,
    },
    /// The drive's top-level folder was deleted: treat as disconnect.
    DriveRootRemoved {
        drive: DriveId,
    },
    /// The drive's top-level folder was renamed: new display name.
    DriveRootRenamed {
        drive: DriveId,
        new_name: String,
    },
}

/// One entry of a local scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub path: RelPath,
    pub status: LocalStatus,
}

pub trait Provider: Send + Sync {
    /// Where to record the progress of downloads the provider serves
    /// itself (Windows: a file opened from a cloud-only placeholder).
    fn attach_transfers(&self, _transfers: std::sync::Arc<crate::engine::progress::Transfers>) {}
    /// Create the drive's top-level folder.
    fn register_drive(&self, drive: &Drive) -> ProviderResult<()>;
    /// Remove the drive's local folder. Never touches remote data.
    fn unregister_drive(&self, drive: &Drive) -> ProviderResult<()>;
    /// Disconnect without removing anything that has content (the owner's
    /// rule, item 12): files with content stay where they are as ordinary
    /// files, cloud-only placeholders go, the folder keeps its name and
    /// place. Never touches remote data.
    fn release_drive(&self, drive: &Drive) -> ProviderResult<()>;
    /// Create or update placeholders for `items` (children of `parent`).
    /// Existing downloaded files are left as they are.
    fn upsert_placeholders(&self, drive: &Drive, parent: &RelPath, items: &[ItemMeta]) -> ProviderResult<()>;
    /// Remove the local copy or placeholder (downloaded content goes to the
    /// OS Recycle Bin / Trash).
    fn remove_local(&self, drive: &Drive, path: &RelPath) -> ProviderResult<()>;
    /// `Placeholder` frees the local content (dehydrate). `Downloaded` marks
    /// it to be kept (pinned against OS eviction).
    fn set_state(&self, drive: &Drive, path: &RelPath, state: LocalState) -> ProviderResult<()>;
    /// Whether a program has the file open (for writing, where the OS can tell).
    fn is_open(&self, drive: &Drive, path: &RelPath) -> ProviderResult<bool>;
    /// What is on disk at `path`.
    fn local_status(&self, drive: &Drive, path: &RelPath) -> ProviderResult<LocalStatus>;
    /// Where a downloaded file's content lives on disk (uploads read it).
    fn content_path(&self, drive: &Drive, path: &RelPath) -> PathBuf;
    /// Put downloaded content in place, replacing a placeholder or an older
    /// copy. Refuses (error) if the local file no longer matches `expected`
    /// (it changed since the engine decided). Returns the new fingerprint.
    fn commit_download(
        &self,
        drive: &Drive,
        path: &RelPath,
        staged: &Path,
        meta: &ItemMeta,
        expected: LocalStatus,
    ) -> ProviderResult<LocalFingerprint>;
    /// Rename a local item (remote renames). Must fail rather than
    /// overwrite anything at `to`.
    fn rename_local(&self, drive: &Drive, from: &RelPath, to: &RelPath) -> ProviderResult<()>;
    /// Copy a downloaded local file to a new local path (conflict copies).
    fn copy_local(&self, drive: &Drive, from: &RelPath, to: &RelPath) -> ProviderResult<()>;
    /// Create a local folder.
    fn create_dir(&self, drive: &Drive, path: &RelPath) -> ProviderResult<()>;
    /// Walk the drive's local folder (to find changes made while Synclone
    /// was not running, or where the OS reports none).
    fn scan(&self, drive: &Drive) -> ProviderResult<Vec<LocalEntry>>;
    /// Whether the OS has listed this folder, so its placeholders exist and
    /// must be kept up to date. Folders never browsed are filled on demand.
    fn is_populated(&self, drive: &Drive, dir: &RelPath) -> bool;
    fn name_rules(&self) -> NameRules;
    /// The OS event stream; taken once by the daemon.
    fn take_events(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<ProviderEvent>>;

    /// The file `path` is in sync with the cloud (the engine checked): make
    /// sure the OS shows it so, without changing anything else, pins
    /// included. Windows clears a file's in-sync mark when it is renamed or
    /// moved, and Explorer then shows sync arrows for good (bug 2 of the
    /// alpha.1 trial).
    fn refresh_in_sync(&self, _drive: &Drive, _path: &RelPath) -> ProviderResult<()> {
        Ok(())
    }

    /// `path` exists here but is never synced (an ignored file such as
    /// `desktop.ini`): show no sync status for it. On Windows an ordinary
    /// file inside the sync root shows sync arrows, and its folder then
    /// shows no icon at all (retest bug 3).
    fn mark_excluded(&self, _drive: &Drive, _path: &RelPath) -> ProviderResult<()> {
        Ok(())
    }

    /// The folder `path` is in sync with the cloud: show it so (Windows:
    /// make it a placeholder and mark it in sync, or Explorer keeps its
    /// sync arrows; bug 2 of the alpha.1 trial).
    fn mark_dir_synced(&self, _drive: &Drive, _path: &RelPath) -> ProviderResult<()> {
        Ok(())
    }

    /// Folders of this drive the user has open right now (Windows: open
    /// Explorer windows). The engine checks them for cloud changes more
    /// often (D-031).
    fn open_folders(&self, _drive: &Drive) -> Vec<RelPath> {
        Vec::new()
    }

    /// The copy of `path` the OS kept when the user deleted it (Windows:
    /// the Recycle Bin), if one is still there with exactly the size and
    /// modification time `fp`. Changes nothing (D-032).
    fn find_deleted_copy(
        &self,
        _drive: &Drive,
        _path: &RelPath,
        _fp: &LocalFingerprint,
    ) -> ProviderResult<Option<DeletedCopy>> {
        Ok(None)
    }

    /// Take a copy found by [`Provider::find_deleted_copy`] back out of the
    /// OS's keeping: move its content to `to` (a staging file outside the
    /// drive folder) and drop the OS's record of it.
    fn take_deleted_copy(&self, _copy: &DeletedCopy, _to: &Path) -> ProviderResult<()> {
        anyhow::bail!("this provider keeps no deleted copies")
    }

    /// Stop serving the OS (the service is quitting). Windows: disconnect
    /// from the sync root at once, so a new service can take it over; the
    /// registration stays.
    fn disconnect(&self) {}
}

/// A deleted file the OS still holds (see [`Provider::find_deleted_copy`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedCopy {
    /// Where its content is now (readable in place).
    pub content: PathBuf,
    /// The OS's record of it (Windows: the `$I` file), removed when taken.
    pub record: Option<PathBuf>,
}
