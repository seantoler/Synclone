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

## 4. Leftovers of agent test runs (nothing to remove now)

You removed the seven orphaned test registrations on 5 Dec (`test-19736-0`, `test-19736-1`, `test-41960-2`, `test-41960-3`, `test-42828-1`, `test-42828-3`, `test-gone13812`). After the 5 Dec session's test runs (the whole layer 3 suite several times, including tests that failed on purpose), the only Synclone registration on this PC is the trial account's `Synclone!S-1-5-21-...-1003!default`, which the agent does not touch. Tests unregister when they end, also when they fail, and each run sweeps what an earlier crashed run left.

One case still leaves a record, by design: `a_deleted_folder_leaves_an_orphan_record_and_registering_again_works` deletes a registered folder on purpose and then registers and unregisters the same account again, which removes the record. `test-gone13812` most likely came from a run of that test that stopped between the two steps (the agent did not see it happen); the test now puts the folder back and registers it again when it stops there, so that its record can be removed without an administrator. If a `test-*` entry ever shows up again, check and remove it in an **administrator** PowerShell:

```powershell
Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager' |
  Where-Object { $_.PSChildName -like 'Synclone!*!test-*' } |
  Remove-Item -Recurse
```

Only keys whose account starts with `test-` are touched; the real app uses the account `default`.

`test-20108-probe` (7 Dec, removed by you): it came from `a_leftover_probe_registration_is_swept`, which registered a second account and removed it only in its last lines; two other tests did the same. All three now remove it however they end, and a test checks that every test registering its own account does (D-047). After this session's runs the registry holds no `Synclone!*` entry under your account.

One thing the agent changed in **your** Explorer on 7 Dec, to measure the preview pane: it switched the pane on and off again with Alt+P in a test window. The pane is off as before, but Windows now stores that choice (`HKCU\...\Explorer\Modules\GlobalSettings\DetailsContainer`), where before there was no stored value. Nothing to do unless your preview or details pane behaves differently from what you expect.

Still yours to delete, if they exist (the agent may not delete outside temp folders and the repository):
- `C:\Users\talle\Synclone-trial` (the old trial script's folder);
- `Read me - Synclone was removed.txt` in the repository root (from 4 Dec, D-044). The repository is now at `C:\Users\talle\dev\Synclone`, so it no longer shares a path with Synclone's default folder (`%USERPROFILE%\Synclone`);
- three dead entries in **your** account's Explorer Home, under Recent (`p1.jpg`, `p2.jpg`, `note.txt`, pointing into `target\tmp`): the agent put test files there on 5 Dec to try to reproduce F3. Right-click, **Remove from Recent**. No test does this; it was a one-off experiment.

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

## 6. Rebuild 0.1.0-alpha.1 and retest (the 7 Dec retest fixes, D-047), then publish

Nothing has been published, so the version stays 0.1.0-alpha.1. **Do not push a tag yet.** The agent does not merge: merging the `drime-content-signal` pull request (D-048) is your yes.

**First: revoke the Drime API token you made for the agent** (Drime's website, your account's settings, API tokens) and delete `C:\Users\talle\.synclone-drime-test-token.txt`. It covers your whole account and is no longer needed. The scratch folder `claude-api-probe` is in Drime's trash (the agent did not empty it); delete it from there when you like.

1. After merging the pull request: **Actions**, then **Windows release**, then **Run workflow** on `main`. Its summary must say "Built with Synclone's Google client." and "Signed with Artifact Signing." Download the installer from the run's artifacts.
2. In the trial account test_user_01, install the new build over the one that is there. Synclone starts with the same folder, drives and Settings. (The database gains two columns on first start; nothing to do.)
3. Then in this order (`docs/MANUAL_CHECKLIST.md` has each recipe; the reasons are in D-047):
   1. **T1**, checklist 44, on Drime: edit a synced text file in the **website's own editor**, keeping its length (one letter to a capital), and save. Within a minute with the folder open, or after **Sync now**, the file on the PC has the new text, with one "Downloaded" line. Then **the pending-local-edit case**: Pause; edit the file here in Notepad and save; edit it again in the website's editor (same length); Resume. The website's text keeps the name, yours is in a conflict copy, the website shows its own version (not yours), Conflicts (1). Do this once with your local edit the same length and once longer.
   2. **N4** again, checklist 41: upload a picture of a few MB to Drime, wait five minutes, rename it. **No "Downloaded" line**, Modified unchanged, the outlined check returns. With D-048 nothing is read back any more: the service's log says "the service says its content is the same" when Drime moves the file's time, and there is no line "its content was compared with what was synced" for a file uploaded or downloaded by this build. (For files synced by an earlier build, Synclone asks Drime once per file for the name of its content, at the first check of their folder; if a file's time had already moved before that, it is read back once.) Tell the agent if you see "did not say which content a file holds" in the log: Drime's API did not answer, and Synclone compared content instead.
   3. **T4**, checklist 45, with the Explorer Home recipe first (38: three times, no download), then: right-click a **cloud-only** file, **Show more options**, **Send to**, **Compressed (zipped) folder**: a zip appears, no error, the file now has the outlined check, and its "Downloaded" entry says "for the file selected in a File Explorer window". Also Windows 11's own **Compress to**, **ZIP file** on a cloud-only file. Then Home once more: still no download.
   4. **Short regression**: a conflict on Drime and on OneDrive (pause, edit here, edit there with a different size, resume); six quick renames; rename during an upload; Free up space on a new file, then open it.
   5. **T5**, checklist 46: with a folder open in Explorer, delete a file on OneDrive's website, wait for it to go, restore it on the website: it **appears in the open window by itself** within a minute. The same with a new file uploaded on the website.
   6. **T2 and T3**, checklist 47: three items in the Trash. Press "Empty trash and delete from cloud", and with the question open tick one item and press "Restore selected": the question closes, "Restored." shows, two items left. Tick one, **Delete selected from the cloud**: "Delete 1 item (size) from the cloud?", confirm: only that one is gone from the website, the other is still in the Trash. Open the Trash from the tray again: no old question, no old note. Recent activity says "Synclone's Trash" and "the Windows Recycle Bin", nothing else.
   7. **The installer paths**, checklist 43: over a running copy; uninstall with the box ticked; the all-users uninstall from the administrator's account while the trial account's Synclone is running.
   8. **Not tested on the 7 Dec build**, still owed: the two-account case (account A has its own copy, a copy for everyone is installed as well; each uninstalls without touching the other's Synclone folder); a file of several GB (upload, Free up space, open; on Drime: check that the log shows no read-back after the upload, checklist 48); start at sign-in.
4. Confirmed on 7 Dec and not expected to need a second look, unless something seems off: conflicts with a different-size cloud edit, N4, F3, double-click, drag to the Desktop, Open with, copy, website delete, Restore selected, Empty trash logged per file, Disconnect and reconnect, drive names on activity lines, the uninstall wording, the all-users uninstall with Synclone running, no browser warning.
5. If all is well: create and push the tag from an up-to-date `main` (`git checkout main; git pull; git tag v0.1.0-alpha.1; git push origin v0.1.0-alpha.1`). Wait for **Windows release** (15 to 25 minutes): it creates a **draft** pre-release.
6. If something is wrong: tell the agent, with item 7's logs.
7. Read the draft's release notes (from `.github/release-notes.md`), keep **"Set as a pre-release"** ticked, then **Publish release**. Reply on issue #5 yourself.
8. Remember the Google limit: until Google verifies the app (item 1), at most 100 people in total can sign in to Google Drive with Synclone's client.

Not verified by the agent, so worth a look while you are there:
- **Everything about the real Drime.** There is no Drime test account on the development PC. T1's cause is read from your database (conf-d.txt: the same ID and size, a new time) and the fix is tested against a stand-in that edits in place that way. Whether Drime's editor always keeps the ID, and what the read-back costs on your connection, only your test shows.
- **Send to inside the real Explorer.** The agent could not drive Explorer's Send to menu; it drove the same zip target in PowerShell (it reads the file with a plain, non-explicit request) and tested the rule with a real Explorer window, a real selection and a stand-in program named explorer.exe.
- **What a selection now allows.** A cloud-only file that is selected in its folder's window downloads if Explorer itself reads it. Measured: selecting a file, large icons, and the preview pane read nothing. If you ever see a file download just from being clicked once, that is this rule; tell the agent what was open (preview pane, details pane, a shell extension).
- Properties, Details tab; Send to Mail recipient, Bluetooth, Documents; reopening the Trash window from the tray while it is open.

Could be done with a Drime test account, if you want the read-back gone: Drime's own API (not rclone) has a version list per file and a `file_hash`. If one of them changes on a website edit and not on a restamp, Synclone could ask it and read nothing. The agent needs an account to see what they really return: a second Drime account with an API token in `%USERPROFILE%\.synclone-live-test\rclone.conf` (HUMAN_TODO 3 has the token steps).

## 7. If the retest goes wrong: hand the agent the trial account's logs

The agent cannot read another Windows account's files. In the **trial** account, in PowerShell (not as administrator):

```powershell
$dest = "$env:PUBLIC\synclone-trial-logs"
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item "$env:LOCALAPPDATA\Synclone\logs\*" $dest -Recurse -Force
Copy-Item "$env:LOCALAPPDATA\Synclone\state.db*" $dest -Force
Copy-Item "$env:TEMP\Synclone uninstall.log" $dest -ErrorAction SilentlyContinue
```

Then, in **your** account, move `C:\Users\Public\synclone-trial-logs` to `C:\Users\talle\dev\Synclone\target\trial-logs-<date>` (for example `trial-logs-2026-12-06`) (inside the repo's `target` folder, which git ignores) and tell the agent. The logs and the database hold file names and paths but no passwords or tokens; they never leave your PC. Delete `C:\Users\Public\synclone-trial-logs` afterwards.

## 8. Code signing with Microsoft Artifact Signing (after your identity validation is approved)

The release workflow already signs when these are set up (D-039); until then it builds unsigned and says so. It signs `Synclone.exe`, `rclone.exe`, the uninstaller and the installer, timestamped by Microsoft. GitHub signs in to Azure with OIDC (a federated credential), so there is **no client secret** to create or store. Do these in order.

**In the Azure portal**

1. **Artifact Signing account** (you have started this): once identity validation for the individual is **Completed**, open the account. Write down:
   - its **name** (for example `synclone-signing`);
   - its **Account URI** on the Overview page (the endpoint for its region, for example `https://eus.codesigning.azure.net/`).
2. **Certificate profile:** in the account, **Objects**, then **Certificate profiles**, then **Create**, then **Public Trust**. Choose the completed identity validation and give it a name (for example `synclone-public`). Write the name down.
3. **App registration** (what GitHub signs in as): **Microsoft Entra ID**, then **App registrations**, then **New registration**. Name it `synclone-github-signing`, choose "Accounts in this organizational directory only" and leave the redirect URI empty, then **Register**. On its Overview page write down the **Application (client) ID** and the **Directory (tenant) ID**. Do not create a client secret.
4. **Federated credential:** in that app registration, **Certificates & secrets**, then **Federated credentials**, then **Add credential**.
   - Scenario: **GitHub Actions deploying Azure resources**.
   - Organization `seantoler`, repository `Synclone`.
   - Entity type: **Environment**, name `release` (exactly; the workflow runs signing in that environment).
   - Credential name: `github-release`. **Add**. The subject must use GitHub's ID format, with the numeric owner and repository IDs: `repo:seantoler@24786854/Synclone@1474765023:environment:release`. The older form `repo:seantoler/Synclone:environment:release` does not match the token GitHub sends for this repository, and the Azure sign-in fails.
5. **Signing permission:** open the Artifact Signing account again, then **Access control (IAM)**, then **Add**, then **Add role assignment**.
   - Role: **Artifact Signing Certificate Profile Signer** (older portals call it "Trusted Signing Certificate Profile Signer").
   - **Members**: "User, group, or service principal", then **Select members**, then search for `synclone-github-signing`. **Review + assign**.
6. **Subscription ID:** **Subscriptions**, then the subscription the Artifact Signing account is in. Write down its **Subscription ID**.

**In GitHub** (https://github.com/seantoler/Synclone/settings)

7. **Environments**, then **New environment**, named `release`. Recommended: under **Deployment branches and tags**, choose "Selected branches and tags" and add the branch `main` and the tag pattern `v*`, so only those can sign.
8. **Secrets and variables**, then **Actions**, then the **Variables** tab (not Secrets). Add each with **New repository variable**:
   - `AZURE_CLIENT_ID`: the Application (client) ID from step 3;
   - `AZURE_TENANT_ID`: the Directory (tenant) ID from step 3;
   - `AZURE_SUBSCRIPTION_ID`: from step 6;
   - `ARTIFACT_SIGNING_ENDPOINT`: the Account URI from step 1;
   - `ARTIFACT_SIGNING_PROFILE`: the certificate profile name from step 2;
   - `ARTIFACT_SIGNING_ACCOUNT`: the account name from step 1. Add it **last**: it switches signing on.
9. **Check:** **Actions**, then **Windows release**, then **Run workflow** on `main`. The run's summary says "Signed with Artifact Signing." Download the installer, then in PowerShell: `Get-AuthenticodeSignature .\Synclone-0.1.0-alpha.1-windows-x64-setup.exe | Format-List Status, SignerCertificate, TimeStamperCertificate`. Status must be `Valid`, with your name and a timestamp. If the signing step fails with 403, the role in step 5 is missing, or the endpoint in step 8 is for another region.

Pull requests never sign: they run in a separate environment, `pull-request`, which GitHub creates by itself the first time; leave it without settings.

## 9. If a browser blocks the installer download (6 Dec retest R1, D-046)

Vivaldi (Chrome's Safe Browsing) blocked the zip from the Actions run. The agent found no change in the installer that explains it; a file nobody has downloaded before, inside a zip, is judged by reputation. Nothing here is urgent before the release; items 1 and 2 are enough to carry on testing.

1. To get the file now: in the browser's downloads list, open the blocked entry's menu and choose **Keep** (Vivaldi and Chrome: "Keep dangerous file" or "Download anyway", depending on the warning). Or download it with another browser, or with the GitHub CLI: `gh run download <run id> -R seantoler/Synclone` in PowerShell, which no browser checks.
2. Check what you got before running it: right-click the `-setup.exe`, **Properties**, **Digital Signatures**: the signer is yours, with a timestamp. `Get-FileHash` on it matches the `.sha256` next to it in the artifact.
3. Note exactly what the browser said ("dangerous", "not commonly downloaded", "may be dangerous") and tell the agent: the first means some scanner objects to the content, the second only that the file is new.
4. Optional, and your decision because it sends the installer to a third party: upload the `-setup.exe` to <https://www.virustotal.com> and note which engines flag it, if any. One or two little-known engines on a new installer is usual; a well-known one is worth a report to that vendor.
5. Report the false positive to Google. The form the agent knows of is <https://safebrowsing.google.com/safebrowsing/report_error/>, which is for a web address; give the address of the Releases page once there is one. The agent could not confirm a separate form for a single file: in Chrome itself, the blocked download's menu may offer to send the file to Google for a scan, which serves the same purpose.
6. For Windows' own warning (SmartScreen, Defender), the place is <https://www.microsoft.com/en-us/wdsi/filesubmission>: "Software developer", then the file, then "Incorrectly detected".
7. After the first published release, download the `.exe` from the Releases page with Vivaldi once and note what it says: a signed program under its own name is likely to be treated better than the zip from Actions, but a new file may still be called "not commonly downloaded" until more people have fetched it.
