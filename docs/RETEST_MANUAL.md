# Retest: what only a person can check

One page. Everything else is done by scripts: `retest.ps1` (the file work), `installer-check.ps1` (the installer's pages) and `desktop-checks.ps1` (Explorer's menus and windows), all run by `vm-run.ps1` in the test machine (`scripts/retest/README.md`, D-054).

**Moved to `desktop-checks.ps1` on 10 Dec**, and no longer on this page: Explorer's Home downloading nothing (D1), Send to > Compressed (zipped) folder on one file and on several (D2, D3), Windows 11's Compress to > ZIP file (D4), the three status icons and a new file's arrows-then-check (D5), "What needs attention" with two items (D6), Windows Security's protection history (D7), one Synclone entry in the navigation pane (D8), and Drime's website editor saving in place, alone and against an edit waiting on this PC (D9a, D9b: the script works the website in the machine's Edge with the mouse and keys, in the session already signed in). The script keeps a picture of the screen for every step; a glance through them (`target\vm-runs\<time>\synclone-desktop-checks-<time>\*.png`) replaces the old part 3. If D9a or D9b says INCONCLUSIVE, the website did not do its part (signed out, or its pages changed): its pictures show what it showed, and the old steps are in this file's history (before 10 Dec).

What is left needs a person because it needs a password, an administrator's prompt, or eyes on how something reads. Two minutes without part 2.

Write down for each step: OK, or what you saw instead.

## 1. How the windows read (2 minutes; the pictures do not cover it)

1. Tray menu: the headline says "Up to date"; each drive's submenu has Open folder, Refresh, Pause, Details and Disconnect.
2. Trash, Conflicts, Recent activity, Settings and a drive's Details open and read well: no cut-off text, no raw error text, drive names on activity lines.

## 2. Installer and sign-in (only when the installer or the wizard changed, and before a release)

`installer-check.ps1` already walks the copy installed just for you: the new build over the running copy, and with `-AlsoUninstall` an uninstall that keeps settings and a new install. What is left:

**2a. Downloading and starting the signed installer.** No SmartScreen or browser warning; the pages show the right name and version with no cut-off text.

**2b. Uninstall with the box ticked.** Settings, Apps, Installed apps, Synclone, **Uninstall**; tick **Also delete settings and sync history**; Uninstall. Afterwards: `%LOCALAPPDATA%\Synclone` is gone (or holds only `Recovered`); the Synclone folder is an ordinary folder with the files that were on this device, and no cloud-only files; the navigation pane has no Synclone entry after Explorer restarts.

**2c. A copy for everyone, and the administrator prompt.** Run the installer, choose **Anyone who uses this computer**: exactly one administrator prompt; it installs in `C:\Program Files\Synclone`; Synclone starts as you, not as administrator (Task Manager, Details, "Elevated": No). Then, from the administrator's account while the test account's Synclone is running: uninstall from Settings. The end message lists the test account's folder as released; in the test account the Synclone folder opens as an ordinary folder.

**2d. Browser sign-in and the wizard.** After 2b the drives are gone, so connect them again by hand, which is the check: tray, **Add cloud storage**; the first step asks where the Synclone folder goes; OneDrive, "Sign in with your browser", approve in the browser, choose the one folder `_synclone-test`, keep the name `OneDrive_synclone-test`, Finish. Then Drime with its token, and Google Drive. Each drive's folder opens in Explorer with cloud icons only; nothing downloads by itself. A sign-in that fails reads as one plain paragraph with the technical text under "Details".

In the test machine, take a new snapshot afterwards (`scripts/retest/README.md`, "Refreshing the snapshots").
