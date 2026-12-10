# Retest kit

Does the file work of a retest round in the test account, checks the results and writes one report (DECISIONS.md D-049). The steps for the owner are in `HUMAN_TODO.md` item 6; what a script cannot do is on one page, `docs/RETEST_MANUAL.md` (`MANUAL-CHECKS.md` in the downloaded kit).

| File | What it is |
| --- | --- |
| `retest.ps1` | The retest: checks 1 to 11 on the test drives (8d renames each test drive's folder and back; 10 is issue #31: a file renamed onto the name of a file just deleted, then on, and for synced files Empty Trash afterwards; 11 removes each test drive and adds it back with the same name, last because the drive comes back with a new number; with `-LargeFile`, 12 is a large file there and back: free space looked at first, upload, Free up space, copy back by File Explorer with its dialog's remaining-size figure read, the service's percentages both ways, the SHA-256, and the service's own trash emptied afterwards in accounts marked as made for testing). Also `-PrepareManual` and `-RemoveManual` for the manual page's files, and `-Local` to prove the kit without any cloud account. |
| `installer-check.ps1` | The installer paths that need no administrator: the new build over the running copy; with `-AlsoUninstall`, uninstalled keeping settings and installed again. |
| `desktop-checks.ps1` | The steps of the manual page a script can do on the desktop after all: Explorer's Home, Send to > Compressed (zipped) folder, Compress to > ZIP file, the status icons, "What needs attention" with two items, Windows Security's history, and on Drime the website's editor saving in place (in Edge, in the session already signed in). It works Explorer's own menus, so nobody may be at the keyboard. |
| `vm-run.ps1` | Runs a whole round in the Hyper-V test machine from the PC that hosts it: snapshot, install, connect, the three scripts above, reports back, a one-screen summary. See "The test machine" below. |
| `vm-guest.ps1` | The part of `vm-run.ps1` that runs inside the machine. Not for use by hand. |
| `installer-gui.ps1` (in `scripts/`) | Presses the installer's and the uninstaller's buttons; shared with the release workflow's installer test. |

The **Windows release** workflow packs these as the artifact `synclone-retest-kit`, next to the installer. It is a workflow artifact only, never a release asset.

## In the test account

Windows PowerShell 5.1, standard user, Synclone installed and running, the test drives connected by hand, each on a cloud folder named `_synclone-test`.

```powershell
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\retest.ps1
```

Options: `-Drives <name>,<name>` (default: every connected drive on a `_synclone-test` folder), `-LargeFileMB <n>` (a timed upload, off by default), `-KeepRunFolder`, `-DrimeWaitMinutes <n>` (default 4), `-TimeoutScale 2` on a slow connection.

**Pace and count (D-055).** Against real clouds the kit waits three seconds before each check (`-PauseBetweenChecksSec`) and leaves at least two seconds between two of its own questions to one cloud (`-CloudQuestionEveryMs`), so that a round does not look like an attack to the service. The report ends with the requests made to each cloud during the run: Synclone's (counted by the service, one request to rclone, which may be several to the cloud), the kit's own rclone commands, and how many were answered by "slow down" or by refusing. Everything the kit does on the cloud side goes through rclone; it never works the OneDrive or Google Drive websites. The one website worked by a script is Drime's editor (`desktop-checks.ps1`, D9), because nothing else saves the way it does.

Output: `C:\Users\Public\synclone-retest-<time>\report.txt` (paste it into the chat) and `logs.zip` (logs and database copies, taken before any cleanup). Exit code 0 only if no check failed.

Each check ends as one of:

| Result | Meaning |
| --- | --- |
| `PASS` | What the check is about happened, and Synclone did the right thing. |
| `FAIL` | Something went wrong; the lines under it say what. |
| `INCONCLUSIVE` | Nothing went wrong, but what the check is about did not happen in this run, so it shows nothing either way. Counted on its own in the `RESULT` line, never as passed. Check 2e (a file renamed while its upload runs) when the upload was not running at the rename; check 6a when Drime did not move the file's time by itself. Run again; for 6a a longer `-DrimeWaitMinutes` may catch it. |
| `SKIP` | Not run here (wrong kind of drive, `-Local`, an option). |

## The installer check

```powershell
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\installer-check.ps1
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\installer-check.ps1 -Setup C:\Users\Public\Downloads\Synclone-0.1.0-alpha.1-windows-x64-setup.exe -AlsoUninstall
```

`-Setup <path>` names the installer to check. Left out, the newest `Synclone-*-windows-x64-setup.exe` in `C:\Users\Public\Downloads` is used, then the newest in `C:\Users\Public`, then in the account's own Downloads folder; the script prints which one it took. If there is none it says what it needs and ends with exit code 2. It never stops to ask. Other options: `-AlsoUninstall` (also uninstall, keeping settings, and install again), `-AllowUnsigned` (a pull request's build), `-OutRoot <folder>` (where the report folder goes; default `C:\Users\Public`).

## What it touches

- **Files:** only inside `_retest-<time>` in each test drive's folder (`_retest-manual` for `-PrepareManual`). Every path goes through one function that refuses anything outside that folder. A drive whose cloud folder is not `_synclone-test` is refused.
- **Synclone:** through the service's own interface, the one the tray and the windows use, with a fixed list of calls: reading (status, drives, settings, activity, steps waiting, Trash, conflicts) and the actions a person has in the tray (Refresh, Pause, Resume, Disconnect, connect again, Restore selected, Delete selected). Delete selected is only ever sent with the IDs of the run's own Trash entries; the whole Trash is never emptied. Disconnect is never sent with "forget" or "sign out".
- **The cloud:** with the `rclone.exe` Synclone ships and the account's existing sign-ins, only inside the run's folder: listing, and the cloud edit, cloud replacement and cloud delete some checks need. The sign-ins are never read, printed or copied; command lines and outputs in the report pass through a filter for tokens.
- **Windows Recycle Bin:** files Synclone put there because the run deleted them in the cloud are removed again, matched by their original path inside the run's folder. Nothing else in the Recycle Bin is touched.
- **Cleanup:** at the end the run's folder is deleted in the cloud and here, and its own Trash entries are removed. Then the kit looks, whatever happened before: check 9a fails with `NOT CLEANED UP` when the run's folder is still on this PC or still in the cloud folder. (Paths longer than 260 characters, which Windows PowerShell 5.1 cannot remove, are removed with `rd` on the long form of the path, inside the run's folder only.)
- **A service's own trash** (Google Drive's, OneDrive's recycle bin, Drime's trash) is emptied only when all of these hold, checked just before, every time: the account carries the mark; the runner passed the record of the test accounts (`-TestAccounts`); the machine was restored from a snapshot that record lists (`-Snapshot`); and the service, asked then with that very sign-in, names an email address whose SHA-256 is the one recorded for that service. Otherwise nothing is emptied and the report's notes say why. Run by hand, the kit never empties a service's trash. See `test-accounts.ps1` and D-064.

Check 8c disconnects each test drive and connects it again, which is the whole drive by nature; it does so only for drives on a `_synclone-test` folder. Check 8d renames each test drive's folder in the Synclone folder to `<name> renamed`, which renames the drive, and renames it back; the cloud is not touched. If the run stops in between, the kit renames it back at the end, or says in the report's notes which folder to rename by hand.

## Proving the kit (`-Local`)

```powershell
cargo build -p synclone-cli
powershell -ExecutionPolicy Bypass -File scripts\retest\retest.ps1 -Local -ServiceExe target\debug\synclonectl.exe
```

Starts a developer build of the service in `target\tmp\retest-local-<pid>` with its own settings folder, pipe, Synclone folder and a temporary rclone config holding two drives backed by rclone's local backend, then runs the same checks. No cloud account, no real Synclone folder and no real rclone settings are used. CI runs this on Windows on every push (`ci.yml`), and the release workflow runs it against the installed build (`-InstalledCopy`, CI only).

What the local backend cannot show is reported as SKIP, never PASS: check 6a (Drime moving a file's time by itself).

## Whole clouds (`-WholeCloud`)

`retest.ps1 -WholeCloud` runs on drives that show a whole cloud, so that whole-cloud behaviour is tested too. It does so only for a cloud whose top folder holds a file named `synclone-throwaway-account.txt`: the mark that the account was made for testing and everything in it may be created, changed and deleted. A whole-cloud drive without the mark is refused, with or without the switch; without the switch only drives on a `_synclone-test` folder are accepted, as before. The kit still keeps its files inside `_retest-<time>` (at the top of the cloud), but check 8c disconnects and connects the whole drive and 8d renames its folder.

The mark is written by `vm-run.ps1 -MarkThrowawayAccounts`, never by the kit itself. Never put it in an account that holds anything you want to keep.

## The test machine

`vm-run.ps1` drives the Hyper-V machine `Synclone-Test` from the PC that hosts it (DECISIONS.md D-054). Windows PowerShell 5.1, an ordinary window, by a member of **Hyper-V Administrators**:

```powershell
# a build made on this PC from a branch (not signed), on one-folder drives
powershell -ExecutionPolicy Bypass -File scripts\retest\vm-run.ps1 -Snapshot "<snapshot>" -Installer target\release\bundle\nsis\Synclone_0.1.0-alpha.1_x64-setup.exe

# a signed installer from a Windows release run, on whole clouds and then on one-folder drives
powershell -ExecutionPolicy Bypass -File scripts\retest\vm-run.ps1 -Snapshot "<snapshot>" -Installer C:\Users\<you>\Downloads\Synclone-0.1.0-alpha.1-windows-x64-setup.exe -Mode Both
```

What it does, in order: restores the snapshot; waits for tester's desktop; copies in the installer and this folder; installs silently; connects the test drives from the sign-ins the machine already has (no browser); runs `installer-check.ps1`, `retest.ps1` and `desktop-checks.ps1` on tester's desktop; copies every report folder to `target\vm-runs\<time>`; prints the summary (also `summary.txt` there; `run.txt` is everything it printed). Exit code 0 only if nothing failed.

Options: `-Mode Folder` (default), `WholeCloud` or `Both`; `-Only <checks>` (passed to `retest.ps1`); `-AlsoUninstall` (passed to `installer-check.ps1`); `-SkipInstallerCheck`, `-SkipRetest`, `-SkipDesktopChecks`; `-TimeoutScale <n>`; `-SaveSnapshot "<name>"` (takes a snapshot after a run that did not stop early). Without `-Snapshot` the machine is used as it is; without `-Installer` what is installed is tested.

How it gets onto the desktop: the snapshots are taken while tester is signed in, so a restored snapshot comes back with the desktop there. Each step is then started as a scheduled task that runs "only when the user is logged on", which Windows starts in that signed-in session with a standard user's rights and without a password. Nothing is set to sign in automatically and no password is stored in the machine.

It needs the tester account's credential at `%USERPROFILE%\.synclone-vm-tester.xml` on the host (made once with `Get-Credential | Export-Clixml`, readable only by the Windows account that made it). The scripts never print it. Nothing is read from or copied out of the machine's own files.

To build an installer from a branch on the host (about ten minutes; it is not signed, and the runner tells the installer check so):

```powershell
python scripts\third-party-licenses.py
cd crates\synclone-app
$env:GITHUB_SHA = git rev-parse HEAD
cargo tauri build --ci --config tauri.release.conf.json
```

## Refreshing the snapshots

A snapshot holds the machine as it was: Windows, Edge's signed-in websites, Synclone and its sign-ins to the clouds. Take a new one when:

- **A cloud sign-in has expired** (the runner's "Connect the test drives" step says a drive could not be connected, or the kit's check 0 fails for one cloud). Google's sign-in for a test app lasts 7 days without use; Microsoft's 90 days; a Drime token until it is revoked.
- **Windows wants updates**, or the snapshot is months old.

By hand, in the machine's window (Hyper-V Manager, Connect), signed in as tester:

1. Restore the newest snapshot that still works and start from there.
2. For an expired cloud: tray, the drive, **Disconnect** with "sign out" ticked; then **Add cloud storage**, the same cloud, and sign in in the browser. Passwords and codes are typed by a person; the scripts never see them. Choose the whole cloud and keep the suggested name.
3. Open Edge and check that the three websites (drive.google.com, onedrive.com, app.drime.cloud) still open signed in; sign in again where they do not.
4. Leave tester **signed in, at the desktop, with no window open**. Do not shut the machine down and do not lock it.
5. On the host: `Checkpoint-VM -Name Synclone-Test -SnapshotName "<what it holds, and the date>"`. Use that name with `-Snapshot` from then on. Old snapshots are never deleted by the scripts.

A new cloud account for testing needs, once: `vm-run.ps1 -MarkThrowawayAccounts` (it writes the mark and makes `_synclone-test`).

**The record of the test accounts** (`%USERPROFILE%\.synclone-vm-test-accounts.json` on the host, beside the tester's credential; never in the repository) lists, per service, the SHA-256 of the test account's email address (never the address) and the snapshots that hold only test accounts. `vm-run.ps1 -Snapshot "<name>" -RecordTestAccounts` adds that snapshot and the signed-in accounts; use it only on a snapshot where nothing but the test accounts was ever signed in. It refuses, and writes nothing, when a service already has a different account recorded. Snapshots where a real account was ever signed in are never added, so the kit empties no trash there.

