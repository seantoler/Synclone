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
/// (D-046). What it reads without that flag is mostly for its own display:
/// the picture it shows for the most recent file on its Home page
/// downloaded that file every time a window opened (F3 of the 6 Dec
/// retest).
///
/// Not always, though: "Send to > Compressed (zipped) folder" reads the
/// file the same plain way (T4 of the 7 Dec retest; measured, D-047:
/// priority 5, the whole range, no flag, as on Home). Nothing in the
/// request tells the two apart. What does is that a file a person sends
/// somewhere is selected in the Explorer window showing its folder.
const READS_FOR_DISPLAY: &[(&str, &str)] = &[("explorer.exe", "File Explorer")];

/// Why a request does not download a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Who asked, in plain words ("Windows Search indexing").
    pub who: String,
    /// A program a person uses, reading for its own display.
    pub for_display: bool,
}

impl Refusal {
    /// The line for Recent activity (T7 of the 7 Dec retest).
    pub fn line(&self, file: &str) -> String {
        if self.for_display {
            format!("Not downloaded: {} wanted a preview of {file}", self.who)
        } else {
            format!("Not downloaded: {} wanted to read {file}", self.who)
        }
    }

    /// The same for the log.
    pub fn reason(&self) -> String {
        if self.for_display {
            format!("{}, for its own display of a file nobody selected", self.who)
        } else {
            self.who.clone()
        }
    }
}

/// Why this request may not download a file, or `None` when it is a person
/// opening the file. `explicit`: Windows was asked for the whole file by
/// name (`CfHydratePlaceholder`), not just read from. `selected`: whether
/// the file is selected in an Explorer window showing its folder; asked
/// only when everything else says "for display".
pub fn refusal(r: &Requester, explicit: bool, selected: impl FnOnce() -> bool) -> Option<Refusal> {
    if let Some(who) = background_reader(r) {
        return Some(Refusal {
            who,
            for_display: false,
        });
    }
    if !explicit {
        if let Some((_, what)) = READS_FOR_DISPLAY
            .iter()
            .find(|(exe, _)| r.exe.eq_ignore_ascii_case(exe))
        {
            if !selected() {
                return Some(Refusal {
                    who: (*what).to_string(),
                    for_display: true,
                });
            }
        }
    }
    None
}

/// Whether `r` is served only because the file is selected (for saying so
/// in Recent activity).
pub fn reads_for_display(r: &Requester) -> bool {
    READS_FOR_DISPLAY.iter().any(|(exe, _)| r.exe.eq_ignore_ascii_case(exe))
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
        let no = || false;
        assert!(refusal(&explorer, false, no).is_some(), "a read for its own display");
        assert!(refusal(&req("Explorer.EXE", 1), false, no).is_some());
        assert_eq!(refusal(&explorer, true, no), None, "open, copy, move, drag out");
        // Other programs read as they always did.
        for exe in ["notepad.exe", "Photos.exe", "powershell.exe"] {
            assert_eq!(refusal(&req(exe, 1), false, no), None, "{exe}");
            assert_eq!(refusal(&req(exe, 1), true, no), None, "{exe}");
        }
        // Background readers stay refused however they ask.
        assert!(refusal(&req("SearchProtocolHost.exe", 1), true, no).is_some());
        assert!(refusal(&req("anything.exe", 0), true, no).is_some());
    }

    /// T4 of the 7 Dec retest: "Send to > Compressed (zipped) folder" on
    /// Test 1.txt was refused, "Error 0x8007018B". Its read looks exactly
    /// like the one above; the file being selected is what differs.
    #[test]
    fn explorer_gets_a_file_the_person_has_selected() {
        let explorer = req("explorer.exe", 1);
        assert_eq!(refusal(&explorer, false, || true), None);
        // The selection is not even looked at when it cannot matter.
        let never = || -> bool { panic!("asked Explorer for nothing") };
        assert_eq!(refusal(&explorer, true, never), None);
        assert_eq!(refusal(&req("notepad.exe", 1), false, never), None);
        // And it lets no background reader in.
        assert!(refusal(&req("SearchProtocolHost.exe", 1), false, || true).is_some());
        assert!(refusal(&req("dllhost.exe", 1), false, || true).is_some());
    }

    /// T7: "Did not download X: File Explorer, to show a preview, asked for
    /// it, not someone opening it" was hard to read.
    #[test]
    fn a_refusal_reads_plainly() {
        let r = refusal(&req("explorer.exe", 1), false, || false).unwrap();
        assert_eq!(
            r.line("Photos/a.jpg"),
            "Not downloaded: File Explorer wanted a preview of Photos/a.jpg"
        );
        let r = refusal(&req("SearchProtocolHost.exe", 1), false, || false).unwrap();
        assert_eq!(
            r.line("a.txt"),
            "Not downloaded: Windows Search indexing wanted to read a.txt"
        );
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
