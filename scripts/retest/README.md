# Retest kit

Does the file work of a retest round in the test account, checks the results and writes one report (DECISIONS.md D-049). The steps for the owner are in `HUMAN_TODO.md` item 6; what a script cannot do is on one page, `docs/RETEST_MANUAL.md` (`MANUAL-CHECKS.md` in the downloaded kit).

| File | What it is |
| --- | --- |
| `retest.ps1` | The retest: checks 1 to 9 on the test drives (8d renames each test drive's folder and back). Also `-PrepareManual` and `-RemoveManual` for the manual page's files, and `-Local` to prove the kit without any cloud account. |
| `installer-check.ps1` | The installer paths that need no administrator: the new build over the running copy; with `-AlsoUninstall`, uninstalled keeping settings and installed again. |
| `installer-gui.ps1` (in `scripts/`) | Presses the installer's and the uninstaller's buttons; shared with the release workflow's installer test. |

The **Windows release** workflow packs these as the artifact `synclone-retest-kit`, next to the installer. It is a workflow artifact only, never a release asset.

## In the test account

Windows PowerShell 5.1, standard user, Synclone installed and running, the test drives connected by hand, each on a cloud folder named `_synclone-test`.

```powershell
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\retest.ps1
```

Options: `-Drives <name>,<name>` (default: every connected drive on a `_synclone-test` folder), `-LargeFileMB <n>` (a timed upload, off by default), `-KeepRunFolder`, `-DrimeWaitMinutes <n>` (default 4), `-TimeoutScale 2` on a slow connection.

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

Check 8c disconnects each test drive and connects it again, which is the whole drive by nature; it does so only for drives on a `_synclone-test` folder. Check 8d renames each test drive's folder in the Synclone folder to `<name> renamed`, which renames the drive, and renames it back; the cloud is not touched. If the run stops in between, the kit renames it back at the end, or says in the report's notes which folder to rename by hand.

## Proving the kit (`-Local`)

```powershell
cargo build -p synclone-cli
powershell -ExecutionPolicy Bypass -File scripts\retest\retest.ps1 -Local -ServiceExe target\debug\synclonectl.exe
```

Starts a developer build of the service in `target\tmp\retest-local-<pid>` with its own settings folder, pipe, Synclone folder and a temporary rclone config holding two drives backed by rclone's local backend, then runs the same checks. No cloud account, no real Synclone folder and no real rclone settings are used. CI runs this on Windows on every push (`ci.yml`), and the release workflow runs it against the installed build (`-InstalledCopy`, CI only).

What the local backend cannot show is reported as SKIP, never PASS: check 6a (Drime moving a file's time by itself).
