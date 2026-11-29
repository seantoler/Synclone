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
10. **Conflicts (a file changed in two places).** This checks what happens when the same file is changed on this computer and in the cloud before Synclone has synced either change.
    1. Open a text file from a drive folder, so it is downloaded. Wait until it shows the green check.
    2. In the tray menu, open the drive's submenu and choose **Pause**.
    3. Change the file on this computer and save it.
    4. Change the same file on the service's website, and save it there too.
    5. In the drive's submenu, choose **Resume**.
    6. Within a minute, the folder holds two files: the original name, with the website's version, and a copy named like `name (conflict - <PC name> <date time>).txt`, with your version. Both are also on the website.
    7. Tray, then **Conflicts (1)…**: the file is listed. **Show in folder** opens the folder with the conflict copy selected. **Done** removes it from the list.
    8. Delete the conflict copy. It goes to Synclone's Trash and does **not** come back.
11. **Disconnect.** Drive submenu, then Disconnect…. The window says the downloaded files stay in this folder, and that changes made in the meantime will sync if the cloud is reconnected later. Confirm. The folder stays, with its name, holding the files that were downloaded (as ordinary files, no cloud icons); cloud-only files are gone from it. Nothing changes in the cloud. Change one of the kept files, then drive submenu, then **Connect again**: the change uploads, cloud-only files come back as placeholders, and no duplicate copies appear.
12. **Start at login.** Settings: tick "Start Synclone when I sign in" (it saves at once; there is no Save button). Sign out and in: the tray icon is back, with no window opened.
13. **Quit.** Tray, then Quit: the tray icon goes, and no `Synclone.exe --service` or `rclone.exe` started by Synclone keeps running (Task Manager).
14. **SmartScreen.** On an unsigned build, SmartScreen warns once; "Run anyway" works (PLAN.md §12).
15. **One folder only (D-034).** Wizard, then a real service, then "Just one folder". The folder list shows the cloud's top folders; open two levels down, then Next. The drive's folder shows only that folder's contents. Run the wizard again for the same service: "The account used by …" connects a second folder without a browser sign-in. A folder inside the first, or around it, is refused with a plain reason.
16. **Folder gone.** In the service's web page, rename the connected folder. After the next check (Refresh in the drive's submenu), the tray says "Attention needed", the drive shows "(attention needed)", and Details… explains what happened. Nothing on this computer is removed. Rename it back: syncing resumes by itself.

17. **Reconnect keeps the folder (alpha.1 bug 1).** Connect a drive with **Just one folder**. Disconnect it. In the tray, open its entry ("(disconnected)") and choose **Connect again**. The drive comes back showing only that folder, under the same name; no second drive appears and the whole cloud is never shown. Do it twice.
18. **No console window (alpha.1 bug 5).** From the installed copy: start Synclone, add a drive, sign out of Windows and back in. At no point does a black terminal or console window appear, for Synclone, rclone or anything else. Task Manager shows `rclone.exe` running under Synclone with no window.
19. **Drag and drop (alpha.1 bug 6).** With two cloud drives connected:
    - drag a file from the desktop onto a cloud folder you have **not** opened yet (its icon in Explorer): it lands inside and uploads;
    - drag a downloaded file, a cloud-only file and a folder you never opened from one cloud drive to the other: no error ("The cloud operation is invalid" must not appear); everything arrives with its content and uploads to the second cloud; in the first drive the items come back as cloud-only files, and Synclone's Trash stays empty;
    - drag a cloud-only file from a drive to the desktop: it downloads on the way and opens; it is still in the cloud, back as a cloud-only file in the drive.
20. **Delete notice.** Delete a file in a drive folder. Windows may show its own warning about online-only files (Synclone cannot change that one). Afterwards a notification says "Moved to Synclone Trash. Nothing has been deleted from the cloud.", and the file is in Tray, then Trash.
21. **Attention needed.** When the tray's top line says "Synclone - Attention needed", it can be clicked. It opens "What needs attention", which says in plain words what is wrong, with **Try again** for steps that failed.

## Windows: clean-machine install from the Releases page (Phase 7, D-036)

Use a PC, virtual machine or **new Windows user account** that has never had Synclone, rclone, Rust or Node: no `%APPDATA%\rclone`, no `%LOCALAPPDATA%\Synclone`, no `%USERPROFILE%\Synclone`. Windows 10 22H2 and Windows 11 should each be done once per release where possible. Follow only the README, as someone new would. Note the Windows build (`winver`) and tick each item.

1. **Download.** From the draft release, download `Synclone-<version>-windows-x64-setup.exe` and its `.sha256`. `Get-FileHash` in PowerShell gives the same value as the `.sha256` file.
2. **SmartScreen.** Running the installer shows "Windows protected your PC"; **More info**, then **Run anyway** works. There is **no** administrator (UAC) prompt.
3. **Install.** The installer finishes. `%LOCALAPPDATA%\Synclone` holds `Synclone.exe`, `rclone.exe`, `uninstall.exe` and a `licenses` folder (with `rclone-COPYING.txt` and `THIRD-PARTY-LICENSES.txt`). The Start menu has **Synclone**. Settings, then Apps, lists Synclone with the right version.
4. **WebView2.** On Windows 10, if the WebView2 runtime was missing, the installer added it (Settings, then Apps: "Microsoft Edge WebView2 Runtime"). The wizard window renders, not blank.
5. **First start.** Synclone starts after installing (or from the Start menu). The tray icon appears, and "Add cloud storage" opens. Settings shows the version (for example "Synclone 0.1.0-alpha.1 (early test version)").
6. **No leftovers from tests.** `synclonectl` is not needed. No drives named like `gdrive-test1`, `onedrive-test` or `drime-test` appear, even if this PC's rclone config has them (try it once on the owner's PC: no test alias is imported).
7. **Google Drive, one folder.** Wizard, then Google Drive. In the browser, Google shows "Google hasn't verified this app"; **Advanced**, then **Go to Synclone (unsafe)**, then **Continue** works. When the browser says sign-in is done, the wizard comes back to the front by itself. Choose **Just one folder**, open a test folder two levels down, Next, Finish. The folder does **not** open by itself; **Open folder** on the last page opens it, showing only that folder's files.
8. **OneDrive and Drime.** The same for OneDrive (browser) and Drime (token), each with one test folder.
9. **Basics.** Items 6–11 and 17–21 of the Windows list above (icons, open to download, context menu, delete and trash, conflicts, disconnect, reconnect, no console window, drag and drop, delete notice, attention) on these drives.
10. **Start at login.** Open Settings from the tray menu. Tick "Start Synclone when I sign in". It is saved at once ("Saved." appears; there is no Save button). Close Settings. Sign out of Windows and sign back in. The Synclone icon is back in the tray without you starting it, and no window opens.
11. **Quit and start.** Tray, then Quit: no `Synclone.exe` or `rclone.exe` is left in Task Manager. Starting Synclone from the Start menu brings everything back.
12. **Uninstall.** Download a file and edit another without letting it upload (pause syncing first). Then Settings, then Apps, then Synclone, then Uninstall. Afterwards:
    - `%USERPROFILE%\Synclone` still holds the downloaded and the edited file as ordinary files (no cloud icons), plus "Read me - Synclone was removed.txt"; cloud-only files are gone from it;
    - Explorer's navigation pane has no Synclone entry;
    - the files in the cloud are all still there (check the service's website), including the edited file's old version;
    - `%APPDATA%\rclone\rclone.conf` still exists;
    - `%LOCALAPPDATA%\Synclone` is gone (or holds only `Recovered`), and the tray icon is gone;
    - `%TEMP%\Synclone uninstall.log` shows `problems: []`.
13. **Reinstall.** Install again. The sign-ins kept in the rclone config come back as whole-cloud drives (rclone remotes already in the config are imported, PLAN.md §1.1): they show placeholders only, nothing downloads by itself. Disconnecting one works, and "Add cloud storage" offers its account again for one folder.

