# Synclone

Your cloud storage as folders on your computer, with files that download when you open them. Built on rclone.

Synclone puts one folder on your computer with a subfolder for each cloud storage you connect (Google Drive, OneDrive, Drime, and anything else rclone supports). Every file shows up without using disk space; open one and it downloads. Downloads stay until you remove them from the device. Changes you make upload automatically, and deleting a file locally never deletes it from the cloud until you empty Synclone's trash.

![Explorer showing Synclone's status icons](docs/evidence/windows-explorer-status.png)

> **Status: early alpha, Windows only.** The first test version for Windows 10 (22H2) and Windows 11 is on the [Releases page](https://github.com/seantoler/Synclone/releases). It works, but it is new: **start with one test folder**, not your whole cloud, and keep other copies of files that matter. macOS comes later. [`PROGRESS.md`](PROGRESS.md) says where things stand.

## Install (Windows)

You need Windows 10 version 22H2 or Windows 11. Nothing else needs to be installed first: rclone comes inside the installer.

1. On the [Releases page](https://github.com/seantoler/Synclone/releases), download `Synclone-<version>-windows-x64-setup.exe`.
   To check the download (optional), open PowerShell in your Downloads folder and run `Get-FileHash .\Synclone-<version>-windows-x64-setup.exe`. The value must match the `.sha256` file next to the installer on the Releases page.
2. Run the installer. The first time, Windows SmartScreen says **"Windows protected your PC"**: Synclone's signature is new, and SmartScreen warns until enough people have installed it. Click **More info**. It shows **Publisher: US, al, Foley, Sean Toler, Sean Toler** (the signature of Synclone's developer). Then click **Run anyway**.
3. The installer asks who Synclone is for. **Just for me** (the default) does not ask for administrator rights and puts Synclone in `%LOCALAPPDATA%\Programs\Synclone`. **Anyone who uses this computer** asks for an administrator (Windows shows **Verified publisher: Sean Toler**) and puts it in `C:\Program Files\Synclone`; each person still adds their own cloud storage and has their own Synclone folder. Either way, Synclone's settings and sync history are kept in `%LOCALAPPDATA%\Synclone`, apart from the program, so installing a newer version keeps your Synclone folder, its location and your cloud drives. If Microsoft Edge WebView2 is missing (rare on Windows 10, built into Windows 11), the installer downloads it.
4. Synclone starts. Its icon (a white cloud on blue) is in the system tray, at the bottom right of the screen; it may be hidden under the **^** arrow. The **Add cloud storage** window opens and first asks where your Synclone folder should be (`%USERPROFILE%\Synclone` unless you choose another place). Nothing is connected before you choose, not even sign-ins you already have. Synclone starts by itself when you sign in to this computer; you can turn that off in Settings.

## First steps: connect one test folder

1. In **Add cloud storage**, pick your service (Google Drive, OneDrive, Drime, or **Other services**) and sign in:
   - Google Drive and OneDrive open your web browser once. Sign in there and allow access; the page then says to go back to Synclone, and the **Add cloud storage** window comes to the front by itself.
   - Drime asks for an access token. Create one in Drime's web settings and paste it.
2. **What should Synclone sync?** Choose **Just one folder**, then open the folder you want (or type its path, such as `Work/Test`). Start with a folder that holds a few test files. Nothing outside that folder is shown, downloaded, uploaded or deleted.
3. Keep or change the name, then **Finish**. **Open folder** on the last page opens it in Explorer; it is also under **Synclone** in the navigation pane (`%USERPROFILE%\Synclone`).

If you already use rclone, the remotes in your rclone configuration appear as cloud drives by themselves once the Synclone folder is chosen, each showing its whole cloud (as placeholders; nothing downloads until you open it). Disconnect any you do not want (tray menu, the drive, then **Disconnect…**). The same happens after uninstalling and installing again, because uninstalling keeps your sign-ins.

To connect another folder of the same account later, run **Add cloud storage** again and pick the same service: "The account used by …" connects it without signing in again. Two cloud drives can never show the same files: Synclone refuses a folder that is inside an already connected one, or that contains one.

### Google says "Google hasn't verified this app"

Google is still reviewing Synclone. Until that is done, signing in to Google Drive shows **"Google hasn't verified this app"**. Click **Advanced**, then **Go to Synclone (unsafe)**, then allow access. Synclone only talks to Google from your computer; there is no Synclone server. During the review, Synclone's Google sign-in is limited to 100 people in total.

## How it works

- **Files show up without using space.** A cloud icon means the file is only in the cloud.
- **Open a file to download it.** It stays on your computer (green check) until you remove it.
- **Right-click a file or folder:**
  - **Always keep on this device** downloads it. On a folder, it downloads everything inside.
  - **Free up space** removes the local copy. The cloud copy stays, and files with changes not uploaded yet are kept.
- **Changes upload by themselves**, a few seconds after you save. Changes made elsewhere show up within minutes; opening a folder checks it sooner. **Refresh** in the tray menu checks now.
- **When a file changed in two places**, Synclone keeps both copies. One of them is called `name (conflict - <computer> <date>)`. The tray menu lists them under **Conflicts**.
- **Disconnecting** a cloud drive (tray menu, then the drive, then **Disconnect…**) stops syncing it. Its folder stays, with the files you downloaded and any changes not uploaded yet, as ordinary files; files that are only in the cloud are removed from this computer. Nothing is deleted in the cloud. **Connect again** picks up where it left off: changes made in the meantime, on either side, sync by the usual rules.
- **Moving a file or folder out of a cloud drive copies it.** Drag it to another folder, or to another cloud drive, and the original stays in the cloud (it shows again as a cloud-only file). A move within one cloud drive is an ordinary move.
- **When the tray says "Attention needed"**, click that line to see what needs you.
- **If the folder you connected is renamed or deleted in the cloud**, the tray says **Attention needed**. That drive stops syncing, and nothing on your computer is removed. The drive's **Details…** window explains what to do.

## Which cloud services work

Tested by a person, on Windows: **OneDrive** and **Drime**. **Google Drive** is the third priority service; it is built and tested against a stand-in, and its first test on a real account is still to come.

Synclone can connect many more (Dropbox, Box, pCloud, Koofr, Jottacloud, an SFTP server or a NAS, and others), and nobody has tested those yet. What matters for a synced folder is whether Synclone can tell a changed file from an unchanged one without downloading it:

- **Should work, not tested:** services that report a checksum of each file, or keep the time a file is given.
- **Needs care:** services that do neither (Synclone then re-reads a file when it is unsure, which is safe but uses more data), services that allow two files with one name, storage without real folders (Amazon S3 and the like), and WebDAV servers, where it depends on the server.
- **Not suitable:** photo libraries, read-only sources and the like.

The drive's **Details…** window says how changes are told for that drive. The list of services, group by group, with the reasons: [docs/PROVIDERS.md](docs/PROVIDERS.md). If you try an untested service, start with one test folder and keep other copies.

## Deleting files, and Synclone's Trash

Deleting a file or folder in the Synclone folder **does not delete it from the cloud**. It goes to **Synclone's Trash** (tray menu, then **Trash (N)…**) and waits there:

- **Restore** brings it back.
- **Delete selected from the cloud** deletes only the items you ticked, after asking you to confirm.
- **Empty trash and delete from cloud** deletes everything in the Trash from the cloud, after asking you to confirm. It uses the service's own trash where it has one (Google Drive and OneDrive do), so you can still get it back from the service's website for a while.
- If the file changed in the cloud after you deleted it here, emptying the trash keeps it and restores it instead.

Files deleted in the cloud are removed here too. If you had downloaded them, the local copy goes to the Windows Recycle Bin.

## Known behaviours

- **A file moved straight from one drive's folder into another's, by some programs, goes to Synclone's Trash instead of being copied.** Moving a file out of a cloud drive normally copies it (see How it works). Some programs move a file in a way that Windows reports as a delete in the first folder and a new file in the second, among them programs that use the rename call of Rust's standard library. The file then arrives in the second drive and is uploaded there. It also stays in the cloud it left and shows in **Synclone's Trash**, as if you had deleted it. **Restore** brings it back to the first drive; **Delete selected from the cloud** finishes the move. Moves made in File Explorer are not affected.

## Uninstall

Open **Settings** (Windows), then **Apps**, then **Installed apps**, find **Synclone**, then **Uninstall**. Or use **Add or remove programs**. Uninstalling:

- **never deletes anything in the cloud**: it does not even start rclone;
- **keeps every file that is on this computer**: files you downloaded, and files you saved there that were not uploaded yet. They stay in `%USERPROFILE%\Synclone` as ordinary files that no longer sync. A note there explains this. Copy what you need, then delete the folder yourself;
- removes the cloud-only placeholders (their content is in the cloud) and the **Synclone** entry in Explorer's navigation pane;
- keeps your sign-ins: your rclone configuration file (`%APPDATA%\rclone\rclone.conf`) is not touched, so a later install, or the rclone command line, can use them. To revoke Synclone's access, use your account's security page (for Google: <https://myaccount.google.com/permissions>; for Microsoft: <https://account.live.com/consent/Manage>), or, before uninstalling, run `& "$env:LOCALAPPDATA\Programs\Synclone\rclone.exe" config delete <name>` in PowerShell (`C:\Program Files\Synclone\rclone.exe` for a copy installed for everyone; `listremotes` instead of `config delete <name>` shows the names);
- keeps Synclone's settings and sync history (`%LOCALAPPDATA%\Synclone`), so installing again picks up where you left off: the same Synclone folder, and your cloud drives reconnect. To delete them, tick **Also delete settings and sync history** in the uninstaller; the folder goes with them. `%LOCALAPPDATA%\Synclone\Recovered`, if Synclone saved files there, is kept even then.

For a copy installed for **anyone who uses this computer**, the uninstaller runs as administrator and releases every person's Synclone folder the same way, also for people who are not signed in. If it cannot release someone's folder, it says so at the end and names the person; see Troubleshooting.

Items still in Synclone's Trash were never deleted from the cloud, so they are still there after uninstalling.

## Troubleshooting

### "The cloud file provider is not running" after uninstalling

The Synclone folder is still registered with Windows, but Synclone is gone, so the folder cannot be opened. This can happen when an administrator removed a copy installed for everyone and could not release your folder. Installing Synclone again also fixes it. To fix it without installing:

1. Sign in to Windows as the person whose folder it is (not as the administrator).
2. Open **Windows PowerShell** (version 5.1, the one built into Windows; not PowerShell 7). Find your account's security ID (SID) with `whoami /user`.
3. Run, with your SID in place of `<SID>`:

   ```powershell
   [Windows.Storage.Provider.StorageProviderSyncRootManager,Windows.Storage.Provider,ContentType=WindowsRuntime]::Unregister('Synclone!<SID>!default')
   ```

The folder becomes an ordinary folder again. Files that were downloaded stay; cloud-only files, whose content is in the cloud, are removed. The Synclone entry in Explorer's navigation pane goes after Explorer restarts (or after signing out and in).

## Reporting problems

Please open an issue at <https://github.com/seantoler/Synclone/issues>. Say what you did, what you expected and what happened, and include your Windows version (Settings, then System, then About) and Synclone's version (Settings in the tray menu).

Logs are in `%LOCALAPPDATA%\Synclone\logs` (`daemon.log` and `rclone.log`). They stay on your computer: Synclone sends no telemetry. They contain file and folder names, so look through them before attaching them.

## Building from source

Requirements: Rust (stable), `bash`, `curl` and `unzip`.

```bash
scripts/fetch-rclone
```

```bash
cargo build --workspace
```

```bash
cargo test --workspace
```

`scripts/fetch-rclone` downloads the pinned rclone release from GitHub and checks its SHA-256 against `scripts/rclone-checksums.txt`.

## Command-line tool

`synclonectl` exposes every operation (connecting cloud storage, downloading, freeing space, the trash queue, conflicts). Run `synclonectl --help`. Paths are written as they appear in the Synclone folder: `"<cloud drive>/<path>"`.

```bash
synclonectl daemon
```

```bash
synclonectl drive add drive --name "Google Drive"
```

```bash
synclonectl download "Google Drive/Audiobooks"
```

```bash
synclonectl trash list
```

On Windows the Synclone folder (`%USERPROFILE%\Synclone`) is a native cloud folder in Explorer's navigation pane: cloud-only files show a cloud icon, "Always keep on this device" and "Free up space" work on files and folders, and opening a file downloads it with Explorer's own progress. On Linux the folders are plain directories, and files not yet downloaded appear as empty `*.sclstub` files (a test-only layout); macOS gets native placeholders in Phase 6.

## The app (Windows)

`Synclone.exe` (crate `synclone-app`) is the tray app: the menu from PLAN.md §6.1, the "Add cloud storage" wizard, and the Trash, Conflicts, Recent activity and Settings windows. It starts the background service itself (`Synclone --service`) and stops it on Quit.

```bash
cargo build -p synclone-app
```

The WebDriver tests for its windows need `tauri-driver` and `msedgedriver`; `scripts/webdriver-setup.ps1` puts both in `target/tools`, then run them with `SYNCLONE_WEBDRIVER=1 cargo test -p synclone-app --test webdriver`.

Synclone uses your existing rclone config file, so remotes you already have appear as cloud drives automatically.

## Credits

- **[rclone](https://rclone.org)** does all the talking to cloud providers. Synclone is built on rclone and is **not affiliated with the rclone project**. rclone is MIT-licensed; see [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).
- **[OpenCfDrive](https://github.com/dkgs2000/OpenCfDrive)** by dkgs2000 (MIT) showed how to drive `rclone rcd` safely and how to tell file versions apart across backends. Synclone adapts several of its designs; they are listed in [`DECISIONS.md`](DECISIONS.md) (D-006).
- Nimbus and Cascade were studied for design ideas only (no code used).

Synclone is not affiliated with odrive.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
