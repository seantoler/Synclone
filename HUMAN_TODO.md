# Things that need a human

Each item has exact steps. Items are removed once done.

## 1. Get Synclone's Google OAuth client verified (before public release)

The client exists, is published, and is wired into builds through `SYNCLONE_GOOGLE_CLIENT_ID` / `SYNCLONE_GOOGLE_CLIENT_SECRET` (D-030). Until Google verifies it, sign-in shows "Google hasn't verified this app" (Advanced, then "Go to Synclone (unsafe)"), and the restricted Drive scope caps the app at 100 users in total.

1. In the Google Cloud console, OAuth consent screen: add the home page and privacy policy URLs (the GitHub Pages site in `docs/`), an app logo and a support email.
2. Submit the app for verification. The Drive scope is restricted, so expect a security assessment; this can take weeks.
3. The release workflow now exists: see item 5 for the two repository secrets.

## 3. Sign in to the three priority services once (Phase 5 exit, needs a browser and your accounts)

Run the real app against your real accounts. This uses your normal rclone config (`%APPDATA%\rclone\rclone.conf`), as the plan intends (§2.5), and creates `%USERPROFILE%\Synclone`.

1. `cargo build -p synclone-app`, then start `target\debug\Synclone.exe`. The tray icon appears, and the "Add cloud storage" window opens if no drive is connected yet. Existing rclone remotes appear as drives automatically.
2. **Google Drive:** wizard, then Google Drive, then "Sign in with your browser". Approve in the browser, keep the name, then Finish. The folder opens in Explorer; browse it, and open one file.
3. **OneDrive:** the same steps. If you have a work or school account, try it too (D-019).
4. **Drime:** in the Drime web control panel, create an API access token. Wizard, then Drime, paste the token, then Connect, then Finish.
5. Go through `docs/MANUAL_CHECKLIST.md` items 6–13 with one of these drives, preferably on a test folder.
6. Tell the agent what worked and what did not (screenshots welcome). Remove a drive afterwards with its tray submenu, then Disconnect…; that never deletes anything in the cloud.

## 4. Remove leftovers of agent test runs

A test written during the Phase 5 session wrote its log to the real app-data folder before it was fixed. `%LOCALAPPDATA%\Synclone` was created then (2026-11-27 16:40) and holds only `logs\daemon.log` (159 bytes). The agent may not delete outside temp folders and the repo, so please delete `%LOCALAPPDATA%\Synclone` yourself. It is recreated properly the first time you run the app.

Two layer 3 test runs left stale sync-root registry keys behind. WinRT no longer knows them ("Element not found") and their folders are gone. If Explorer shows a dead "Synclone test ..." entry in its navigation pane, remove them in an **administrator** PowerShell:

```powershell
Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager' |
  Where-Object { $_.PSChildName -like 'Synclone!*!test-*' } |
  Remove-Item -Recurse
```

Only keys whose account starts with `test-` are touched; the real app uses the account `default`.

## 5. Give the release workflow Synclone's Google client (before the first release build)

The release workflow (`.github/workflows/release.yml`) reads the Google OAuth client from two repository secrets. Without them it still builds, but that installer shows Google Drive as "not available in this copy" (D-036). The values are the same two you already set on your PC as `SYNCLONE_GOOGLE_CLIENT_ID` and `SYNCLONE_GOOGLE_CLIENT_SECRET`.

1. Open https://github.com/seantoler/Synclone/settings/secrets/actions (repository **Settings**, then **Secrets and variables**, then **Actions**).
2. **New repository secret**. Name: `SYNCLONE_GOOGLE_CLIENT_ID`. Secret: the client ID (ends in `.apps.googleusercontent.com`). **Add secret**.
3. **New repository secret** again. Name: `SYNCLONE_GOOGLE_CLIENT_SECRET`. Secret: the client secret (starts with `GOCSPX-`). **Add secret**.
4. To copy them from your PC without showing them on screen, run each line in PowerShell; it puts the value on the clipboard:
   `[Environment]::GetEnvironmentVariable('SYNCLONE_GOOGLE_CLIENT_ID','User') | Set-Clipboard`
   `[Environment]::GetEnvironmentVariable('SYNCLONE_GOOGLE_CLIENT_SECRET','User') | Set-Clipboard`
   (If you set them for the machine rather than your user, use `'Machine'`.)
5. Check: **Actions**, then **Windows release**, then **Run workflow** on `main`. The run's summary says "Built with Synclone's Google client." (and not the warning). Its artifact is a test installer you can ignore.

## 6. Rebuild 0.1.0-alpha.1 and retest (the trial fixes, D-037), then publish

The first trial build was not published, so the version stays 0.1.0-alpha.1. **Do not push a tag yet.**

1. **Actions**, then **Windows release**, then **Run workflow** on `main`. Its summary must say "Built with Synclone's Google client." Download the installer from the run's artifacts.
2. In the trial Windows account: uninstall the old copy first (Settings, then Apps, then Synclone, then Uninstall). Then install the new one.
3. Retest, in this order (the reasons are in D-037):
   1. no console window at any time, also after signing out and in (checklist item 18);
   2. a OneDrive drive limited to `_synclone-test`: Disconnect, then Connect again, twice; it must stay that folder (item 17);
   3. upload a few photos and an audio file to Drime and to OneDrive: green checks on files and folders, no sync arrows left; "Free up space" on the folder works (items 6 and 8);
   4. on Drime, move files back and forth between the two clouds a few times: no conflicts, no reappearing copies, Free up space still works (item 19);
   5. a real conflict (checklist item 10, rewritten), then delete the conflict copy: it stays gone;
   6. drag and drop: onto an unopened cloud folder, between the two clouds, and out to the desktop (item 19);
   7. delete a file in the website and restore it there, three times, with the folder open: it reappears each time within about 30 s, as a cloud-only file;
   8. Trash window: one press of "Empty trash…" shows the question in view (checklist item 9);
   9. click "Attention needed" when it shows (item 21); Disconnect with downloaded files, edit one, reconnect (item 11); settings save without a button; the wizard comes back after the browser sign-in, and the folder does not open by itself.
4. If all is well: create and push the tag from an up-to-date `main` (`git checkout main; git pull; git tag v0.1.0-alpha.1; git push origin v0.1.0-alpha.1`). Wait for **Windows release** (15–25 minutes): it creates a **draft** pre-release.
5. If something is wrong: tell the agent, with item 7's logs.
6. Read the draft's release notes (from `.github/release-notes.md`), keep **"Set as a pre-release"** ticked, then **Publish release**. Reply on issue #5 yourself.
7. Remember the Google limit: until Google verifies the app (item 1), at most 100 people in total can sign in to Google Drive with Synclone's client.

## 7. If the retest goes wrong: hand the agent the trial account's logs

The agent cannot read another Windows account's files. In the **trial** account, in PowerShell (not as administrator):

```powershell
$dest = "$env:PUBLIC\synclone-trial-logs"
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item "$env:LOCALAPPDATA\Synclone\logs\*" $dest -Recurse -Force
Copy-Item "$env:LOCALAPPDATA\Synclone\state.db*" $dest -Force
Copy-Item "$env:TEMP\Synclone uninstall.log" $dest -ErrorAction SilentlyContinue
```

Then, in **your** account, move `C:\Users\Public\synclone-trial-logs` to `C:\Users\talle\Synclone\target\trial-logs` (inside the repo's `target` folder, which git ignores) and tell the agent. The logs and the database hold file names and paths but no passwords or tokens; they never leave your PC. Delete `C:\Users\Public\synclone-trial-logs` afterwards.
