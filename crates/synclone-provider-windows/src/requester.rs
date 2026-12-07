//! Who asked Windows for a cloud-only file's content (finding 7 of the 4 Dec
//! retest). Windows passes the requesting process with every download
//! request. Synclone logs it, shows it in Recent activity, and refuses
//! requests from programs that read files in the background without anyone
//! opening them (search indexing, thumbnails and file properties made by
//! system helpers, Defender scans, services). Only a person opening a file,
//! in a program they started, downloads it (DECISIONS.md D-044).

use std::ffi::OsString;

/// The program behind a download request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requester {
    /// The executable's file name (`Photos.exe`), or the package name.
    pub exe: String,
    pub pid: u32,
    /// 0: a Windows service, outside anyone's desktop.
    pub session: u32,
    /// The package (Store apps), if any.
    pub package: String,
    pub command_line: Option<String>,
}

impl Requester {
    pub fn new(
        name: OsString,
        pid: u32,
        session: u32,
        path: Option<std::path::PathBuf>,
        command_line: Option<OsString>,
    ) -> Self {
        // Windows says "UNKNOWN" for a program outside any package.
        let package = Some(name.to_string_lossy().to_string())
            .filter(|n| n != "UNKNOWN")
            .unwrap_or_default();
        let exe = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .or_else(|| (!package.is_empty()).then(|| package.clone()))
            .unwrap_or_else(|| "an unnamed program".into());
        Self {
            exe,
            pid,
            session,
            package,
            command_line: command_line.map(|c| c.to_string_lossy().to_string()),
        }
    }

    pub fn from_process(p: &cloud_filter::filter::Process) -> Self {
        Self::new(p.name(), p.id(), p.session_id(), p.path(), p.command_line())
    }

    /// "Photos.exe (process 1234)", for the log and Recent activity.
    pub fn describe(&self) -> String {
        let mut s = format!("{} (process {}", self.exe, self.pid);
        if !self.package.is_empty() && !self.package.eq_ignore_ascii_case(&self.exe) {
            s.push_str(&format!(", {}", self.package));
        }
        if self.session == 0 {
            s.push_str(", a Windows service");
        }
        s.push(')');
        s
    }
}

/// Programs that read files on their own, with what they are, in plain
/// words. Matched on the executable's name, ignoring case.
const BACKGROUND_READERS: &[(&str, &str)] = &[
    ("SearchIndexer.exe", "Windows Search indexing"),
    ("SearchProtocolHost.exe", "Windows Search indexing"),
    ("SearchFilterHost.exe", "Windows Search indexing"),
    ("SearchHost.exe", "Windows Search"),
    ("SearchApp.exe", "Windows Search"),
    // The COM surrogate: thumbnails and file properties made out of process.
    (
        "dllhost.exe",
        "a Windows helper making thumbnails or reading file details",
    ),
    ("StartMenuExperienceHost.exe", "the Start menu"),
    ("ShellExperienceHost.exe", "the Windows shell"),
    ("RuntimeBroker.exe", "a Windows background task"),
    ("backgroundTaskHost.exe", "a Windows background task"),
    ("taskhostw.exe", "a Windows background task"),
    ("svchost.exe", "a Windows service"),
    ("Widgets.exe", "Windows widgets"),
    ("WidgetService.exe", "Windows widgets"),
    ("PhoneExperienceHost.exe", "Phone Link"),
    ("MsMpEng.exe", "Microsoft Defender"),
    ("MpDefenderCoreService.exe", "Microsoft Defender"),
    ("NisSrv.exe", "Microsoft Defender"),
    ("smartscreen.exe", "Microsoft Defender SmartScreen"),
];

/// Why `r` may not download a file, in plain words, or `None` when it is a
/// program a person runs (and so a person opening the file).
pub fn background_reader(r: &Requester) -> Option<String> {
    if let Some((_, what)) = BACKGROUND_READERS
        .iter()
        .find(|(exe, _)| r.exe.eq_ignore_ascii_case(exe))
    {
        return Some((*what).to_string());
    }
    // Session 0 holds services, never a person's programs. (Process 4 is
    // the kernel itself.)
    if r.session == 0 || r.pid == 4 {
        return Some("a Windows service".into());
    }
    None
}

/// Programs a person uses that also read files by themselves. File
/// Explorer asks for the whole file by name ("explicit") when a person
/// opens a file, copies it, moves it or drags it out; that was measured
/// (D-046). What it reads without that flag is for its own display: the
/// picture it shows for the most recent file on its Home page downloaded
/// that file every time a window opened (F3 of the 6 Dec retest).
const READS_FOR_DISPLAY: &[(&str, &str)] = &[("explorer.exe", "File Explorer, to show a preview,")];

/// Why this request may not download a file, in plain words, or `None`
/// when it is a person opening the file. `explicit`: Windows was asked for
/// the whole file by name (`CfHydratePlaceholder`), not just read from.
pub fn refusal(r: &Requester, explicit: bool) -> Option<String> {
    if let Some(why) = background_reader(r) {
        return Some(why);
    }
    if !explicit {
        if let Some((_, what)) = READS_FOR_DISPLAY
            .iter()
            .find(|(exe, _)| r.exe.eq_ignore_ascii_case(exe))
        {
            return Some((*what).to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(exe: &str, session: u32) -> Requester {
        Requester::new(
            OsString::new(),
            100,
            session,
            Some(format!(r"C:\Windows\System32\{exe}").into()),
            None,
        )
    }

    #[test]
    fn background_readers_are_refused_and_people_s_programs_are_not() {
        for exe in [
            "SearchProtocolHost.exe",
            "searchprotocolhost.EXE",
            "dllhost.exe",
            "MsMpEng.exe",
        ] {
            assert!(background_reader(&req(exe, 1)).is_some(), "{exe}");
        }
        assert!(background_reader(&req("anything.exe", 0)).is_some(), "services");
        for exe in [
            "notepad.exe",
            "Photos.exe",
            "explorer.exe",
            "WINWORD.EXE",
            "powershell.exe",
        ] {
            assert_eq!(background_reader(&req(exe, 1)), None, "{exe}");
        }
    }

    /// F3 of the 6 Dec retest, from the trial's log: "requested by
    /// explorer.exe (process 24880) (priority 5, bytes 0..169287)" with no
    /// "explicit" downloaded a picture each time Explorer's Home opened.
    #[test]
    fn explorer_downloads_only_when_it_asks_for_the_whole_file() {
        let explorer = req("explorer.exe", 1);
        assert!(refusal(&explorer, false).is_some(), "a read for its own display");
        assert!(refusal(&req("Explorer.EXE", 1), false).is_some());
        assert_eq!(refusal(&explorer, true), None, "open, copy, move, drag out");
        // Other programs read as they always did.
        for exe in ["notepad.exe", "Photos.exe", "powershell.exe"] {
            assert_eq!(refusal(&req(exe, 1), false), None, "{exe}");
            assert_eq!(refusal(&req(exe, 1), true), None, "{exe}");
        }
        // Background readers stay refused however they ask.
        assert!(refusal(&req("SearchProtocolHost.exe", 1), true).is_some());
        assert!(refusal(&req("anything.exe", 0), true).is_some());
    }

    #[test]
    fn a_requester_is_described_by_its_program() {
        let r = Requester::new(
            "Microsoft.Windows.Photos_8wekyb3d8bbwe".into(),
            42,
            1,
            Some(r"\Device\HarddiskVolume3\Program Files\WindowsApps\Photos.exe".into()),
            None,
        );
        assert_eq!(
            r.describe(),
            "Photos.exe (process 42, Microsoft.Windows.Photos_8wekyb3d8bbwe)"
        );
        let r = Requester::new("UNKNOWN".into(), 7, 0, None, None);
        assert_eq!(r.describe(), "an unnamed program (process 7, a Windows service)");
    }
}
