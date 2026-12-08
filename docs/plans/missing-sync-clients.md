# Services where Synclone could be the missing sync client

A plan, not a feature. "Missing" means: the service has no client of its own that shows every file in Explorer (or Finder) without downloading it and fetches a file when it is opened. Whether a service has one was looked up on its public pages on 2026-12-08 and not tried; where the pages were unclear this says so. Nothing here has been tested with Synclone except Drime.

What Synclone needs from a service is in [PROVIDERS.md](../PROVIDERS.md); the facts per storage type are in [PROVIDER_AUDIT.md](../PROVIDER_AUDIT.md).

| Service | What exists today | How Synclone would tell changes | What it needs before Synclone can recommend it |
| --- | --- | --- | --- |
| **Drime** | No desktop client with files on demand. | By asking Drime which content a file holds (done, D-048). | Done; in each retest. |
| **Koofr** | A sync folder (everything downloaded) and a WebDAV network drive; no files on demand found. | By content (MD5), kept times. | A test account and one retest round with the kit. Renames and folder renames are done by the service, so nothing else is expected. |
| **Jottacloud** | A sync folder and backup; its pages describe selective sync, not files on demand (unclear for the newest client). | By content (MD5). | A test account; its sign-in is a personal login token, so the wizard needs a paste-a-token step like Drime's. |
| **MEGA** | A two-way sync client; no files on demand found. | By reading back when in doubt (no checksum, own times). | The most work: two files may share a name, and reading back is costly on large files. Needs a look at whether MEGA's own API offers a content fingerprint, as Drime's does. |
| **Hetzner Storage Box**, **rsync.net** and other SFTP or SMB space | No client; the provider gives protocols (SFTP, SMB, WebDAV, FTP). | By size and modified time over SFTP or SMB. | A wizard step for a server address, a user and a password or key, in plain words. An automated test against a local SFTP server (rclone can serve one, like the WebDAV test). |
| **A NAS** (Synology, QNAP, TrueNAS) over SMB or SFTP | Vendors have their own sync tools, mostly without files on demand on Windows. | By size and modified time. | The same wizard step. |
| **Any WebDAV server** that is not Nextcloud or ownCloud (Fastmail files, a web host's storage, a NAS over WebDAV) | No client; Nextcloud and ownCloud have their own with files on demand. | Depends on the server: see [webdav.md](webdav.md). | The WebDAV plan. |
| **Backblaze B2**, **Wasabi**, **Cloudflare R2**, **MinIO** and other object storage | No official client with files on demand; third-party mounts exist (Mountain Duck, ExpanDrive, NetDrive). | By content (MD5 or SHA-1), except large multi-part uploads on S3. | Honest limits first: renames are copies, a renamed folder is copied file by file, empty folders vanish. Synclone would have to warn before a large rename and keep empty folders alive itself. A wizard step for keys, a region and a bucket. An automated test against a local S3 server. |
| **File hosters**: 1Fichier, Pixeldrain, Gofile, put.io, premiumize.me | Web and upload tools only. | Mixed: Pixeldrain and Gofile by content; the others by reading back or by a weak checksum. | Low priority: duplicate names (1Fichier, Gofile, put.io) and files the service may remove. Pixeldrain is the clean one. |

Left out on purpose: services whose own client already has files on demand on Windows (OneDrive, Google Drive, Dropbox, Box, pCloud's drive, Proton Drive, Nextcloud, ownCloud, Seafile's SeaDrive, Zoho WorkDrive). Synclone still helps there when someone wants several services in one folder, or macOS and Windows alike, but it is not the missing client.

## Order suggested

1. **Koofr**: nothing in the way but an account and a retest.
2. **SFTP and SMB**: one wizard step serves many providers and every NAS; cheap to test automatically.
3. **WebDAV**: after its plan.
4. **Object storage**: after the limits above have warnings.
5. **MEGA**: only if its API can name a file's content.
