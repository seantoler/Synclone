//! Telling file versions apart (adapted from OpenCfDrive's FileVersions,
//! MIT; see DECISIONS.md D-006).

use chrono::{DateTime, Utc};
use synclone_rclone::RemoteEntry;

use crate::types::{Drive, RemoteMeta};

/// How a drive's remote tells versions apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRules {
    pub hash_type: Option<String>,
    pub tolerance_ns: i64,
    pub keeps_mod_times: bool,
    /// Compare by size and time only, never by hash (OneDrive for Business
    /// / SharePoint rewrite Office files on upload; PLAN.md §4.7).
    pub ignore_hash: bool,
    /// The service gives a file a new ID whenever its content is replaced,
    /// and its "modified" time is not the content's (Drime, D-046). With
    /// no hash to go by, the ID then tells versions apart and the time is
    /// not looked at.
    pub id_marks_version: bool,
}

/// Services measured to give a file a new ID when its content is replaced,
/// while their reported time also moves for other reasons (a rename, their
/// own processing after an upload). Only what was measured is listed: on a
/// service that overwrites in place, trusting the ID would hide a change
/// made in the cloud.
const ID_MARKS_VERSION: &[&str] = &["drime"];

impl VersionRules {
    pub fn for_drive(d: &Drive) -> Self {
        Self {
            hash_type: d.hash_type.clone(),
            tolerance_ns: d.time_tolerance_ns.max(1),
            keeps_mod_times: d.keeps_mod_times,
            ignore_hash: false,
            id_marks_version: !d.keeps_mod_times
                && d.hash_type.is_none()
                && ID_MARKS_VERSION.contains(&d.provider_type.as_str()),
        }
    }

    /// Whether `a` and `b` are the same version. Size first, then the
    /// remote's hash when both have one, else the time within tolerance.
    /// A remote that cannot keep times still compares its own upload time:
    /// that changes whenever the file is written. Where the ID is known to
    /// mark the version (see [`ID_MARKS_VERSION`]), it decides instead.
    pub fn same(&self, a: &RemoteMeta, b: &RemoteMeta) -> bool {
        if a.is_dir != b.is_dir {
            return false;
        }
        if a.is_dir {
            return true;
        }
        if a.size != b.size {
            return false;
        }
        if !self.ignore_hash {
            if let (Some(x), Some(y)) = (&a.hash, &b.hash) {
                return x.eq_ignore_ascii_case(y);
            }
        }
        if self.id_marks_version {
            if let (Some(x), Some(y)) = (&a.id, &b.id) {
                return x == y;
            }
        }
        match (a.mtime_ns, b.mtime_ns) {
            (Some(x), Some(y)) => (x - y).abs() < self.tolerance_ns,
            // Nothing else to go on: same size and no times means unchanged.
            _ => true,
        }
    }
}

pub fn to_ns(t: &DateTime<Utc>) -> i64 {
    t.timestamp_nanos_opt().unwrap_or_else(|| t.timestamp() * 1_000_000_000)
}

/// Convert an rclone listing entry into `RemoteMeta`, keeping only the
/// drive's hash type.
pub fn remote_meta(e: &RemoteEntry, hash_type: Option<&str>) -> RemoteMeta {
    RemoteMeta {
        is_dir: e.is_dir,
        size: if e.is_dir { 0 } else { e.size },
        mtime_ns: e.mod_time.as_ref().map(to_ns),
        hash: hash_type.and_then(|h| e.hash(h)).map(|s| s.to_ascii_lowercase()),
        id: e.id.clone().filter(|s| !s.is_empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(size: i64, t: i64, h: Option<&str>) -> RemoteMeta {
        RemoteMeta {
            is_dir: false,
            size,
            mtime_ns: Some(t),
            hash: h.map(str::to_string),
            id: None,
        }
    }

    #[test]
    fn hash_beats_time_and_size_comes_first() {
        let r = VersionRules {
            hash_type: Some("md5".into()),
            tolerance_ns: 1_000_000_000,
            keeps_mod_times: true,
            ignore_hash: false,
            id_marks_version: false,
        };
        assert!(
            r.same(&m(1, 0, Some("a")), &m(1, 99_000_000_000, Some("A"))),
            "touch is not a change"
        );
        assert!(
            !r.same(&m(1, 0, Some("a")), &m(1, 0, Some("b"))),
            "same time, new content"
        );
        assert!(!r.same(&m(1, 0, Some("a")), &m(2, 0, Some("a"))));
        assert!(
            r.same(&m(1, 0, None), &m(1, 999_999_999, Some("a"))),
            "within precision"
        );
        assert!(!r.same(&m(1, 0, None), &m(1, 1_000_000_000, None)));
        let sp = VersionRules { ignore_hash: true, ..r };
        assert!(
            sp.same(&m(1, 0, Some("a")), &m(1, 0, Some("b"))),
            "SharePoint: hash ignored"
        );
    }

    #[test]
    fn where_the_id_marks_the_version_the_time_is_not_looked_at() {
        let with_id = |size, t, id: &str| RemoteMeta {
            id: Some(id.into()),
            ..m(size, t, None)
        };
        let drime = VersionRules {
            hash_type: None,
            tolerance_ns: 1_000_000_000,
            keeps_mod_times: false,
            ignore_hash: false,
            id_marks_version: true,
        };
        // Restamped by the service (a rename, its own processing).
        assert!(drime.same(&with_id(5, 0, "a"), &with_id(5, 743_000_000_000, "a")));
        // Replaced within the same second, with the same size.
        assert!(!drime.same(&with_id(5, 0, "a"), &with_id(5, 0, "b")));
        assert!(!drime.same(&with_id(5, 0, "a"), &with_id(6, 0, "a")));
        // No ID on one side: the time, as before.
        assert!(!drime.same(&m(5, 0, None), &with_id(5, 2_000_000_000, "a")));
        assert!(drime.same(&m(5, 0, None), &with_id(5, 0, "a")));
        // Other services: the time still counts although the ID is the same.
        let other = VersionRules {
            id_marks_version: false,
            ..drime
        };
        assert!(!other.same(&with_id(5, 0, "a"), &with_id(5, 2_000_000_000, "a")));
    }
}
