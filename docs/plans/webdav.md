# WebDAV: a plan

Not built. This says what goes wrong with WebDAV today, what Synclone needs from a server, how the wizard should ask which kind of server it is, and how to test it without any account.

## What goes wrong

WebDAV is a protocol, not a service. Two servers that both speak it can differ in everything Synclone relies on, and rclone has to be told which kind it is talking to (its `vendor` setting). Measured with the rclone Synclone ships, against one and the same server (rclone's own WebDAV server on this computer; `crates/synclone-rclone/tests/webdav.rs`):

| Told the server is | Checksums | File times | How Synclone would tell changes |
| --- | --- | --- | --- |
| "other" (rclone's default when nothing is chosen) | none | not kept: the time is the upload's | by size, reading the file back when its time changes |
| "rclone" | none with this server | kept, to the second | by size and modified time |
| "owncloud" | MD5 and SHA-1 | kept, to the second | by content |
| "nextcloud" | refused: the address must be the server's `/dav/files/<user>` address | | |

So the same files on the same server are compared three different ways depending on one setting, and a wrong setting is not an error: it is a drive that works and quietly uses the weakest method, re-reading files whenever their time moves. The other way round can be worse: told that a plain server is ownCloud, rclone asks for things only ownCloud has, and what a server that lacks them answers is up to that server.

Other things that go wrong:

- **The address.** Nextcloud wants `https://host/remote.php/dav/files/USER/`, ownCloud `https://host/remote.php/webdav/`, others anything at all. People paste the address of the website instead.
- **Passwords.** Nextcloud and ownCloud with two-factor sign-in need an app password; a normal password fails with a plain "401". SharePoint over WebDAV needs cookies or NTLM.
- **No file IDs** through rclone's WebDAV: Synclone cannot follow a file through a rename made on the server by its ID, so such a rename may be seen as a delete and a new file (a re-download for a file that is on this computer).
- **Server limits.** Upload size limits and timeouts on large files behind proxies; Nextcloud's chunked upload only on its own address.
- **Empty files and odd names** on some servers (rclone has per-vendor workarounds; "other" has none).

## What Synclone needs

1. To know the kind of server before the drive is made, so that checksums and kept times are used where they exist.
2. For "other" servers: nothing more than it has now. Since D-050 a drive with no checksum and no kept times is compared by size and by reading back when in doubt, which is safe on any server.
3. A check at connect: after the drive is made, read what the server reports (Synclone already does, and shows "How changes are told" in the drive's details). If the answer is the weakest method although the person chose Nextcloud or ownCloud, say so and offer to go back.
4. A plain message for the common failures: wrong address (404 or a web page instead of WebDAV), wrong password (401), app password needed.

## How the wizard should ask

Today WebDAV is reachable only through the wizard's list of all storage types, which asks rclone's own questions in rclone's words ("vendor", "bearer_token"). Proposed, as its own entry "A WebDAV server":

1. **"Which kind of server is it?"** Nextcloud / ownCloud / Fastmail / Another WebDAV server. (SharePoint is left to OneDrive, which is how a person should connect it.) One line under each: "Another WebDAV server: works with any server; Synclone may need to re-read files to see changes."
2. **"Server address."** For Nextcloud and ownCloud, ask for the website's address and the user name, and build the WebDAV address from them; show it. For others, ask for the full address.
3. **"User name and password."** For Nextcloud and ownCloud: "If you sign in with a second step, make an app password in your account's security settings and paste it here."
4. **Try it** before the folder step: list the top folder. On failure, the plain message from the list above and the same form again; no half-made drive is left.
5. **Guess, and say so.** If the person chose "Another WebDAV server" and the server answers like Nextcloud or ownCloud (their status page, or their headers), offer: "This looks like Nextcloud. Use that instead? Synclone can then compare files without re-reading them."
6. Then the usual steps: which folder, the name, Finish.

The storage type list for experts stays as it is.

## How to test it automatically

**`rclone serve webdav` gives a usable test server.** It needs no account and no network beyond this computer, starts in under a second, and the same rclone binary is already fetched for the tests. Reached as "other" it behaves like a plain server (no checksums, upload times); reached as "owncloud" it reports checksums and keeps times. That covers both ends of what a real server can be.

- **Done, as a first test** (`the_vendor_setting_decides_what_a_webdav_server_can_tell`): through the real rclone, the two settings report what the table above says, an uploaded file from 2001 keeps its time only as "owncloud", and a rename is done by the server under both.
- **Next, cheap:** the retest kit's local mode with one of its two drives on this server instead of a folder. The kit's checks then run end to end over WebDAV, in CI, including the read-back method on a real protocol. One option for the kit, a few lines to start the server.
- **Then:** the engine's layer 2 tests against it for the cases WebDAV makes different: a rename on the server (no IDs: delete and new file), a file replaced on the server within the same second.
- **Not covered by this server:** real Nextcloud behaviour (its chunked upload, its address rules, app passwords), server limits, slow networks. For those: a Nextcloud container in CI is possible on Linux runners only, which do not run Synclone's Windows provider; the realistic check is a person with a Nextcloud account and the retest kit.

## Not decided here

Whether WebDAV should be offered in the first screen of the wizard or stay under "Other" until someone has run the kit against a real Nextcloud. This plan assumes the second.
