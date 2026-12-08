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
    /// The service's "modified" time is the entry's, not the content's:
    /// it also moves at a rename and by itself after an upload (Drime,
    /// D-046), and the service has no hash. A new time on the same ID and
    /// size then says nothing either way: the website's own editor saves
    /// in place, with the same ID (T1 of the 7 Dec retest, D-047). Such a
    /// pair is [`Verdict::Restamped`], and the content decides.
    pub id_marks_version: bool,
}

/// Services whose reported time moves for reasons other than new content
/// (a rename, their own processing after an upload), measured. On these a
/// new ID or a new size is a new version, and a new time alone is a
/// question ([`Verdict::Restamped`]).
const ID_MARKS_VERSION: &[&str] = &["drime"];

/// What two descriptions of a cloud file say about its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The same version.
    Same,
    /// Another version.
    Changed,
    /// The same ID and size with another time, on a service whose time is
    /// not the content's: unchanged (the service restamped it) or edited
    /// in place. Only the content can tell; until it has been compared,
    /// this is never taken as unchanged, and never uploaded over.
    Restamped,
}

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

    /// Whether `a` and `b` are known to be the same version. A pair that
    /// is only [`Verdict::Restamped`] is not: callers that can compare the
    /// content use [`Self::compare`] and do so.
    pub fn same(&self, a: &RemoteMeta, b: &RemoteMeta) -> bool {
        self.compare(a, b) == Verdict::Same
    }

    /// Compare two descriptions of a cloud file. Size first, then the
    /// remote's hash when both have one, else the time within tolerance.
    /// A remote that cannot keep times still compares its own upload time:
    /// that changes whenever the file is written. Where that time also
    /// moves by itself (see [`ID_MARKS_VERSION`]), another ID is another
    /// version and another time on the same ID is [`Verdict::Restamped`].
    pub fn compare(&self, a: &RemoteMeta, b: &RemoteMeta) -> Verdict {
        let verdict = |same: bool| if same { Verdict::Same } else { Verdict::Changed };
        if a.is_dir != b.is_dir {
            return Verdict::Changed;
        }
        if a.is_dir {
            return Verdict::Same;
        }
        if a.size != b.size {
            return Verdict::Changed;
        }
        if !self.ignore_hash {
            if let (Some(x), Some(y)) = (&a.hash, &b.hash) {
                return verdict(x.eq_ignore_ascii_case(y));
            }
        }
        let same_time = match (a.mtime_ns, b.mtime_ns) {
            (Some(x), Some(y)) => (x - y).abs() < self.tolerance_ns,
            // Nothing else to go on: same size and no times means unchanged.
            _ => true,
        };
        if self.id_marks_version {
            if let (Some(x), Some(y)) = (&a.id, &b.id) {
                return match (x == y, same_time) {
                    (false, _) => Verdict::Changed,
                    (true, true) => Verdict::Same,
                    (true, false) => Verdict::Restamped,
                };
            }
        }
        verdict(same_time)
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

    /// PR #18 had "same ID and size: the same version, whatever the time"
    /// here (`where_the_id_marks_the_version_the_time_is_not_looked_at`).
    /// That hid an edit made in Drime's own editor (T1 of the 7 Dec
    /// retest), so a new time on the same ID is now its own answer.
    #[test]
    fn on_drime_a_new_time_on_the_same_id_is_neither_same_nor_changed() {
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
        // Restamped by the service (a rename, its own processing), or
        // edited in place by its website's editor: not known which.
        let (a, b) = (with_id(5, 0, "a"), with_id(5, 743_000_000_000, "a"));
        assert_eq!(drime.compare(&a, &b), Verdict::Restamped);
        assert!(!drime.same(&a, &b), "never taken as unchanged");
        assert_eq!(drime.compare(&a, &with_id(5, 999_999_999, "a")), Verdict::Same);
        // Replaced within the same second, with the same size.
        assert_eq!(
            drime.compare(&with_id(5, 0, "a"), &with_id(5, 0, "b")),
            Verdict::Changed
        );
        assert_eq!(
            drime.compare(&with_id(5, 0, "a"), &with_id(6, 0, "a")),
            Verdict::Changed
        );
        // No ID on one side: the time, as before.
        assert_eq!(
            drime.compare(&m(5, 0, None), &with_id(5, 2_000_000_000, "a")),
            Verdict::Changed
        );
        assert!(drime.same(&m(5, 0, None), &with_id(5, 0, "a")));
        // Other services: a new time is a new version, as before.
        let other = VersionRules {
            id_marks_version: false,
            ..drime
        };
        assert_eq!(other.compare(&a, &with_id(5, 2_000_000_000, "a")), Verdict::Changed);
    }
}
