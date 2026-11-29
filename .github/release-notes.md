**Early alpha for Windows 10 (22H2) and Windows 11.** Synclone works, but it is new. Try it on a test folder before trusting it with files that matter. See the [README](https://github.com/seantoler/Synclone#readme) for the full guide.

### Install

1. Download `Synclone-…-windows-x64-setup.exe` below. Optionally, check it against the `.sha256` file: in PowerShell, `Get-FileHash .\Synclone-…-setup.exe` should show the same value.
2. Run it. The installer is not signed yet, so Windows SmartScreen says "Windows protected your PC": click **More info**, then **Run anyway**. It installs for your user only, without administrator rights.
3. Synclone starts in the system tray, and "Add cloud storage" opens. Pick a service and sign in. Choose **Just one folder** and pick a test folder to start with.

### Google Drive sign-in

Google has not finished reviewing Synclone yet. After you sign in, Google shows **"Google hasn't verified this app"**: click **Advanced**, then **Go to Synclone (unsafe)**, then allow access. Until the review is done, Synclone's Google sign-in is limited to 100 people in total.

### Good to know

- Deleting a file in the Synclone folder does **not** delete it from the cloud. It waits in Synclone's Trash (tray menu) until you choose "Empty trash and delete from cloud". Emptying uses the service's own trash where it has one.
- Uninstalling keeps every file you downloaded, as ordinary files, and never deletes anything in the cloud. It does not touch your rclone configuration either.
- Report problems at https://github.com/seantoler/Synclone/issues.

Built on [rclone](https://rclone.org) (bundled, MIT). Not affiliated with the rclone project or with odrive.
