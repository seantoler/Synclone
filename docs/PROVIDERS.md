# Which cloud services work with Synclone

Synclone reaches every service through rclone, so in principle it can connect anything rclone can (the wizard's "Other" list). In practice a synced folder asks more of a service than a file copy does: Synclone has to tell a changed file from an unchanged one without downloading it, follow renames, and never mistake the service's own housekeeping for an edit. This page says where each service stands.

**Only two services have been tested by a person, on Windows: OneDrive and Drime.** Everything else on this page is what rclone's own tests measured about the service, plus reasoning. Nobody has run Synclone against those services. If you try one, start with one test folder and keep other copies of the files.

The full table, one row per storage type, is [PROVIDER_AUDIT.md](PROVIDER_AUDIT.md). It is generated from the rclone version Synclone ships (`scripts/provider-audit.py`) and says for each column where the fact comes from.

## How Synclone tells that a file changed

Synclone decides this per drive when you connect it, from what the service reports, and shows it in the drive's **Details…** window under "How changes are told":

1. **By content.** The service reports a checksum of each file. Best: a change is never missed and never imagined.
2. **By size and modified time.** No checksum, but the service keeps the time a file is given. Reliable in practice; the one thing it cannot see is a file replaced by another of exactly the same size and time.
3. **By size, and by reading the file back when its time changes.** No checksum, and the service sets file times itself, so a new time may mean an edit or nothing at all. Synclone then reads the cloud's copy and compares it with what it last synced before it treats the file as changed or as unchanged. Safe, but it uses more data: expect a download's worth of traffic whenever the service restamps a file. (Drime is of this kind, with one advantage: it can be asked which content a file holds, so nothing is read back.)

## Tested

| Service | How changes are told | Notes |
| --- | --- | --- |
| **OneDrive** (personal) | By content | Retested by the owner each build. Work and school accounts are compared by size and time, because SharePoint rewrites Office files after upload. |
| **Drime** | By size, asking Drime which content a file holds | Retested by the owner each build. |
| **Google Drive** | By content | A priority service, built and tested against a stand-in; **its first retest on a real account is still to come**. Google Docs, Sheets and Slides are not ordinary files. |

## Should work, not tested

Services with what a synced folder needs: a checksum or kept file times, and renames done by the service. Not one of them has been tried with Synclone.

By content: **Box**, **Dropbox**, **pCloud**, **Jottacloud**, **Koofr** (and Digi Storage), **HiDrive**, **Yandex Disk**, **Mail.ru Cloud**, **OpenDrive**, **Filen**, **Files.com**, **kDrive**, **Pixeldrain**, **Dosya**, **PikPak**, **Huawei Drive**.

By size and modified time: **SFTP**, **FTP**, **SMB** (a NAS or a Windows share), **Azure Files**, **HDFS**, **Quatrix**.

Things to know:

- On every service Synclone finds changes made elsewhere by looking: every few minutes, and sooner when you open a folder. Some services can announce changes (Box, Dropbox, pCloud, Pixeldrain, Huawei Drive, and OneDrive and Google Drive); Synclone does not use that yet.
- SFTP, FTP and SMB servers differ. Synclone asks each one when you connect it; an FTP server that cannot keep file times is handled the third way above.
- PikPak and kDrive report no checksum for some files; those files are compared the next way down.

## Needs care

These can be connected, but something about the service does not fit a synced folder well. Read the reason before trusting one with files that matter.

| Services | Why |
| --- | --- |
| **MEGA**, **Seafile**, **Zoho WorkDrive**, **SugarSync**, **premiumize.me**, **Internxt**, **FileLu**, **Shade** | No checksum and the service sets file times itself: changes are told the third way, by reading files back when in doubt. Correct, but it can use a lot of data. |
| **MEGA**, **1Fichier**, **Gofile**, **put.io**, **Uloz.to** (and Google Drive) | The service allows two files with the same name in one folder; a folder on a computer does not. Synclone shows one of them. |
| **Amazon S3 and services like it** (Wasabi, Cloudflare R2, MinIO and others), **Backblaze B2**, **Azure Blob Storage**, **Google Cloud Storage**, **OpenStack Swift**, **Oracle Object Storage**, **Storj**, **QingStor** | Object storage has no real folders and no rename: an empty folder is not kept, and renaming a file or a folder means copying everything in it and deleting the old copies. Fine for archives that seldom change; slow and costly for a working folder with large files. |
| **WebDAV** (Nextcloud, ownCloud, and any other WebDAV server) | It depends entirely on the server, and on telling Synclone which kind it is. See [the WebDAV plan](plans/webdav.md). |
| **Proton Drive**, **File Fabric**, **Citrix ShareFile**, **iCloud Drive** | rclone itself rates its support for these as experimental or has no test account for them. iCloud Drive's sign-in needs a code from an Apple device and expires. |
| **Internxt** | The service cannot rename a file for Synclone: a rename here is an upload under the new name and a delete of the old one. |

## Not a place for a synced folder

rclone can talk to these, but they are not somewhere to keep a working folder: **Google Photos** (a photo library: files are re-encoded and cannot be changed in place), **Internet Archive**, **Cloudinary** and **ImageKit** (publishing and image delivery), **HTTP** and **DOI** (read-only), **Linkbox**, **Sia**, **Akamai NetStorage**, and rclone's own **memory** and **local** types.

## Storage that wraps other storage

rclone can stack storage on storage: **crypt** (encrypts another one), **alias** (a short name for a folder), **union** and **combine** (several shown as one), **chunker**, **compress**, **hasher**. Synclone connects these if they are already set up in rclone and asks rclone what the combination can do. What Synclone knows about the service underneath is not applied through a wrapper: an encrypted Drime, for instance, is handled the third way, reading back when in doubt, not by asking Drime.

## Where Synclone could be the missing client

Some services have no client that shows files in Explorer or Finder without downloading them. Those are the ones Synclone could serve best; the list and what each needs is in [plans/missing-sync-clients.md](plans/missing-sync-clients.md).
