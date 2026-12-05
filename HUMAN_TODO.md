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

## 6. Rebuild 0.1.0-alpha.1 and retest (the 5 Dec retest fixes, D-045), then publish

Nothing has been published, so the version stays 0.1.0-alpha.1. **Do not push a tag yet.** The agent does not merge: merging the `dec5-retest-fixes` pull request is your yes.

1. After merging the pull request: **Actions**, then **Windows release**, then **Run workflow** on `main`. Its summary must say "Built with Synclone's Google client." and "Signed with Artifact Signing." The step "Install, upgrade and uninstall" now also presses the buttons of the real installer and uninstaller windows. Download the installer from the run's artifacts.
2. In the trial account test_user_01, **install the new build over run #31** (do not uninstall first; run #31's uninstaller cannot open, F11). Expect: Welcome, Next, installing, Finish, and nothing else: no "Already Installed" page, no "Unable to uninstall!", no question about who or where (F1; checklist 37). Synclone starts with `D:\Synclone`, both drives and the same Settings. Then Settings, then Apps, then Installed apps, then Synclone, then Uninstall: **the window opens**; press Cancel (F11; checklist 36).
3. The three that blocked, first (`docs/MANUAL_CHECKLIST.md` has the details; the reasons are in D-045):
   1. **F9**, checklist 34: New, Text Document, type, save, wait for the upload, Free up space, open: your text, a "Downloaded" line, no "Uploaded" line after it. On Drime and on OneDrive; also a picture of a few MB and an empty file. Also copy a cloud-only empty file out of Drime to the Desktop: no "Uploaded" line follows.
   2. **F6**, checklist 35: rename and delete right after New, five times: no red line, no "Attention needed".
   3. **F11**, checklist 36: uninstall with the box unticked, install again (everything comes back); uninstall with the box ticked (settings gone, files in `D:\Synclone` kept).
4. Then the rest:
   1. **F3**, checklist 38: Explorer's Home with freed pictures under Recent. This one the agent could **not** reproduce on the development PC, so it is not known to be fixed. If a picture downloads by itself, send `daemon.log` (item 7): it now says how Explorer asked.
   2. **F1 and F12**, checklist 37: with nothing installed, "Who should Synclone be installed for?" starts on **Just for me**.
   3. **F4**, checklist 39; **F10, F7, F8**, checklist 40.
5. Paths nobody has tested by hand yet:
   1. install for **Anyone who uses this computer** in one account, use Synclone in another, uninstall from the standard account (one administrator prompt, then the window) and, another time, from the administrator's account (checklist 30 and 36);
   2. the two-account case: account A has its own copy (**Just for me**) and a copy for everyone is installed as well; each uninstalls without touching the other's Synclone folder;
   3. with a copy for everyone installed, run the installer from a standard account: one administrator prompt at the start, then the one-step upgrade; refuse the prompt once: a message, and nothing changed.
6. What worked on 5 Dec and must still work (regression list): pause and conflict (checklist 27 and 10); delete and restore on the website (24); Empty trash asks first and says what it does; Disconnect and connect again keeps the drive's folder; the Synclone folder on a removable drive (unplug, plug in again); and from 4 Dec: one sign-in tab that names Synclone, the wizard in front after sign-in, the folder step first on a first run, one cloud file after a quick rename (33).
7. If all is well: create and push the tag from an up-to-date `main` (`git checkout main; git pull; git tag v0.1.0-alpha.1; git push origin v0.1.0-alpha.1`). Wait for **Windows release** (15 to 25 minutes): it creates a **draft** pre-release.
8. If something is wrong: tell the agent, with item 7's logs.
9. Read the draft's release notes (from `.github/release-notes.md`), keep **"Set as a pre-release"** ticked, then **Publish release**. Reply on issue #5 yourself.
10. Remember the Google limit: until Google verifies the app (item 1), at most 100 people in total can sign in to Google Drive with Synclone's client.

Not verified by the agent, so worth a look while you are there:
- Uploads on **Drime** after an edit that keeps the file's size (change one letter, save): the website shows the new text. rclone used to skip such an upload on services that keep no modification time; Synclone now always sends the file. Checked against real rclone with a local folder only (no Drime test account on the development PC).
- The administrator prompts (UAC) of item 5: CI runs as administrator and never meets one.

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
