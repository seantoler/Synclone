# Retest kit

Does the file work of a retest round in the test account, checks the results and writes one report (DECISIONS.md D-049). The steps for the owner are in `HUMAN_TODO.md` item 6; what a script cannot do is on one page, `docs/RETEST_MANUAL.md` (`MANUAL-CHECKS.md` in the downloaded kit).

| File | What it is |
| --- | --- |
| `retest.ps1` | The retest: checks 1 to 9 on the test drives. Also `-PrepareManual` and `-RemoveManual` for the manual page's files, and `-Local` to prove the kit without any cloud account. |
| `installer-check.ps1` | The installer paths that need no administrator: the new build over the running copy; with `-AlsoUninstall`, uninstalled keeping settings and installed again. |
| `installer-gui.ps1` (in `scripts/`) | Presses the installer's and the uninstaller's buttons; shared with the release workflow's installer test. |

The **Windows release** workflow packs these as the artifact `synclone-retest-kit`, next to the installer. It is a workflow artifact only, never a release asset.

## In the test account

Windows PowerShell 5.1, standard user, Synclone installed and running, the test drives connected by hand, each on a cloud folder named `_synclone-test`.

```powershell
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\retest.ps1
```

Options: `-Drives <name>,<name>` (default: every connected drive on a `_synclone-test` folder), `-LargeFileMB <n>` (a timed upload, off by default), `-KeepRunFolder`, `-DrimeWaitMinutes <n>` (default 4), `-TimeoutScale 2` on a slow connection.

Output: `C:\Users\Public\synclone-retest-<time>\report.txt` (paste it into the chat) and `logs.zip` (logs and database copies, taken before any cleanup). Exit code 0 only if every check passed.

## What it touches

- **Files:** only inside `_retest-<time>` in each test drive's folder (`_retest-manual` for `-PrepareManual`). Every path goes through one function that refuses anything outside that folder. A drive whose cloud folder is not `_synclone-test` is refused.
- **Synclone:** through the service's own interface, the one the tray and the windows use, with a fixed list of calls: reading (status, drives, settings, activity, steps waiting, Trash, conflicts) and the actions a person has in the tray (Refresh, Pause, Resume, Disconnect, connect again, Restore selected, Delete selected). Delete selected is only ever sent with the IDs of the run's own Trash entries; the whole Trash is never emptied. Disconnect is never sent with "forget" or "sign out".
- **The cloud:** with the `rclone.exe` Synclone ships and the account's existing sign-ins, only inside the run's folder: listing, and the cloud edit, cloud replacement and cloud delete some checks need. The sign-ins are never read, printed or copied; command lines and outputs in the report pass through a filter for tokens.
- **Windows Recycle Bin:** files Synclone put there because the run deleted them in the cloud are removed again, matched by their original path inside the run's folder. Nothing else in the Recycle Bin is touched.
- **Cleanup:** at the end the run's folder is deleted in the cloud and here, and its own Trash entries are removed. What cannot be removed is listed in the report.

Check 8c disconnects each test drive and connects it again, which is the whole drive by nature; it does so only for drives on a `_synclone-test` folder.

## Proving the kit (`-Local`)

```powershell
cargo build -p synclone-cli
powershell -ExecutionPolicy Bypass -File scripts\retest\retest.ps1 -Local -ServiceExe target\debug\synclonectl.exe
```

Starts a developer build of the service in `target\tmp\retest-local-<pid>` with its own settings folder, pipe, Synclone folder and a temporary rclone config holding two drives backed by rclone's local backend, then runs the same checks. No cloud account, no real Synclone folder and no real rclone settings are used. CI runs this on Windows on every push (`ci.yml`), and the release workflow runs it against the installed build (`-InstalledCopy`, CI only).

What the local backend cannot show is reported as SKIP, never PASS: check 6a (Drime moving a file's time by itself).
