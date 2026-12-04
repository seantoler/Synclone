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

Only keys whose account starts with `test-` are touched; the real app uses the account `default`. On 2026-12-04 six were left on this PC (`test-19736-0`, `test-19736-1`, `test-42828-1`, `test-42828-3`; then `test-41960-2` and `test-41960-3`): the daemon's service tests deleted their folder before unregistering (fixed), which leaves records Windows no longer lists, which only an administrator can delete. The test sweep now removes them when tests run as administrator (CI does).

Also left on this PC by the 4 Dec work (D-044), to delete yourself:
- `C:\Users\talle\Synclone-trial` (the trial script's folder) and `C:\Users\talle\Synclone\target\tmp\exitprobe`;
- `Read me - Synclone was removed.txt` in the repository root: the old uninstall code, run by hand as administrator, took the repository for a Synclone folder (it is at `%USERPROFILE%\Synclone`, Synclone's default folder). It also removed the empty `.git\refs\tags`; nothing else was lost. The new code only touches registered folders, but consider moving the repository elsewhere (for example `C:\src\Synclone`), so a Synclone install on this PC never shares a path with it.
- In the trial account test_user_01: the stale registration `Synclone!S-1-5-21-...-1003!default` from the retest. Installing this build there releases it on the first run (finding 3). Or, signed in as test_user_01, in Windows PowerShell 5.1: `[Windows.Storage.Provider.StorageProviderSyncRootManager,Windows.Storage.Provider,ContentType=WindowsRuntime]::Unregister('Synclone!S-1-5-21-3051942367-504229228-1428283970-1003!default')`.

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

## 6. Rebuild 0.1.0-alpha.1 and retest (the 4 Dec retest fixes, D-044), then publish

Nothing has been published, so the version stays 0.1.0-alpha.1. **Do not push a tag yet.**

1. After merging the `dec4-retest-fixes` pull request: **Actions**, then **Windows release**, then **Run workflow** on `main`. Its summary must say "Built with Synclone's Google client." If item 8 is done it also says "Signed with Artifact Signing."; until then it warns that the build is unsigned. Download the installer from the run's artifacts.
2. In the trial account test_user_01, **first install the new build over the one already there** (do not uninstall first): Synclone keeps the same folder, drives and Settings, and the stale registration from the last round goes (findings 1, 3, 4; checklist 28).
3. Then retest, in this order (`docs/MANUAL_CHECKLIST.md` has the details; the reasons are in D-044):
   1. uninstall with the box unticked, install again: everything comes back; uninstall with the box ticked: the data is gone (item 28);
   2. delete `%LOCALAPPDATA%\Synclone`, keep `%APPDATA%\rclone` with a cloud in it, install: the folder step comes first and nothing is connected before it (item 29);
   3. Google Drive sign-in: one browser tab, a "go back to Synclone" page, the wizard in front (item 31);
   4. leave a drive with many cloud-only files idle for 30 minutes, then open one file in Notepad; send `daemon.log` either way, since it now names the program behind every download (item 32);
   5. create a file and rename it at once, five times (item 33);
   6. install for **Anyone who uses this computer** as one account, use Synclone as another, and uninstall as the administrator (item 30);
   7. the installer's Uninstall page shows "Also delete Synclone's settings and sync history. Files in your Synclone folder are kept." on two lines; new installs have "Start Synclone when I sign in to this computer" ticked (items 12, 28).
4. If all is well: create and push the tag from an up-to-date `main` (`git checkout main; git pull; git tag v0.1.0-alpha.1; git push origin v0.1.0-alpha.1`). Wait for **Windows release** (15 to 25 minutes): it creates a **draft** pre-release.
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
