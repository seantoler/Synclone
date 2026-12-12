**Early alpha for Windows 11.** Synclone works, but it is new. Try it on a test folder before trusting it with files that matter. See the [README](https://github.com/seantoler/Synclone#readme) for the full guide.

Tested on Windows 11 with OneDrive (personal), Google Drive and Drime. Other services rclone supports should work but have not been tested; the README lists them. Windows 10 (22H2) should work but has not been tested either.

### What's new in 0.1.0-alpha.2

- **Progress.** While a file is uploading or downloading, the tray shows what is moving, for example "Uploading 2 files · Audiobook.m4b 42% of 3.9 GB". Recent activity lists the files moving now at the top, and `synclonectl status` lists each one.
- **Remove a drive.** *Remove…* in a drive's tray menu (and in its Details) takes the drive away for good. Nothing in the cloud is changed or deleted. Before anything is removed, Synclone lists any files that are not in the cloud yet: you can stop there, or keep them, and they are copied to the *Recovered* folder first. Downloaded files then go to the Windows Recycle Bin, never deleted outright. *Disconnect* still works as before.
- **The account each drive is signed in to.** Each drive's tray menu and Details now say "Signed in as …", so two accounts on the same service can be told apart.
- **Fixed: a file renamed onto the name of a file just deleted** could stay on this PC with sync arrows and never reach the cloud ([#31](https://github.com/seantoler/Synclone/issues/31)). Nothing was lost, but the file was not uploaded. It is now, and quick renames in a row are handled in order.
- **Fixed: Synclone stopped answering during a very large upload to Drime.** For a few seconds the tray and the service did not respond while a multi-gigabyte file was being checked. The checking now runs apart, and the service answers throughout.
- **Fixed: a large file could be uploaded twice.** If Synclone looked at a file just as the program writing it finished, the upload could start from the unfinished file and then run again in full. It now waits until the file holds still.
- **Fixed: OneDrive's Personal Vault filled the log.** On a drive for a whole OneDrive, the locked Personal Vault cannot be listed. Synclone now notes that once and stops asking until the vault changes. An empty vault is not mentioned at all; one with files in it is mentioned once in Recent activity.

### Install or upgrade

1. Download `Synclone-…-windows-x64-setup.exe` below. Optionally, check it against the `.sha256` file: in PowerShell, `Get-FileHash .\Synclone-…-setup.exe` should show the same value.
2. Run it. To upgrade, run it over 0.1.0-alpha.1: Synclone is closed and replaced, and your drives, files and settings stay as they were. The installer is signed by Sean Toler. Because the signature is new, Windows SmartScreen may still say "Windows protected your PC": click **More info**, check the publisher says Sean Toler, then click **Run anyway**. By default it installs for your user only, without administrator rights.
3. On a new install, Synclone starts in the system tray, and "Add cloud storage" opens. Pick a service and sign in. Choose **Just one folder** and pick a test folder to start with.

### Google Drive sign-in

Google has not finished reviewing Synclone yet. After you sign in, Google shows **"Google hasn't verified this app"**: click **Advanced**, then **Go to Synclone (unsafe)**, then allow access. Until the review is done, Synclone's Google sign-in is limited to 100 people in total.

### Known behaviours

- **File Explorer's copy dialog sits at 0% while a cloud-only file downloads.** When you copy or open a file that is only in the cloud, Windows waits for the whole file before the copy starts. Explorer's dialog shows 0% for the time of the download, then finishes within seconds. Synclone's tray shows the download's real progress meanwhile.
- **File Explorer says "8.00 GB" remaining for a 4 GB file.** In that dialog (under *More details*), the remaining size for a cloud-only file starts at twice the file's size: 8.00 GB for a 4 GB file, 2.00 GB for a 1 GB file. Windows counts the download into the Synclone folder and the copy to the destination as two amounts. Synclone tells Windows the file's real size, and the copy is the real size. Microsoft's own OneDrive shows the same doubling. The figure stays there during the download and falls in the last seconds of the copy.
- More are listed in the [README](https://github.com/seantoler/Synclone#known-behaviours).

### Good to know

- Deleting a file in the Synclone folder does **not** delete it from the cloud. It waits in Synclone's Trash (tray menu) until you choose to delete it from the cloud there. Emptying uses the service's own trash where it has one.
- Uninstalling keeps every file you downloaded, as ordinary files, and never deletes anything in the cloud. It does not touch your rclone configuration either.
- Report problems at https://github.com/seantoler/Synclone/issues.

Built on [rclone](https://rclone.org) (bundled, MIT). Not affiliated with the rclone project or with odrive.
