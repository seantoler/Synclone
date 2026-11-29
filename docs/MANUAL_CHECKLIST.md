# Manual checklist

What automation cannot check (PLAN.md §7 layer 5). Run before each release, on a clean user account where possible. Tick each item and note the OS build.

## Windows

1. **Install and first start.** Start `Synclone.exe`. The tray icon (blue square with a white cloud) appears. With no drives, the "Add cloud storage" window opens.
2. **Navigation pane.** Explorer shows a "Synclone" entry with the app icon in its navigation pane, pointing at `%USERPROFILE%\Synclone`.
3. **Google Drive sign-in.** Wizard, then Google Drive, then "Sign in with your browser". The browser opens Google's consent page; after you allow access, the wizard moves to "What should Synclone sync?". "Open the sign-in page again" works if the browser tab was closed. "Cancel" while waiting returns to the form, and no half-made drive is left (`synclonectl drive list`).
4. **OneDrive sign-in.** The same as step 3 with a personal account, then a work account (OneDrive for Business: D-019 compares by size and time only).
5. **Drime token.** In the Drime web control panel, create an API access token, paste it, then Connect. "Where do I find this?" opens the page rclone's help names, if any.
6. **Status icons.** In each drive folder: cloud-only files show the cloud icon; opened files show a green check; files kept with "Always keep on this device" show the solid green check; a file being uploaded shows the sync arrows. Compare with `docs/evidence/windows-explorer-status.png`.
7. **Open to download.** Double-click a large cloud-only file. Explorer shows its download progress and the file opens.
8. **Context menu.** "Always keep on this device" on a folder downloads everything beneath it. "Free up space" frees it, and files with unsaved changes are kept.
9. **Delete and trash.** Delete a file. Tray, then Trash (1): Restore brings it back; delete again, then "Empty trash and delete from cloud", then confirm. The file is in the service's own web trash.
10. **Conflicts.** Edit a downloaded file in two places (here, and in the service's web editor) before Synclone syncs. Tray, then Conflicts (1): "Show in folder" selects the conflict copy.
11. **Disconnect.** Drive submenu, then Disconnect…, then confirm. The folder disappears and nothing changes in the cloud. "Connect again" restores it.
12. **Start at login.** Settings, then "Start Synclone when I sign in", then Save. Sign out and in: the tray icon is back, with no window opened.
13. **Quit.** Tray, then Quit: the tray icon goes, and no `Synclone.exe --service` or `rclone.exe` started by Synclone keeps running (Task Manager).
14. **SmartScreen.** On an unsigned build, SmartScreen warns once; "Run anyway" works (PLAN.md §12).
15. **One folder only (D-034).** Wizard, then a real service, then "Just one folder". The folder list shows the cloud's top folders; open two levels down, then Next. The drive's folder shows only that folder's contents. Run the wizard again for the same service: "The account used by …" connects a second folder without a browser sign-in. A folder inside the first, or around it, is refused with a plain reason.
16. **Folder gone.** In the service's web page, rename the connected folder. After the next check (Refresh in the drive's submenu), the tray says "Attention needed", the drive shows "(attention needed)", and Details… explains what happened. Nothing on this computer is removed. Rename it back: syncing resumes by itself.

## Windows: clean-machine install from the Releases page (Phase 7, D-036)

Use a PC, virtual machine or **new Windows user account** that has never had Synclone, rclone, Rust or Node: no `%APPDATA%\rclone`, no `%LOCALAPPDATA%\Synclone`, no `%USERPROFILE%\Synclone`. Windows 10 22H2 and Windows 11 should each be done once per release where possible. Follow only the README, as someone new would. Note the Windows build (`winver`) and tick each item.

1. **Download.** From the draft release, download `Synclone-<version>-windows-x64-setup.exe` and its `.sha256`. `Get-FileHash` in PowerShell gives the same value as the `.sha256` file.
2. **SmartScreen.** Running the installer shows "Windows protected your PC"; **More info**, then **Run anyway** works. There is **no** administrator (UAC) prompt.
3. **Install.** The installer finishes. `%LOCALAPPDATA%\Synclone` holds `Synclone.exe`, `rclone.exe`, `uninstall.exe` and a `licenses` folder (with `rclone-COPYING.txt` and `THIRD-PARTY-LICENSES.txt`). The Start menu has **Synclone**. Settings, then Apps, lists Synclone with the right version.
4. **WebView2.** On Windows 10, if the WebView2 runtime was missing, the installer added it (Settings, then Apps: "Microsoft Edge WebView2 Runtime"). The wizard window renders, not blank.
5. **First start.** Synclone starts after installing (or from the Start menu). The tray icon appears, and "Add cloud storage" opens. Settings shows the version (for example "Synclone 0.1.0-alpha.1 (early test version)").
6. **No leftovers from tests.** `synclonectl` is not needed. No drives named like `gdrive-test1`, `onedrive-test` or `drime-test` appear, even if this PC's rclone config has them (try it once on the owner's PC: no test alias is imported).
7. **Google Drive, one folder.** Wizard, then Google Drive. In the browser, Google shows "Google hasn't verified this app"; **Advanced**, then **Go to Synclone (unsafe)**, then **Continue** works. Back in the wizard, choose **Just one folder**, open a test folder two levels down, Next, Finish. The folder opens in Explorer and shows only that folder's files.
8. **OneDrive and Drime.** The same for OneDrive (browser) and Drime (token), each with one test folder.
9. **Basics.** Items 6–11 of the Windows list above (icons, open to download, context menu, delete and trash, conflicts, disconnect) on one of these drives.
10. **Start at login.** Settings, then "Start Synclone when I sign in", then Save. Sign out and back in: the tray icon is back.
11. **Quit and start.** Tray, then Quit: no `Synclone.exe` or `rclone.exe` is left in Task Manager. Starting Synclone from the Start menu brings everything back.
12. **Uninstall.** Download a file and edit another without letting it upload (pause syncing first). Then Settings, then Apps, then Synclone, then Uninstall. Afterwards:
    - `%USERPROFILE%\Synclone` still holds the downloaded and the edited file as ordinary files (no cloud icons), plus "Read me - Synclone was removed.txt"; cloud-only files are gone from it;
    - Explorer's navigation pane has no Synclone entry;
    - the files in the cloud are all still there (check the service's website), including the edited file's old version;
    - `%APPDATA%\rclone\rclone.conf` still exists;
    - `%LOCALAPPDATA%\Synclone` is gone (or holds only `Recovered`), and the tray icon is gone;
    - `%TEMP%\Synclone uninstall.log` shows `problems: []`.
13. **Reinstall.** Install again. The sign-ins kept in the rclone config come back as whole-cloud drives (rclone remotes already in the config are imported, PLAN.md §1.1): they show placeholders only, nothing downloads by itself. Disconnecting one works, and "Add cloud storage" offers its account again for one folder.

