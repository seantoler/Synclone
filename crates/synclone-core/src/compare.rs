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
    /// The service has no content hash and does not keep the time a file
    /// is given: the time it reports is its own (the upload's, or the
    /// entry's, which on Drime also moves at a rename and by itself after
    /// an upload, D-046). A new time on a file of the same size then says
    /// nothing either way: restamped by the service, or saved in place
    /// with the same ID (Drime's website editor, T1 of the 7 Dec retest,
    /// D-047). Such a pair is [`Verdict::Restamped`], and the content
    /// decides. First only for Drime, where it was measured; since D-050
    /// for every drive with neither a hash nor kept times.
    pub content_decides: bool,
    /// The service itself names the stored content (Drime, D-048), so a
    /// [`Verdict::Restamped`] pair can be settled by one small request
    /// instead of reading the file back.
    pub service_names_content: bool,
}

/// Services whose own API names a file's stored content, measured (D-048).
const NAMES_CONTENT: &[&str] = &["drime"];

/// How a drive tells a changed file from an unchanged one (D-050): the
/// first of these that the service allows, decided when the drive is
/// connected. A single file can still fall to the next one (a file
/// without a hash on a service that has them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareMethod {
    /// The service's content hash of this kind.
    Hash(String),
    /// No usable hash; the service keeps the time a file is given.
    SizeAndTime,
    /// Neither: the service's time is its own. A new time on a file of the
    /// same size is settled by the content, before it is taken as changed
    /// or as unchanged: by the service's own name for the content where
    /// it has one (`named`), else by reading the cloud's copy back.
    ContentWhenInDoubt { named: bool },
}

impl CompareMethod {
    /// A short stable word for programs and logs.
    pub fn key(&self) -> &'static str {
        match self {
            CompareMethod::Hash(_) => "hash",
            CompareMethod::SizeAndTime => "size-and-time",
            CompareMethod::ContentWhenInDoubt { named: true } => "content-name",
            CompareMethod::ContentWhenInDoubt { named: false } => "content-read-back",
        }
    }

    /// One sentence for a person (the drive's details).
    pub fn describe(&self) -> String {
        match self {
            CompareMethod::Hash(h) => format!(
                "By content: the service reports a checksum of each file ({}).",
                h.to_ascii_uppercase()
            ),
            CompareMethod::SizeAndTime => {
                "By size and modified time: the service reports no checksum of a file's content.".into()
            }
            CompareMethod::ContentWhenInDoubt { named: true } => {
                "By size, and by asking the service which content a file holds when its time changes: the service reports no checksum and sets file times itself.".into()
            }
            CompareMethod::ContentWhenInDoubt { named: false } => {
                "By size, and by reading the file back when its time changes: the service reports no checksum and sets file times itself. This uses more data than on other services.".into()
            }
        }
    }
}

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
            content_decides: !d.keeps_mod_times && d.hash_type.is_none(),
            service_names_content: !d.keeps_mod_times
                && d.hash_type.is_none()
                && NAMES_CONTENT.contains(&d.provider_type.as_str()),
        }
    }

    /// The drive's method, for its details and the log (D-050).
    pub fn method(&self) -> CompareMethod {
        match &self.hash_type {
            Some(h) if !self.ignore_hash => CompareMethod::Hash(h.clone()),
            _ if self.content_decides => CompareMethod::ContentWhenInDoubt {
                named: self.service_names_content,
            },
            _ => CompareMethod::SizeAndTime,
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
    /// A remote with no hash that cannot keep times reports its own time,
    /// which may move without the content changing: there another ID is
    /// another version, the same time (both known) is the same version,
    /// and anything else is [`Verdict::Restamped`]: the content decides.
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
        if self.content_decides {
            if let (Some(x), Some(y)) = (&a.id, &b.id) {
                if x != y {
                    return Verdict::Changed;
                }
            }
            // With no time on one side there is nothing to go on at all:
            // not taken as unchanged either.
            let both_timed = a.mtime_ns.is_some() && b.mtime_ns.is_some();
            return if same_time && both_timed {
                Verdict::Same
            } else {
                Verdict::Restamped
            };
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
            content_decides: false,
            service_names_content: false,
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
            content_decides: true,
            service_names_content: true,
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
        // No ID on one side: the time alone. Until D-050 a new time was
        // then "changed"; it is now a question for the content too, which
        // is never less careful: neither answer is assumed.
        assert_eq!(
            drime.compare(&m(5, 0, None), &with_id(5, 2_000_000_000, "a")),
            Verdict::Restamped
        );
        assert!(drime.same(&m(5, 0, None), &with_id(5, 0, "a")));
        // A service that keeps the times files are given: a new time is a
        // new version, as before.
        let other = VersionRules {
            keeps_mod_times: true,
            content_decides: false,
            service_names_content: false,
            ..drime.clone()
        };
        assert_eq!(other.compare(&a, &with_id(5, 2_000_000_000, "a")), Verdict::Changed);
    }

    fn drive(kind: &str, hash: Option<&str>, keeps: bool) -> Drive {
        Drive {
            id: 1,
            remote_name: "r".into(),
            display_name: "Cloud".into(),
            root_path: String::new(),
            provider_type: kind.into(),
            added_at: 0,
            paused: false,
            state: crate::types::DriveState::Connected,
            imported: false,
            hash_type: hash.map(str::to_string),
            time_tolerance_ns: 1_000_000_000,
            keeps_mod_times: keeps,
            poll_interval_secs: 300,
            attention: None,
        }
    }

    /// D-050: the method is the first the service allows, for every kind
    /// of drive, not only the ones Synclone knows by name.
    #[test]
    fn the_method_follows_what_the_service_reports() {
        let method = |kind, hash, keeps| VersionRules::for_drive(&drive(kind, hash, keeps)).method();
        assert_eq!(
            method("onedrive", Some("quickxor"), true),
            CompareMethod::Hash("quickxor".into())
        );
        // A hash wins even where times are not kept (pikpak, huaweidrive).
        assert_eq!(method("pikpak", Some("md5"), false), CompareMethod::Hash("md5".into()));
        assert_eq!(method("ftp", None, true), CompareMethod::SizeAndTime);
        assert_eq!(
            method("mega", None, false),
            CompareMethod::ContentWhenInDoubt { named: false }
        );
        assert_eq!(
            method("drime", None, false),
            CompareMethod::ContentWhenInDoubt { named: true }
        );
        // A wrapper over Drime is not asked for Drime's names (D-048).
        assert_eq!(
            method("alias", None, false),
            CompareMethod::ContentWhenInDoubt { named: false }
        );
        // OneDrive for Business: the hash is ignored, times are kept.
        let sharepoint = VersionRules {
            ignore_hash: true,
            ..VersionRules::for_drive(&drive("onedrive", Some("quickxor"), true))
        };
        assert_eq!(sharepoint.method(), CompareMethod::SizeAndTime);
        for m in [
            method("onedrive", Some("quickxor"), true),
            method("ftp", None, true),
            method("mega", None, false),
            method("drime", None, false),
        ] {
            let text = m.describe();
            for word in ["remote", "backend", "hash", "rclone", "VFS"] {
                assert!(!text.contains(word), "{text}");
            }
        }
    }

    /// D-050: with neither a hash nor kept times, on any service, a new
    /// time is never taken as unchanged and never as changed; and a
    /// missing time is no evidence of "unchanged".
    #[test]
    fn with_no_hash_and_no_kept_times_a_new_time_is_a_question_for_the_content() {
        let r = VersionRules::for_drive(&drive("mega", None, false));
        let with = |size, t: Option<i64>, id: Option<&str>| RemoteMeta {
            id: id.map(str::to_string),
            mtime_ns: t,
            ..m(size, 0, None)
        };
        // With IDs and without.
        for id in [Some("a"), None] {
            let a = with(5, Some(0), id);
            assert_eq!(r.compare(&a, &with(5, Some(60_000_000_000), id)), Verdict::Restamped);
            assert_eq!(r.compare(&a, &with(5, Some(0), id)), Verdict::Same);
            assert_eq!(r.compare(&a, &with(6, Some(0), id)), Verdict::Changed);
            assert_eq!(
                r.compare(&a, &with(5, None, id)),
                Verdict::Restamped,
                "no time: not 'unchanged'"
            );
        }
        assert_eq!(
            r.compare(&with(5, Some(0), Some("a")), &with(5, Some(0), Some("b"))),
            Verdict::Changed,
            "another file under the name"
        );
        // Where times are kept, nothing changes: a missing time with the
        // same size is still "unchanged", a new time is "changed".
        let kept = VersionRules::for_drive(&drive("ftp", None, true));
        assert_eq!(
            kept.compare(&with(5, Some(0), None), &with(5, None, None)),
            Verdict::Same
        );
        assert_eq!(
            kept.compare(&with(5, Some(0), None), &with(5, Some(60_000_000_000), None)),
            Verdict::Changed
        );
    }
}
