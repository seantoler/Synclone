# Retest: what only a person can check

One page. Everything else is done by the retest kit (`scripts/retest`, HUMAN_TODO 6). Do these after the kit's run, in the test account, in this order. About 20 minutes without part 5.

**First, make the files these steps use** (2 minutes):

```powershell
powershell -ExecutionPolicy Bypass -File C:\Users\Public\synclone-retest-kit\retest.ps1 -PrepareManual
```

It makes a folder `_retest-manual` in each test drive and prints which file shows which icon. Every step below names its files; they are in `D:\Synclone\Drime_synclone-test\_retest-manual` and `D:\Synclone\OneDrive_synclone-test\_retest-manual`. If a file does not show the icon a step asks for, right-click it and choose **Free up space** (for the cloud icon) before you start the step.

When you are done with parts 1 to 3: `retest.ps1 -RemoveManual`.

Write down for each step: OK, or what you saw instead.

## 1. Explorer (either drive; do it on Drime, and on OneDrive if you have time)

**1a. Home downloads nothing.**
Must show the cloud icon first: `home picture.png`.
1. Double-click `home picture.png`. It opens (and now has the outlined check). Close the viewer.
2. Right-click it, **Free up space**. It shows the cloud icon again.
3. Close **every** Explorer window. Open one new Explorer window on **Home** and wait a minute.
4. Open the folder again: `home picture.png` still has the cloud icon. Tray, Recent activity: no "Downloaded" line for it since step 2 (a line "Not downloaded: File Explorer wanted a preview of home picture.png" is fine).
5. Do steps 3 and 4 twice more, once with Home set to Large icons.

**1b. Send to, Compressed (zipped) folder.**
Must show the cloud icon first: `zip one.txt`.
1. Right-click `zip one.txt`, **Show more options**, **Send to**, **Compressed (zipped) folder**.
2. A zip appears beside it, with no error (not "Error 0x8007018B"). Open the zip: the text file inside reads "The first file to zip. If you can read this inside the zip, it worked."
3. `zip one.txt` now has the outlined check. Recent activity: its "Downloaded" line, opened, says "for the file selected in a File Explorer window".

**1c. Two files and a picture at once.**
Must show the cloud icon first: `zip two.txt` and `zip picture.png`.
1. Select both, right-click, **Show more options**, **Send to**, **Compressed (zipped) folder**. The zip holds both; the picture inside opens.

**1d. Windows 11's own Compress to.**
Must show the cloud icon first: `compress to.txt`.
1. Right-click `compress to.txt`, **Compress to**, **ZIP file**. A zip appears, no error, and the file inside reads "For Windows 11's own Compress to > ZIP file."

**1e. Home once more.** Repeat step 1a once (free `home picture.png` first if it is not cloud-only): still no download.

Delete the zips you made (they are inside `_retest-manual`; `-RemoveManual` removes them too).

## 2. Drime's website editor (Drime only; the kit cannot use the website)

No file needs the cloud icon here: both must show the **outlined check** first: `editor same size.txt` and `editor conflict.txt` (each reads `cloud edit here`).

**2a. A same-size edit made in the website's editor arrives.**
1. On Drime's website open `_synclone-test/_retest-manual/editor same size.txt` in the **built-in editor**. Change `here` to `HERE` (same length). Save.
2. With the folder open in Explorer, within a minute (or after tray, the drive, **Refresh**) the file on the PC reads `cloud edit HERE`. Recent activity has **one** "Downloaded" line for it and no conflict.

**2b. The same while this PC has an unsaved-to-cloud edit: a conflict copy, and the website keeps its own version.**
1. Tray, the Drime drive, **Pause**.
2. Open `editor conflict.txt` in Notepad, change it to `local edit here` (same length), save, close.
3. On the website open `editor conflict.txt` in the built-in editor, change `here` to `HERE`, save.
4. Tray, the Drime drive, **Resume**.
5. Result: `editor conflict.txt` reads `cloud edit HERE`; beside it is `editor conflict (conflict - <this PC> <time>).txt` reading `local edit here`; the tray says Conflicts (1); on the website `editor conflict.txt` still shows **the website's** text, not yours.
6. Delete the conflict copy. Conflicts goes back to 0 and the copy does not come back.

## 3. How things look (either drive)

Must show first: `look cloud only.txt` the **cloud icon**; `look on this device.txt` the **outlined check**; `look always kept.txt` the **solid check**.
1. The three icons are as named, in Details and in Large icons.
2. Copy any file into `_retest-manual`: it shows the sync arrows, then the outlined check.
3. The tray icon and its menu: the headline says "Up to date"; each drive's submenu has Open folder, Refresh, Pause, Details and Disconnect; Trash, Conflicts and Recent activity open their windows, and the windows read well (no cut-off text, no raw error text, drive names on activity lines).
4. The Explorer navigation pane has one "Synclone" entry with the app's icon.
5. If the tray's headline says "Attention needed": click it. "What needs attention" shows its **Close** button at the bottom edge of the window without scrolling, however many items it lists.

Now run `retest.ps1 -RemoveManual`.

## 4. Windows Security

1. Windows Security, **Virus & threat protection**, **Protection history**: nothing about Synclone, rclone or the installer since the install.

## 5. Installer and sign-in (only when the installer or the wizard changed, and before a release)

The kit's `installer-check.ps1` already walks the copy installed just for you: the new build over the running copy, and with `-AlsoUninstall` an uninstall that keeps settings and a new install. What is left:

**5a. How the installer's pages look.** While `installer-check.ps1` runs, watch the pages go by (it presses the buttons): no cut-off text, the right name and version, no SmartScreen or browser warning when you downloaded and started the installer.

**5b. Uninstall with the box ticked.** No file needs any icon. Settings, Apps, Installed apps, Synclone, **Uninstall**; tick **Also delete settings and sync history**; Uninstall. Afterwards: `%LOCALAPPDATA%\Synclone` is gone (or holds only `Recovered`); `D:\Synclone` is an ordinary folder with the files that were on this device, and no cloud-only files; the navigation pane has no Synclone entry after Explorer restarts.

**5c. A copy for everyone, and the administrator prompt.** Run the installer, choose **Anyone who uses this computer**: exactly one administrator prompt; it installs in `C:\Program Files\Synclone`; Synclone starts as you, not as administrator (Task Manager, Details, "Elevated": No). Then, from the administrator's account while the test account's Synclone is running: uninstall from Settings. The end message lists the test account's folder as released; in the test account the Synclone folder opens as an ordinary folder.

**5d. Browser sign-in and the wizard.** After 5b the test drives are gone, so connect them again by hand, which is the check: tray, **Add cloud storage**; the first step asks where the Synclone folder goes (choose `D:\Synclone`); OneDrive, "Sign in with your browser", approve in the browser, choose the one folder `_synclone-test`, keep the name `OneDrive_synclone-test`, Finish. Then Drime with its token, folder `_synclone-test`, name `Drime_synclone-test`. Each drive's folder opens in Explorer with cloud icons only; nothing downloads by itself.

Then the kit can run again.
