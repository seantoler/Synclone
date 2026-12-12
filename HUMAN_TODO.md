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

## 6. Retest 0.1.0-alpha.1 with the retest kit, then publish

Nothing has been published, so the version stays 0.1.0-alpha.1. **Do not push a tag yet.** The agent does not merge: merging the `retest-kit` pull request (D-049) is your yes.

**Still owed from before: revoke the Drime API token you made for the agent** (Drime's website, your account's settings, API tokens) and delete `C:\Users\talle\.synclone-drime-test-token.txt`. The scratch folder `claude-api-probe` is in Drime's trash; delete it from there when you like.

The retest is now a script that does the file work and checks it, plus one page of things only a person can do. What the kit touches and what it never does is in `scripts/retest/README.md`.

### One-time setup of the test account (already true today, listed so it can be rebuilt)

1. test_user_01 is a standard user. Synclone is installed **Just for me** and running, with the Synclone folder at `D:\Synclone`.
2. Two drives, each connected by hand in the wizard on **one folder**, `_synclone-test`: `OneDrive_synclone-test` and `Drime_synclone-test`. The kit refuses any drive whose cloud folder is not `_synclone-test`.
3. Nothing else: no administrator rights, no PowerShell setting to change (the commands below carry `-ExecutionPolicy Bypass` for themselves only).

### Each round

1. After merging: **Actions**, then **Windows release**, then **Run workflow** on `main`. Its summary must say "Built with Synclone's Google client." and "Signed with Artifact Signing." From the run's artifacts download **the installer** and **`synclone-retest-kit`**.
2. In your own account, unzip the kit to `C:\Users\Public\synclone-retest-kit` (replace what is there) and put the installer in `C:\Users\Public` too, so the test account can read both.
3. In the test account, open **Windows PowerShell** (not as administrator) and install the new build over the running one, checked as it goes (about 2 minutes; it presses the installer's buttons, do not click in its windows):

   ```powershell
   powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\installer-check.ps1
   ```

   With no `-Setup` it takes the newest `Synclone-*-windows-x64-setup.exe` in `C:\Users\Public\Downloads`, then in `C:\Users\Public`, then in the account's Downloads, and prints which one; if there is none it says so and ends (it no longer stops at a "Setup:" prompt). `-Setup <path>` names another.

   Add `-AlsoUninstall` when the installer changed: it then also uninstalls keeping the settings and installs again (2 more minutes).
4. Then the retest itself (10 to 15 minutes; do not touch the two test drives while it runs):

   ```powershell
   powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\retest.ps1
   ```

   Options: `-Drives Drime_synclone-test` for one drive; `-LargeFileMB 2000` adds a timed upload of that size to each drive and checks on Drime that it is not read back (off by default; it takes as long as your connection needs); `-KeepRunFolder` leaves the run's files for a look; `-TimeoutScale 2` if the connection is slow.
5. **Paste back to the agent:** the whole of `C:\Users\Public\synclone-retest-<time>\report.txt` and of `C:\Users\Public\synclone-installer-check-<time>\report.txt`. Each starts with the build it tested and has a line `RESULT: PASSED` or `RESULT: FAILED`. The retest's line may also read `PASSED, WITH CHECKS THAT SHOWED NOTHING`: a check marked `INCONCLUSIVE` ran without a fault, but what it is about did not happen in that run (2e: the upload was over before the file was renamed; 6a: Drime did not move the file's time), so it proves nothing either way. Run the kit again, for 6a with `-DrimeWaitMinutes 8`; paste the report in any case. If anything failed, also move the folder `C:\Users\Public\synclone-retest-<time>` (it holds `logs.zip`: the logs and database copies taken before cleanup; file names and paths, no passwords or tokens) into `C:\Users\talle\dev\Synclone\target\` and say so. Item 7's hand copy of the logs is then not needed.
6. **The manual page**, `C:\Users\Public\synclone-retest-kit\MANUAL-CHECKS.md` (`docs/RETEST_MANUAL.md` here): two minutes since 10 Dec, when its Explorer steps and Drime's website editor became `desktop-checks.ps1` (D-054). Part 1 every round; part 2 (downloading the signed installer, the ticked uninstall, the copy for everyone and its administrator prompt, the browser sign-in) when the installer or the wizard changed, and before a release.
7. If all is well: create and push the tag from an up-to-date `main` (`git checkout main; git pull; git tag v0.1.0-alpha.1; git push origin v0.1.0-alpha.1`). Wait for **Windows release** (15 to 25 minutes): it creates a **draft** pre-release. The retest kit is not among its files, by design.
8. Read the draft's release notes (from `.github/release-notes.md`), keep **"Set as a pre-release"** ticked, then **Publish release**. Reply on issue #5 yourself.
9. Remember the Google limit: until Google verifies the app (item 1), at most 100 people in total can sign in to Google Drive with Synclone's client.

### The round after the 8 Dec fixes (D-051): what to look at by hand

The 8 Dec round ran in a Hyper-V machine (Windows 11, account "tester", Synclone folder `C:\Synclone`, drives `OneDrive_synclone-test` and `_synclone-test` on Drime). In that machine, with the new build:

1. **What build #56 left behind clears up by itself.** Install the new build over the old one (step 3). Within a minute or two, or after **Refresh** on the OneDrive drive: the folder `_retest-20261208-184929` is gone from `C:\Synclone\OneDrive_synclone-test`, the tray's headline says "Up to date", and "What needs attention" is no longer offered. What was in the folder is in the Windows Recycle Bin (one file with a very long name); empty it or leave it. **If the folder is still there after five minutes**, do not delete it by hand: open "What needs attention", open **Details** on its item, and paste that text and `%LOCALAPPDATA%\Synclone\logs` (item 7). The file's name is 287 characters long, and whether the Windows Recycle Bin takes such a name was not tested here.
2. **The kit, both drives** (step 4). Looked for in the report: check 4 on OneDrive (one conflict copy), 8c, 9a (it now says `NOT CLEANED UP` if the run's folder is still on the PC or in the cloud) and 9b; the new 8d (it renames each test drive's folder to `<name> renamed` and back; do not touch the drives meanwhile); 2e and 6a as PASS or INCONCLUSIVE.
3. **By hand, on OneDrive:** checklist items 49 to 53 of `docs/MANUAL_CHECKLIST.md` (one conflict copy also when Refresh is pressed right after Resume; a folder deleted on the website goes from the PC; Refresh comes back while the drive is busy; the Close button of "What needs attention" with two items; renaming a drive's folder). Item 52 needs two items in the window: the conflict of item 49 before its copy is deleted is one; a file named `what?.txt` made on Drime's website (a name Windows cannot show) is a second. If the website refuses that name, skip the item and say so.
4. The manual page as usual (step 6).

### What the kit has not been shown to do

- **It has run against real clouds once (8 Dec, D-051), before the changes of that round.** The agent runs it only against stand-in drives on the development PC and in CI (the agent does not use your sign-ins or your Synclone folder), so the new check 8d, the INCONCLUSIVE results and the clean-up check have never met a real cloud. A run may fail on timing alone: a FAIL whose reason starts with "timed out after" on a slow service is more likely the kit's patience than Synclone. Paste the report either way; `-TimeoutScale 2` is the quick retry.
- **Check 6a (Drime does not download or compare after a rename) and the large-file option exist only on the real Drime.** They are reported SKIP in the agent's runs.
- **Check 8c disconnects each test drive and connects it again**, as you do from the tray. The kit puts back what it paused or disconnected when it ends, also after a failure. If PowerShell itself was closed mid-run, choose **Connect again** or **Resume** in the drive's tray menu.
- If a run is interrupted, its folder `_retest-<time>` stays in both drives. Delete it in Explorer like any folder, then remove its entries from Synclone's Trash (Trash window, tick them, **Delete selected from the cloud**).
- Still owed and not in the kit: the two-account case (account A has its own copy, a copy for everyone is installed as well; each uninstalls without touching the other's Synclone folder); start at sign-in.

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

## 10. Other cloud services: what only you can supply (D-050; nothing here blocks the release)

Nothing in `docs/PROVIDERS.md` beyond OneDrive and Drime has been in front of a person. In the order that would tell the most:

1. **Google Drive's first live retest.** Connect one folder `_synclone-test` of a Google account in the test account (name it `GoogleDrive_synclone-test`) and run the retest kit with `-Drives GoogleDrive_synclone-test`. It is the third priority service and has only ever met a stand-in.
2. **One service from "Should work, not tested"**, if you have or want an account: Koofr is the suggestion (`docs/plans/missing-sync-clients.md`). Connect `_synclone-test` through the wizard's list of other services and run the kit on it. The drive's **Details...** window should say "By content".
3. **One service that sets file times itself**, to see what reading back costs on a real one: MEGA has a free tier. Expect the Details window to say "By size, and by reading the file back when its time changes".
4. **A Nextcloud or ownCloud account**, before anything of `docs/plans/webdav.md` is built.
5. Look once at a drive's **Details...** window in the installed app: the new line "How changes are told" should read well and not be cut off. The agent has not seen it in the running app.

For each: paste the kit's report. No tokens or passwords are needed by the agent.

## 7. Let the agent reach the Hyper-V test machine (10 Dec): done

The agent's session cannot run any Hyper-V command (`Get-VM`: "You do not have the required permission to complete this task"). Your account is listed in the group Hyper-V Administrators, but the session was started under a sign-in from before you were added, and Windows only applies a new group at sign-in.

1. Sign out of Windows and sign in again (or restart the PC).
2. Check, in a new PowerShell window, not as administrator: `whoami /groups | findstr /i hyper` prints a line with "Hyper-V Administrators", and `Get-VM Synclone-Test` shows the machine.
3. Start Claude Code again in the repository and say that the machine can be reached.

Later, once the agent has the OneDrive fix built and running in the machine, it will stop once more and ask you to sign in to the throwaway Microsoft account in the browser inside the machine (D-052). Nothing else is needed from you for that part.

**Done on 10 Dec.** The OneDrive sign-in inside the machine needed nothing from you after all: Edge's session for the throwaway account was enough.

## 11. Rounds in the test machine are run by the agent (D-054): what is left for you

`scripts/retest/vm-run.ps1` restores a snapshot, installs a build, runs the kit and the desktop checks and brings the reports to `target\vm-runs\<time>`. The agent starts it; so can you (`scripts/retest/README.md`, "The test machine").

1. **Do not connect to the machine's window while a round runs.** The desktop checks press keys in Explorer; a second pair of hands, or the enhanced session taking the desktop away, breaks them.
2. **When a sign-in has expired** the agent stops and names the cloud. Then: the steps under "Refreshing the snapshots" in `scripts/retest/README.md` (sign in in the machine's browser, leave tester at the desktop, take a snapshot, tell the agent its name). Google's sign-in for a test app lasts about 7 days without use.
3. **A signed build.** The agent tests installers it builds on this PC (not signed). Before a release, run **Windows release** on `main` and hand the agent the path of the downloaded installer; it runs the same round on it.
4. **The manual page** (item 6, step 6) stays yours: how the windows read, and part 2 when the installer changed.
5. The snapshots the agent made are named "Agent - ...". Delete the ones you no longer want; the agent never deletes a snapshot.

## 12. Sign in to the throwaway Microsoft account again inside the test machine (needed for the next OneDrive round)

During the round of 10 Dec (from 20:31 UTC on 9 Dec by the machine's logs) Microsoft stopped accepting the throwaway account's sign-in: first `403 accessDenied` for the whole drive, then `invalid_grant`, and onedrive.com in the machine's Edge says "Please sign in". Google and Drime are not affected. Until this is done, rounds run on Google Drive and Drime only, and the snapshot "Agent - three clouds signed in, whole-cloud drives, local build fe5196b (10 Dec)" holds a OneDrive sign-in that no longer works.

1. Tell the agent you are about to do this, so no round is running. Open the machine's window (Hyper-V Manager, Synclone-Test, Connect); tester is at the desktop.
2. In Edge open `https://onedrive.live.com` and sign in to the throwaway Microsoft account. If Microsoft asks to verify the account (a code, a puzzle, a phone number), do that; say so to the agent, since it may be why the sign-in was withdrawn.
3. Tray, Synclone, the OneDrive drive, **Disconnect**; then **Add cloud storage**, OneDrive, "Sign in with your browser", approve, **Everything**, Finish. (Or stop after step 2 and tell the agent: it will try the connection through the service and say if the browser step is still needed.)
4. Leave tester signed in at the desktop, close the machine's window (do not shut the machine down), and tell the agent. The agent then checks OneDrive, takes a new "Agent - ..." snapshot with all three clouds, and runs the full round.

**Done on 10 Dec, and what it showed.** After the owner signed in again the website worked at once, but for about a quarter of an hour Microsoft still answered every call a program made for the account's files with `403 accessDenied` (`/me/drive`, `/me/drives`, the drive's root; the old sign-in and a new one). Then it stopped refusing, with nothing changed on this side. So it was a hold on the account for a time, not a lost sign-in alone. If it comes back: sign in on the website, wait half an hour, and only then look further (a notice at `https://account.microsoft.com`; a second test account). The snapshot with all three clouds is "Agent - three clouds, one-folder drives, build fe5196b (10 Dec, OneDrive back)"; the OneDrive sign-in in it is the one the owner made (`onedrive2`). The snapshot "Synclone-Test - (12/9/2026 - 7:20:41 PM)" is the same state under a name Hyper-V gave it when the agent's first name was too long (100 characters is the limit); delete it when you like.

## 13. What the follow-up of 10 Dec leaves for your eyes (D-055)

1. **The wording of a hold.** While a service refuses an account the tray's first line reads "Waiting for OneDrive" (or the service's name), the drive's line "(waiting for OneDrive)", and the drive's Details: "OneDrive is not letting Synclone in right now. Nothing is wrong with your files: nothing has been changed or removed, and what you change here is kept. Synclone asks again every few minutes and carries on by itself when OneDrive lets it in. If this lasts longer than a day, open OneDrive in your browser and sign in there once." Say if you want other words. It was tested against the stand-in only: Microsoft was not refusing during the round, so the tray has not been seen saying it.
2. **Two faults the round left** (PROGRESS, "Open after that round"): 8a on Drime and the new 2d on OneDrive. Decide whether they come before the release.

## 14. Signing in again (D-056): to be seen once with a real service

The item "Sign in to OneDrive again" and its button are tested against the stand-in only; no service was refusing. When a sign-in is next refused for good (or to try it: revoke Synclone's access in the Microsoft or Google account's security page of a throwaway account, wait for the tray to say "Attention needed"):
1. Open What needs attention: one item, "Sign in to ... again".
2. Press "Sign in again", sign in to the same account in the browser. The item goes, the tray returns to "Up to date", files made meanwhile upload.
3. Once more with another account: the window says it is a different account and nothing changes.

## 15. Post-release batch 1 (10 and 11 Dec): what is left for you

1. **Merges.** Nothing is merged. Say "yes, merge #N" for each: #32 first, then #33 and #34 in either order. The second of those two conflicts in `DECISIONS.md`, `engine/mod.rs`, the daemon's `lib.rs`, `retest.ps1` (the list of allowed requests, and checks 12 then 11) and the kit's README; both sides are kept in each (as on the agent's local branch `integration-batch1`, not pushed).
2. **The two-account uninstall in the test machine** is still not run: it needs a second local account in the machine, and its password is yours to choose. To have it run: create a standard local account in the machine (any name), sign in to it once, sign out, take a snapshot, and tell the agent the account's name and where its credential file is (exported like tester's, with `Export-Clixml`, on this PC).
3. **The removable-drive check** (the Synclone folder on a USB drive) stays manual: the machine has no removable drive the agent can plug in.
4. **Decide on the Drime stall** (PROGRESS, "Open after batch 1"): once in four 4 GB runs on Drime, Synclone's service did not take a connection for 5 s. A likely cause is found but not proven; say whether it comes before the next release.

## 16. Tag and publish 0.1.0-alpha.2 (approved 11 Dec)

The commit to tag is **c9b057a04921c9cd9f5344c3a900ad4a10917f2b** (the merge of #39). It differs from f656783, the commit the alpha.2 round tested, only in `.github/release-notes.md`, `PROGRESS.md` and two lines of `DECISIONS.md` (the correction to D-062): no code and no scripts. Tag that commit by its ID, not "main's head", in case something else has been merged since.

1. In a terminal in the repository: `git fetch origin`, then `git tag v0.1.0-alpha.2 c9b057a04921c9cd9f5344c3a900ad4a10917f2b`, then `git push origin v0.1.0-alpha.2`.
2. GitHub, **Actions**, **Windows release**: a run for the tag starts. Wait for it to finish (15 to 25 minutes). It signs `Synclone.exe`, `rclone.exe`, the uninstaller and the installer, checks they are all signed and timestamped by one signer, and creates a **draft** pre-release titled "Synclone 0.1.0-alpha.2 (early alpha, Windows)" with the notes from `.github/release-notes.md`.
3. **Releases**, open the draft. Check: the notes are the approved ones; the files are `Synclone-0.1.0-alpha.2-windows-x64-setup.exe` and `Synclone-0.1.0-alpha.2-windows-x64-setup.exe.sha256`; **"Set as a pre-release"** is ticked. Then **Publish release**.
4. **Check the installer on the release page**, in PowerShell, in an empty folder:
   ```powershell
   gh release download v0.1.0-alpha.2 -R seantoler/Synclone
   Get-Content .\Synclone-0.1.0-alpha.2-windows-x64-setup.exe.sha256
   (Get-FileHash .\Synclone-0.1.0-alpha.2-windows-x64-setup.exe -Algorithm SHA256).Hash.ToLower()
   Get-AuthenticodeSignature .\Synclone-0.1.0-alpha.2-windows-x64-setup.exe | Format-List Status, SignerCertificate, TimeStamperCertificate
   ```
   The two hashes must be the same; Status `Valid`, your name as signer, and a timestamp. (Without `gh`: download both files from the release page in the browser and run the last three lines.)
5. Tell the agent it is published: it then makes the snapshot "Agent - alpha.2 installed ..." from this release, for the next round (progressive hydration upgrades over alpha.2).
