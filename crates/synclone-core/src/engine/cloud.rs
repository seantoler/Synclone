//! Every rclone call the engine makes for a drive goes through [`Cloud`].
//! It takes paths inside the drive (`RelPath`), builds the rclone path
//! (`remote:` + `root_path/<path>`), and checks it with [`scope::check`]
//! before rclone sees it. So a drive that shows one folder (D-034) cannot
//! list, download, upload to, move or delete anything above that folder,
//! even through a bad path read back from the database.
//!
//! It also holds a paused drive (retest item 3, D-039): every call that
//! moves data (upload, download, copy, move, delete, mkdir) reads the
//! drive's paused flag from the database at that moment and is refused
//! while it is set, whatever path the engine took to get there and however
//! old its copy of the drive is.

use anyhow::Result;
use synclone_rclone::{FsInfo, ListOpts, RcloneApi, RemoteEntry};

use super::Engine;
use crate::scope;
use crate::types::{Drive, RelPath};

pub struct Cloud<'a> {
    api: &'a dyn RcloneApi,
    db: &'a crate::db::Db,
    d: &'a Drive,
}

/// The refusal for a paused drive (see the module notes). The op runner
/// treats it as "wait", not as a failure.
#[derive(Debug)]
pub struct DrivePaused(pub String);

impl std::fmt::Display for DrivePaused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is paused", self.0)
    }
}

impl std::error::Error for DrivePaused {}

/// Whether `e` is (or wraps) a [`DrivePaused`] refusal.
pub fn is_paused(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<DrivePaused>().is_some()
            || c.downcast_ref::<CloudError>()
                .map(|ce| matches!(ce, CloudError::Refused(r) if r.downcast_ref::<DrivePaused>().is_some()))
                .unwrap_or(false)
    })
}

impl Engine {
    /// The cloud side of drive `d`, limited to its folder.
    pub fn cloud<'a>(&'a self, d: &'a Drive) -> Cloud<'a> {
        Cloud {
            api: self.api.as_ref(),
            db: self.db.as_ref(),
            d,
        }
    }
}

impl Cloud<'_> {
    fn path(&self, rel: &RelPath) -> Result<String> {
        let p = self.d.remote_path(rel);
        scope::check(self.d, &p)?;
        Ok(p)
    }

    /// Refuse while the drive is paused, as recorded now.
    fn not_paused(&self) -> Result<(), CloudError> {
        let paused = match self.db.drive(self.d.id) {
            Ok(Some(now)) => now.paused,
            // Not a stored drive (some tests): its own flag.
            _ => self.d.paused,
        };
        if paused {
            return Err(CloudError::Refused(anyhow::Error::new(DrivePaused(
                self.d.display_name.clone(),
            ))));
        }
        Ok(())
    }

    pub async fn list(&self, rel: &RelPath, opts: &ListOpts) -> Result<Vec<RemoteEntry>, CloudError> {
        let p = self.path(rel)?;
        Ok(self.api.list(&self.d.fs(), &p, opts).await?)
    }

    pub async fn stat(&self, rel: &RelPath, opts: &ListOpts) -> Result<Option<RemoteEntry>, CloudError> {
        let p = self.path(rel)?;
        Ok(self.api.stat(&self.d.fs(), &p, opts).await?)
    }

    /// The service's capabilities. Asked of the remote's root: it names no
    /// file or folder, and rclone reports the same for every path.
    pub async fn fsinfo(&self) -> Result<FsInfo, CloudError> {
        Ok(self.api.fsinfo(&self.d.fs()).await?)
    }

    pub async fn mkdir(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        Ok(self.api.mkdir(&self.d.fs(), &p).await?)
    }

    /// Upload the local file `dir/name` to `rel`.
    pub async fn upload(&self, dir: &str, name: &str, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        Ok(self.api.copyfile(dir, name, &self.d.fs(), &p).await?)
    }

    /// Download `rel` to the local file `dir/name`.
    pub async fn download(&self, rel: &RelPath, dir: &str, name: &str) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        Ok(self.api.copyfile(&self.d.fs(), &p, dir, name).await?)
    }

    /// Copy `rel` of this drive to `to` of drive `dst`, cloud to cloud
    /// (rclone streams it; nothing is stored here). Both paths pass their
    /// own drive's guard.
    pub async fn copy_to(&self, rel: &RelPath, dst: &Cloud<'_>, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        dst.not_paused()?;
        let (f, t) = (self.path(rel)?, dst.path(to)?);
        Ok(self.api.copyfile(&self.d.fs(), &f, &dst.d.fs(), &t).await?)
    }

    pub async fn movefile(&self, from: &RelPath, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let (f, t) = (self.path(from)?, self.path(to)?);
        Ok(self.api.movefile(&self.d.fs(), &f, &self.d.fs(), &t).await?)
    }

    pub async fn movedir(&self, from: &RelPath, to: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let (f, t) = (self.path(from)?, self.path(to)?);
        Ok(self.api.movedir(&self.d.fs(), &f, &t).await?)
    }

    pub async fn deletefile(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        Ok(self.api.deletefile(&self.d.fs(), &p).await?)
    }

    pub async fn purge(&self, rel: &RelPath) -> Result<(), CloudError> {
        self.not_paused()?;
        let p = self.path(rel)?;
        Ok(self.api.purge(&self.d.fs(), &p).await?)
    }
}

/// An rclone error (callers still match on "not found" and rate limits),
/// or the guard's refusal.
#[derive(Debug)]
pub enum CloudError {
    Rclone(synclone_rclone::RcloneError),
    Refused(anyhow::Error),
}

impl CloudError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, CloudError::Rclone(e) if e.is_not_found())
    }
    pub fn kind(&self) -> Option<synclone_rclone::ErrorKind> {
        match self {
            CloudError::Rclone(e) => Some(e.kind),
            CloudError::Refused(_) => None,
        }
    }
}

impl std::fmt::Display for CloudError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloudError::Rclone(e) => e.fmt(f),
            CloudError::Refused(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CloudError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CloudError::Rclone(e) => Some(e),
            CloudError::Refused(_) => None,
        }
    }
}

impl From<synclone_rclone::RcloneError> for CloudError {
    fn from(e: synclone_rclone::RcloneError) -> Self {
        CloudError::Rclone(e)
    }
}

impl From<anyhow::Error> for CloudError {
    fn from(e: anyhow::Error) -> Self {
        CloudError::Refused(e)
    }
}
