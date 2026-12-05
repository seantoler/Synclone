# Decisions

Each entry: the decision, then one paragraph of reasoning. Newest last. `VERIFY` items from PLAN.md are resolved here with what was observed.

## D-001 Name: Synclone; crate and binary names

The app is called **Synclone** (owner's choice, replacing the "CloudFolders" placeholder in PLAN.md). The name lives in `synclone_core::APP_NAME` / `APP_ID`. The plan's `cf-*` crate prefix became `synclone-*`, `cfctl` became `synclonectl`, `.cfstub` became `.sclstub` and `CF_LIVE_TEST_REMOTES` became `SYNCLONE_LIVE_TEST_REMOTES`. The CLI is `synclonectl` rather than `synclone` because the tray app's executable will be `Synclone`/`Synclone.exe`, and on case-insensitive file systems (Windows, default macOS) both would collide in one install directory.

## D-002 rclone pinned at v1.76.0, checksums committed

`scripts/fetch-rclone` downloads `rclone-v1.76.0-<os>-<arch>.zip` from GitHub releases and verifies it against SHA-256 values committed in `scripts/rclone-checksums.txt` (copied from the release's `SHA256SUMS`, which is PGP-signed by the rclone team). The checksums are not fetched at run time, so a compromised release page cannot silently change the binary. v1.76.0 is the newest release on 2026-11-27 and satisfies the plan's ≥ 1.73 requirement (Drime). Tests find the binary via `SYNCLONE_RCLONE` or `vendor/rclone/<os>-<arch>/`. rclone on `PATH` is not used: the app ships a known build.

## D-003 VERIFY (§2.5): rc endpoints, auth, `--rc-serve` Range, async jobs

Checked against a running `rclone rcd` v1.76.0 with `rc/list` and direct calls:

- Every endpoint listed in §2.5 exists: `config/listremotes`, `config/get`, `config/create`, `config/update`, `config/delete`, `config/providers`, `operations/list`, `operations/stat`, `operations/copyfile`, `operations/movefile`, `operations/deletefile`, `operations/mkdir`, `operations/rmdir`, `operations/purge`, `operations/about`, `core/stats`, `core/version`, `job/status`, `job/stop`. Also used: `operations/fsinfo`, `operations/hashsumfile`, `core/bwlimit`, `core/quit`, `config/paths`, and the new `config/oauthstatus` / `config/oauthstop`.
- With `--rc-user/--rc-pass` set, every rc path (including `core/command`, which runs OS commands) and every `--rc-serve` object URL answers 401 without the login or with a wrong password. Covered by the test `rc_is_unreachable_without_credentials`.
- `--rc-serve` serves objects at `/[remote:]/path` with `Accept-Ranges: bytes`; a `Range: bytes=10-19` request returned `206 Partial Content` with the right 10 bytes and `Content-Range: bytes 10-19/100000`. So streaming, ranged hydration is possible for the Windows provider (Phase 4).
- `_async=true` returns `{"jobid": N}`; `job/status` reports `finished`, `success`, `error` and `output` (the synchronous result). All long calls (copy, move, delete, purge, recursive list, hashsum, config create/update) go through async jobs, so HTTP timeouts never cut off a transfer (Nimbus #180).
- `operations/stat` on a missing path returns `{"item": null}`; under a missing directory it can return a "directory not found" error, which the client also maps to `None`. `operations/deletefile` on a missing object returns HTTP 404 `object not found`.
- `operations/list` with `showHash` but no `hashTypes` computes every hash rclone knows (14 on the local backend). The client always names the hash types it wants.

## D-004 rclone launch details

`rclone rcd --rc-addr 127.0.0.1:<random free port> --rc-serve --ask-password=false`, with the login passed as `RCLONE_RC_USER` / `RCLONE_RC_PASS` environment variables (never on the command line, so it does not show in process lists) and `RCLONE_RC_NO_AUTH` removed from the inherited environment. The username and a 32-character password are random per launch. The supervisor restarts rclone on the same port and login after 1 s, 5 s, 15 s, then every 60 s. On Linux the child gets `PR_SET_PDEATHSIG` so a killed daemon does not leave rclone behind; Windows will use a job object in Phase 4, as OpenCfDrive does. The HTTP client never uses a proxy for 127.0.0.1.

## D-005 Sign-in (OAuth) uses rclone's non-interactive config protocol

`config/create` with `opt.nonInteractive=true` returns one question at a time (`State`, `Option`). Synclone answers known questions itself, uses rclone's default for the rest where there is one, and asks the user otherwise; it continues with `config/update` + `opt.continue/state/result`. Answering `config_is_local=true` makes rclone start its local OAuth server (127.0.0.1:53682) and block until the browser flow ends. That call runs as an async job while `config/oauthstatus` is polled for `authUrl`, which the UI opens in the browser. `config/oauthstop` cancels (the job then fails with "oauth authentication was cancelled"). On any failure, cancel or timeout (10 min) the half-made remote is deleted with `config/delete`. Verified live with the `drive` backend (up to the browser step) and with the mock for the full approve/deny/timeout state machine.

## D-006 What Synclone reuses from OpenCfDrive

OpenCfDrive (github.com/dkgs2000/OpenCfDrive, MIT, .NET, studied at commit 03f2d03) is credited in the README and in `THIRD-PARTY-NOTICES.md`. No code is copied verbatim (different language); these designs are adapted:

- **rclone process:** `rclone rcd --rc-serve` on a free 127.0.0.1 port with a random login in environment variables, strip `RCLONE_RC_NO_AUTH`, wait for `core/version`, restart on the same port and login with growing delays (`RcloneDaemon.cs`).
- **Addressing:** always pass a remote's root (`remote:`) as `fs` and the sub-path as `remote`, never a sub-path as the fs root. A sub-path root makes rclone probe it as a file first, which breaks on some WebDAV servers behind TLS proxies (their `docs/architecture.md`).
- **Listing:** `recurse` must go in `opt`, not top level; ask for no MIME types; name hash types explicitly.
- **Version comparison:** size first, then the remote's own hash when both sides have the same type, else modification time within the remote's precision (at least 1 s). Hash beats time. A remote that cannot set times (`Precision` = `ModTimeNotSupported`) never matches on time. Preferred hash order sha1, md5, sha256; no hash when `SlowHash` (local, SFTP). (`RemoteCapabilities.cs`, `FileVersions.cs`.)
- **Remote capabilities:** read `operations/fsinfo` once per drive (hashes, precision, `SlowHash`, `SlowModTime`, `CanHaveEmptyDirectories`).
- **Baselines:** store the server's post-upload `stat` as the remote baseline (servers re-stamp times), and keep a separate local baseline (size, mtime) taken before the upload starts, so a write during the upload still reads as an edit next time.
- **Safety checks:** stat the server right before every upload and every delete; re-check the local file right before replacing it. Hash the local file (`operations/hashsumfile`) only to rule out a false conflict. Never infer remote deletes from a missing local file at startup. If a listing fails, keep the cache and delete nothing. Treat "object not found" on delete as done (idempotent).
- **Conflicts:** server keeps the name; the local version becomes a conflict copy uploaded as a new file; names are truncated to fit 255 bytes without splitting a character; numbered suffixes on collision.
- **Folder deletes:** delete only what was seen (OpenCfDrive deletes known files and then removes the folder only if empty). Synclone applies the same rule when emptying a folder from the trash queue (D-015).
- **Echo suppression:** don't treat the engine's own writes as user edits.

Not adopted, because the plan or their own weaknesses argue against it:

- `operations/uploadfile` (multipart HTTP upload of the bytes). Synclone uses `operations/copyfile` from the local path, so rclone reads the file itself, with its chunking and retries for multi-GB audiobooks (§4.4).
- Dropping failed steps. OpenCfDrive marks a step complete even when it fails. Synclone's `ops` journal keeps failures with backoff (§2.6).
- Their missing temp-file ignore list.
- Path-only identity. Synclone detects remote renames by ID (§4.3).

## D-007 Google Drive's shared client ID is being retired during 2026

rclone v1.76.0's Drive config asks `config_shared_client_id` with the warning "rclone's shared Google Drive client_id is being retired and will stop working during 2026". For now the wizard answers "yes" so sign-in works out of the box, and the Drive form exposes `client_id` / `client_secret` under Advanced. Before the public release the project needs its own Google OAuth client (verified app, Drive scope). That is a human task, recorded in HUMAN_TODO.md.

## D-008 Unsafe options are rejected at creation

`hard_delete=true` (OneDrive, Drime and others) and `use_trash=false` (Drive) are refused by `config_flow::check_parameters` before rclone is called (§6.4 precedence rule). Emptying the trash then always uses the provider's own trash where it has one (§4.6).

## D-009 Async runtime and HTTP stack

The rclone client and engine are async (`tokio`), and the `RcloneApi` trait uses `async-trait` so it can be a trait object (`Arc<dyn RcloneApi>`), with the real client and the mock behind one type. HTTP is `reqwest` with no TLS features: the only server is rclone on 127.0.0.1.

## D-010 Engine shape: reconcile from current state, one path at a time

The engine has no in-memory sync state machine. Each `reconcile(path)` reads the last-synced baseline (DB), the local file (provider) and a fresh remote `stat`, then applies PLAN.md §5. Because every decision is re-derived, a reconcile is idempotent: repeating it after a crash is safe. Intent that can't be re-derived from state is journaled as its own op: `move` (local renames), `pin`, `hydrate` (user opened a placeholder), `empty_trash`, `list`. Finished ops are deleted, so the `ops` table holds only unfinished or failed work. Failures back off exponentially (×4 for rate limits) and end as `failed` rows shown to the user. A file that is open or still changing is a deferral, not a failure.

## D-011 Schema additions to PLAN.md §2.6

Additions to the plan's schema:

- `items`: `pinned`, a local baseline (`local_size`, `local_mtime`) separate from the remote baseline (`synced_*`), `unsyncable` (reason text), and `listed_at` for folders. A root row (`path = ''`) carries the root's pinned flag and listing time.
- `trash`: `size` and `note`.
- `ops`: `not_before` (debounce/backoff) and `updated_at`.
- `drives`: `state` (connected/disconnected), `imported`, the comparison rules from `fsinfo` (`hash_type`, `time_tolerance_ns`, `keeps_mod_times`), `poll_interval_secs`, `last_poll_at`, and `extra_options_json` for advanced mode later (§6.4).
- New table `activity` for "Recent activity".

Migrations are a list applied in order, tracked by `PRAGMA user_version`. The DB runs in WAL mode with a busy timeout.

## D-012 Transfers in Phases 0–3

Uploads use `operations/copyfile` from the file's local directory (D-006). Right before each upload the remote is re-stat'ed against the baseline. The local (size, mtime) is snapshotted before the transfer and becomes the baseline, so a write during the upload still counts as an edit. Downloads go to a staging folder via `copyfile`, are verified by size and (where the remote has one) hash, and are handed to `Provider::commit_download`. That call refuses if the local file changed since the decision. Streaming ranged hydration through `--rc-serve` (verified in D-003) is for the Windows provider in Phase 4, which needs `CfExecute` data transfer with progress.

## D-013 Conflict copies are copies, and reused after a crash

Rules 4 and 9:

1. Record a `conflicts` row.
2. Copy the local file to `name (conflict - <host> <YYYY-MM-DD HH.MM>).ext`.
3. Upload the copy as a new file.
4. Download the remote version over the original name (guarded by the local fingerprint).

Copying rather than renaming means a crash between steps leaves both versions on disk. On retry, an existing conflict copy with identical content is reused instead of making another. Open files are deferred; a file is never replaced while a program holds it.

## D-014 Emptying a trashed folder never deletes unseen data

A trashed folder stores a snapshot of every item beneath it. "Empty trash" lists the folder recursively first:

- If everything matches the snapshot, it uses `operations/purge` (the provider's trash where there is one).
- Otherwise it deletes only the files that are exactly as they were, keeps changed and new files, and restores them as placeholders with a note.

A trashed file that changed in the cloud is restored instead of deleted (rule 8 at empty time).

## D-015 Cases found by the property test

The property test found three real data-loss bugs, now fixed and covered by its regression seeds:

1. A local rename of a never-synced file onto a cloud path did a server-side `movefile` that overwrote the cloud file. Local moves now rename in the cloud only when the local item is that cloud object (synced, or still a placeholder) and the destination is free. Otherwise the cloud item reappears as a placeholder and the moved file is reconciled as new (keep both).
2. Following a cloud rename locally could overwrite a new local file at the destination. `relocate_local` never overwrites; it resets the destination's baseline so rule 9 keeps both. The stub provider's `rename_local` refuses to overwrite as a second barrier.

3. Found later by a macOS CI seed: a journaled local move whose source path, by the time it ran, held a different item's record (a cloud rename had moved a synced file's record there) treated the user's new file as that cloud file, moved it server-side and uploaded over it. The move op now records which item (ID, else synced version) was at the source when the user renamed it; if that changed, the cloud item stays where it is and the local file is reconciled as new. Named test: `local_move_whose_source_was_replaced_by_a_cloud_rename_keeps_both`.

Semantics settled on the way:

- Deleting a file and then saving a new file under the same name (how many editors save) is an edit of that file. It cancels the trash entry and uploads.
- Renaming a file onto a name that was just deleted replaces it.

## D-016 Indexing: breadth-first, one folder per call, deletions last

The crawler lists one folder at a time (`operations/list`, not recursive) and diffs it against the DB inside one transaction per folder. Memory is bounded by the largest folder plus the queue of folder paths. Measured with a counting allocator: peak extra Rust heap is under 256 KiB for both 10k and 100k items. SQLite's own allocations are outside that count; its page cache is capped by `cache_size`. Deletions are collected and applied only after the whole poll succeeds, so a failed listing deletes nothing.

Renames are matched by provider ID. An ID that shows up at a new path counts as a rename only if the old path is really gone, because Drive allows several parents. Recursive fast-list for ListR backends is postponed: it trades API calls for memory that grows with the tree, and the Phase 2 exit asks for bounded memory. It can be added per backend later.

The remote-ID lookup has to force its index (`INDEXED BY`). Without statistics SQLite chose a primary-key scan per new item, which made indexing quadratic.

## D-017 Test strategy for the engine

Layer 1–2 engine tests run against `MockRclone`, an in-memory remote with real local file I/O, call counting and fault injection, plus `StubProvider`. That covers one named test per §5 rule, 22 behaviour tests, and the 10,000-case property test (about 80 s on Linux). Real rclone is exercised end to end through the CLI tests (daemon + `rclone rcd` + `alias` remote onto a temp folder; a bare `local` remote would expose the whole disk), including SIGKILL of the daemon mid-upload. `PROPTEST_CASES` overrides the case count for quick local runs; CI runs the full 10,000.

## D-018 Daemon and IPC

The daemon is a library (`synclone-daemon`) with two entry points: the `synclone-daemon` binary and `synclonectl daemon`. IPC is JSON-RPC 2.0, one JSON object per line:

- Unix: a socket in the state directory (mode 0600). A stale socket is removed only if nothing answers on it.
- Windows: a named pipe `\\.\pipe\synclone-<user>` with remote clients rejected.

The rclone login never leaves the daemon. Every path is overridable by environment variables (`SYNCLONE_STATE_DIR`, `SYNCLONE_ROOT`, `SYNCLONE_SOCKET`, `SYNCLONE_RCLONE_CONFIG`, `SYNCLONE_RCLONE`, `SYNCLONE_RCLONE_ARGS`), which is how tests stay away from real files. Until Phases 4 and 6, the daemon uses the stub provider on every OS and scans for local changes every 5 s, because the stub has no watcher.

## D-019 VERIFY (§4.7) status

- **OneDrive for Business / SharePoint:** rclone documents that these may modify Office files on upload. Drives whose `drive_type` is `business` or `documentLibrary` therefore compare by size and time only (`hash_type = None`, set in `probe_drive`). Not yet confirmed against a live tenant; the live smoke test (HUMAN_TODO) covers it.
- **Google Docs:** not built on yet. The planned approach is Drive's `export_formats` link types (`url` on Windows, `webloc` on macOS) so Docs appear as read-only link files. rclone reports their size as -1, which the engine already treats as "unknown size". Confirming this needs a live Drive account (layer 4), so it stays open and nothing depends on it in Phases 0–3.

## D-020 Property-test model: what a placeholder stands for

The no-loss invariant exempts content the user overwrote on their own side. Writing over a placeholder overwrites the file that placeholder stands for. The model identifies that file by the version the engine last recorded at the path (matched by content hash), not by the model's own last view of the cloud. The difference showed up in a Windows CI seed (now kept in `property.proptest-regressions`), where the engine had uploaded and then freed a file without a poll in between. Neither this nor the earlier model fixes changed what counts as loss of data the user didn't overwrite.

## D-021 Phase 4 spike: `cloud-filter` 0.1.0, and what Windows actually does

The spike used `cloud-filter` 0.1.0 (MIT, Nov 2026, on `windows` 0.62) instead of raw `windows` bindings. It is no longer the stale 0.0.x the plan worried about. It wraps registration (WinRT and native), callbacks, tickets, placeholders, pin state, in-sync state and a `ReadDirectoryChangesW` watcher. The crate's MSRV is 1.93, so only `synclone-provider-windows` raises `rust-version`. A throwaway example on the Windows 11 PC observed:

- Registering a sync root under `target/` works. Windows refuses roots under `%TEMP%`, so layer 3 tests live in `target/tmp`.
- File attributes: a dehydrated file is `OFFLINE | RECALL_ON_DATA_ACCESS` (0x401000 among others), pinned is 0x80000 and unpinned is 0x100000. A partially populated folder also carries `RECALL_ON_DATA_ACCESS`. Hydration leaves the mtime as the placeholder's.
- Callbacks (fetch placeholders, delete, rename) fire only for other processes. The provider's own renames, deletes and enumerations raise none; the watcher still reports them. So the provider's own operations need no echo suppression on the callback side, and its scans never make Windows fill a folder.
- The sync root itself gets `FETCH_PLACEHOLDERS` first, so drive folders are served there as placeholders.
- A shell "send to Recycle Bin" of a placeholder folder arrives as DELETE, undelete, DELETE on the folder alone, with no per-child callbacks.
- `attrib +U` produces no dehydrate callback: the provider must free files itself.
- Handles: `CfConvertToPlaceholder` and metadata updates reject `CfOpenFileWithOplock` handles ("The handle is invalid"). An attribute-only Win32 handle works for convert, update and hydrate, but it also lets a dehydrate succeed while another program reads the file. Anything that drops content therefore uses an exclusive handle (read/write with no sharing, or an exclusive oplock handle); both fail while another program has the file open. Identity, metadata and in-sync changes use attribute-only handles, which never hydrate and never conflict.


VERIFY (§7 layer 3), settled 2026-11-28: GitHub's `windows-latest` runner supports the Cloud Files API. On the pull request's CI, all 10 layer 3 tests in `cloud_files.rs` ran and passed. The only skip was the opt-in 5 GB test. So layer 3 stays an ordinary CI test on Windows, with no gate.

## D-022 Windows layout and how user actions map to the engine

- **One sync root:** provider name `Synclone`, account `default`, display name `Synclone`, full hydration, full population, pinning allowed, no auto-dehydration. Explorer's navigation pane comes from the WinRT registration. A different account (`SYNCLONE_SYNC_ROOT_ACCOUNT`) gives tests their own root, so they never touch the user's.
- **Drive folders and subfolders:** each drive folder is an on-demand placeholder folder directly in the root. `FETCH_PLACEHOLDERS` is answered from the state DB. If the folder was never indexed, the callback emits `FolderEnumerated` and waits (up to 20 s) for the engine's listing; a second pass after completion adds anything indexed meanwhile. `is_populated` is "not a partial placeholder folder", so the engine creates placeholders only where Explorer has looked (§4.2).
- **Placeholder identity:** each placeholder's blob is `{d: drive, s: size, m: mtime}`. The DB stays the source of truth.
- **Deletes** are allowed locally. The `deleted` notification becomes `LocalDeleted`, and the engine queues the trash entry (§4.6). A drive folder deleted, or moved out of the root, is checked 1.5 s later (after the Recycle Bin's delete/undelete/delete); if it is gone, that is `DriveRootRemoved`.
- **Renames** inside a drive become `LocalRenamed`. A drive folder renamed to a usable name not used by another drive becomes `DriveRootRenamed`. Moving a placeholder or a folder out of its drive is refused, because it would arrive without content. A downloaded file may leave its drive: that is a delete there and a new file wherever it lands.
- **Pins:** a pin attribute change seen by the watcher (compared with the last one seen, and with the provider's own pin changes recorded first) becomes `PinRequested` (folders recursive, dehydrated files) or `FreeRequested`. Every other watcher path is `LocalModified`, and the engine re-derives what happened.
- **Dehydrate callbacks** (Storage Sense, other programs) are refused unless the file is marked unpinned by the user: downloads stay.

## D-023 Windows hydration: two paths into one placeholder

- **A program opens a placeholder:** `FETCH_DATA` streams the object from rclone's `--rc-serve` (`RcClient::open_read`) in 1 MiB chunks with `CfReportProviderProgress`, so Explorer shows native progress and the 60 s timeout never fires. If the cloud's size differs from the placeholder's, the open fails cleanly and the engine updates the placeholder (rule 1). Then a new `Hydrated` event tells the engine, which records a downloaded copy of the version on record without transferring again, and pins it. The provider has its own two-thread runtime and rc client, so hydration never waits for a free engine worker.
- **The engine downloads** (save to device, rule 2, conflicts): `copyfile` to staging as on every OS, with size and hash checks. `commit_download` then turns the target into a dehydrated placeholder with the new size and time. A downloaded copy is dropped only through an exclusive handle, after re-checking the fingerprint. The provider then calls `CfHydratePlaceholder`, and its own `FETCH_DATA` serves the staged file. Windows writes the content, and the file keeps its identity.
- **Marking in sync:** `set_state(Downloaded)` marks in sync only if the file still matches the engine's recorded fingerprint, so a write during an upload stays pending in Explorer as well. A file still open in another program is retried in the background.
- **Is it open:** a read open that shares only reading, with `FILE_FLAG_OPEN_NO_RECALL`. It fails with a sharing violation while anyone has the file open for writing. Placeholders are never opened.
- **Remote deletes (rule 6):** a downloaded copy is reverted to an ordinary file and sent to the Recycle Bin (`SHFileOperationW`, `FOF_ALLOWUNDO`). Placeholders are simply removed.

## D-024 Daemon provider selection

`SYNCLONE_PROVIDER` selects `native` (the Windows provider; the default on Windows) or `stub` (plain folders; the default elsewhere until Phase 6). The scan loop runs every 60 s with the native provider, as a safety net behind OS events, and every 5 s with the stub. The CLI end-to-end tests set `stub`: they assert the stub's plain folders and use `%TEMP%`, where Windows refuses sync roots. The Windows provider has its own layer 3 suite, and the Windows kill-and-restart test runs through the CLI.

## D-025 A rename runs alone on its paths

Found by the Windows layer 3 suite (about 1 run in 3). Windows reports a rename as a rename (the move op) and, through the watcher, as a change at the old and new names (reconcile ops). `run_due` runs one batch concurrently with only same-path deduplication. A reconcile of the old name could start while the move op was already `running`. `pending_move_involving` only counts `pending` moves, so the renamed item looked deleted and went into the trash queue, even though the cloud rename succeeded. Emptying the trash would then have found nothing to delete, but the entry was wrong. `run_due` now holds back any non-move op covered by a move in the same batch or one still running; it runs next round, once the DB says where the item is. The guard inside `reconcile` stays `pending`-only, because the move op reconciles its own destination. Regression test: `rename_reported_together_with_a_change_at_the_old_name_is_not_a_delete`. It needed `MockRclone::set_latency` so that operations really interleave, as they do against a real cloud.

## D-026 The tray app: Tauri 2, plain HTML, a thin client of the daemon

- **Stack:** `synclone-app` builds `Synclone.exe` with Tauri 2 (tray icon, single instance, autostart, opener plugins). The windows are plain HTML/CSS/JS in `crates/synclone-app/ui`, with no npm or bundler, so the repo builds with Cargo alone. The GUI is compiled on Windows and macOS only; on Linux the binary says to use `synclonectl`, so Linux CI does not need webkit.
- **One service, started by the app:** the app runs the daemon itself as `Synclone --service` (no second executable to ship; `SYNCLONE_DAEMON` overrides it). It starts the service if none answers on the pipe and stops it on Quit. Closing windows keeps the tray. With no drives yet, the wizard opens at first start.
- **What windows can do:** windows call `invoke('rpc', …)`, which only forwards an allowlist of daemon methods (`UI_METHODS`). `shutdown`, `ops`, transfers and `drive.add` are not on it; sign-in goes through its own `add_drive` command, which opens the browser and passes the sign-in URL to the window. `open_url` only opens `https://` links. The capability file grants `core:default` and nothing else.
- **Wizard (§6.2):** Google Drive and OneDrive sign in in the browser (rclone's OAuth flow, D-005); Drime asks for a pasted token, with "Where do I find this?" linking to whatever page rclone's own help names. Other services get a form generated from `config/providers`: required options first, the rest under Advanced, `hard_delete` never offered (D-008). The drive is created when the user signs in, with the suggested name, and renamed if the name step changes it. rclone's wrapper types and the local disk (alias, crypt, union, combine, chunker, compress, hasher, cache, memory, local) are advanced mode (§6.4). They are hidden from the default list and shown with `SYNCLONE_ADVANCED=1`, which the WebDriver test uses to set up a local cloud. A generic service's own option names and help text come from rclone and may use its vocabulary; the plan's form generator takes them from `config/providers` (§6.2).
- **Plain language is tested:** `tests/ui_text.rs` scans every page's visible text and every JS string for "remote", "backend", "mount", "VFS" and "hydrate". Only elements with class `rclone-terms` (the "What does this do?" note, the disconnect details) and JS lines marked `rclone-terms` are exempt.
- **Product name:** `tauri.conf.json` must state `productName`. A test keeps it equal to `APP_NAME` (and the version to `VERSION`), so a rename cannot miss it.
- **Testing:** the UI layer (`tests/ui_layer.rs`) runs the windows' exact calls against a real daemon and rclone, covering the wizard's data flow, Trash restore and empty, settings, the allowlist, and the service lifecycle. `tests/webdriver.rs` drives the real windows through `tauri-driver` + `msedgedriver`. msedgedriver passes arguments as `--switches`, so the app accepts `--open=<page>`. These tests caught the name field swallowing every keystroke (an `onkeydown` handler returning `false`).
- **Not built yet:** desktop notifications for conflicts (the tray shows "Attention needed" and Conflicts (N)), diagnostics export (Phase 8), hiding imported drives from Settings, and moving the Synclone folder (needs re-registering the sync root).

## D-027 A missing drive folder is checked again before it counts

Found by the WebDriver test, roughly 1 run in 3. Renaming a drive from the app updates the DB, then renames the folder. Explorer does the reverse: folder first, then the DB through `DriveRootRenamed`. A scan or reconcile landing in between saw no folder under the name it had, and disconnected the drive at once. No cloud data was at risk, because a disconnect makes no remote calls, but the drive disappeared. Now every "drive folder missing" (scan, reconcile, `DriveRootRemoved`) only queues a `rootcheck` op 2 s later. That op re-reads the drive, by its current name, and disconnects only if the folder is still gone. A reconcile that finds the folder missing defers rather than looking at children. Regression test: `a_scan_during_a_drive_rename_does_not_disconnect_it`.

## D-028 Pull requests run fixed property-test seeds; random seeds run nightly

Every CI run used to draw fresh random cases, so a pull request could fail on an old bug its change never touched (this happened three times on Windows and macOS runners). Now `no_content_is_ever_lost` runs four fixed seeds (`FIXED_SEEDS`, 10,000 cases in all) by default. It also runs the seeds proptest saved in `property.proptest-regressions` and a readable table of shrunk cases (`REGRESSIONS`, test `saved_regression_cases`). A pull request therefore always sees the same cases, plus every case that has ever failed. Fresh seeds still run: `.github/workflows/property-nightly.yml` runs nightly and on demand, with 30,000 cases per OS and `SYNCLONE_PROPTEST_SEED=random`. It is not a pull-request check, so it never blocks a merge. When it fails, it uploads the report and opens or comments on one tracking issue. The report holds the seed, the exact replay command (`SYNCLONE_PROPTEST_SEED=<n> PROPTEST_CASES=<m>`) and the shrunk case. A fixed case goes into `REGRESSIONS` with a note saying whether the engine or the test model was at fault. Add seeds to `FIXED_SEEDS` rather than replacing them.

## D-029 Layer 4 live tests: an exported config, a per-run alias, and the TestRoot guard

Live tests need the aliases' sign-ins, but tests may never read the user's real rclone config. So the owner runs `scripts/export-live-test-config.ps1` once. It refuses any remote that is not an alias into `_synclone-test`, then writes only those aliases and the remotes they rely on to `%USERPROFILE%\.synclone-live-test\rclone.conf`. It uses `rclone config dump`, because `config show` masks crypt passwords. The file is readable by the owner only, sits outside the repo, and the script prints names and types, never values. The test (`crates/synclone-provider-stub/tests/live.rs`) copies that file into a temp folder and runs rclone on the copy. Tokens rclone refreshes land in the copy and are discarded: Google and Drime tokens don't rotate, and Microsoft keeps an old refresh token valid after issuing a new one.

Each round trip first re-checks barrier 1 through rclone (`type = alias`, target contains a `_synclone-test` segment, no `..`). It then creates a per-run alias `synclone-live-run` → `<alias>:run-<time>-<pid>` in the temp copy. The engine sees the cloud only through `synclone_rclone::TestRoot`, which passes calls for that one remote and for local folders inside the test's temp directory. It refuses everything else, and every config change, before rclone sees the call (unit-tested on the mock: nothing reaches it). The run uses the stub provider, because layer 4 tests the cloud services, not the OS. Steps: upload, cloud change → placeholder, download, modify, conflict (both kept, copy uploaded), trash (cloud copy waits), empty, then purge of the run folder through the guard. Deletes use the service's own trash where it has one, since Synclone never sets hard-delete options. Afterwards the alias folder's top level must be exactly what it was before. `local_alias_round_trip` runs the same code, refusals included, on every CI run against an alias into a temp folder.

## D-030 Synclone's Google client comes from the build environment; trials can limit drives

The Google OAuth client, a published but unverified desktop-app client, reaches the build only through `SYNCLONE_GOOGLE_CLIENT_ID` and `SYNCLONE_GOOGLE_CLIENT_SECRET`. `crates/synclone-core/build.rs` trims them, since a pasted trailing space is common, and bakes them in with `rustc-env`; it rebuilds when they change. Without both, builds behave as before and use rclone's shared client, so forks and contributors need nothing. `add_drive` passes `client_id` and `client_secret` to rclone for new Google Drive remotes unless the user gave their own in the wizard's advanced options. With a `client_id` set, rclone v1.76 skips the shared-client question (checked against real rclone), so the wizard's auto-answer cannot override it. Existing remotes keep the client they were made with. A desktop client secret is not confidential, since it ships in every binary. It is still kept out of git and logs so it can be rotated: `OAuthClient`'s `Debug` prints `<redacted>`, setup errors pass through `oauth::redact`, and `tests/oauth_client.rs` fails if either value appears in any file git tracks. The client is in `EngineSettings` (`google_client`), so tests choose it explicitly. When a release workflow exists (Phase 8), it reads the same two names from repository secrets; PR CI does not need them. Until Google verifies the app, sign-in shows "Google hasn't verified this app", and the restricted Drive scope caps it at 100 users in total.

`SYNCLONE_ONLY_REMOTES` (comma-separated) limits which existing rclone remotes become drives on import. Remotes outside the list are left alone, not hidden, so they import as usual once the variable is unset. A config that holds aliases must also hold the account remotes behind them, so a trial against the test aliases needs this. `scripts/trial.ps1` runs such a trial apart from a real install. It uses a copy of the exported test config, its own state folder, sync folder and Explorer entry (sync-root account `trial`), and its own service pipe.

## D-031 Hot folders: open and recently used folders are checked every 20–30 s

Full polls crawl a whole drive, so they stay slow (every 5 minutes by default). On top of that, each drive keeps a short list of hot folders. A folder is hot if it is open in an Explorer window right now (the Shell's `IShellWindows` list, read on every round), or if the user browsed it, opened a file in it, or changed something in it within the last 10 minutes. The daemon lists those folders again every 20 s on Google Drive and OneDrive, and every 30 s on other services (Drime publishes no limits). At most 8 folders per drive are hot on Google Drive and OneDrive, 5 elsewhere, most recently used first. For aliases and other wrappers, the service is looked up under the wrapper. `SYNCLONE_HOT_POLL_SECS` overrides the interval, and 0 turns hot folders off. Nothing in the UI changed (the owner is designing it).

A single folder listing cannot tell a file moved elsewhere from a deleted one. So a hot listing applies additions, changes and renames within the folder, and removes vanished placeholders, which reappear wherever they went. A vanished item that has local content (downloaded, edited, pinned, or a folder) makes the next full poll due at once, instead of counting as a cloud delete. Rule 6 would otherwise send a moved file's local copy to the Recycle Bin.

Rate limits: rclone's pacers already retry 429/403 rate errors and honour `Retry-After`. When a listing still fails as rate-limited, the drive's hot interval doubles, up to 10 minutes, and halves back after each clean round. A throttled full poll doubles it too, since both draw on the same quota.

Budget, from each service's published limits (read 2026-11-28):

- **Google Drive** counts quota units. A `files.list` costs 100 units, and the limits are 325,000 per minute per user per project and 1,000,000 per minute per project. One drive with 8 hot folders every 20 s makes 24 listings a minute, 2,400 units, under 1% of the per-user limit. The per-project limit is shared by every user of Synclone's own OAuth client (D-030): 10,000 listings a minute in total, so about 400 drives polling hot folders at full rate at once. Full crawls cost far more (one listing per folder), so the per-project quota needs watching, and probably an increase request, before a wide release. Drive's change feed (`changes.list`) would avoid crawling altogether, but rclone's rc API does not expose it.
- **OneDrive for Business and SharePoint** count resource units. Listing children costs 2 RU; a get or a delta call with a token costs 1. A small tenant gets 1,250 RU per minute per app per tenant, and each user 3,000 requests per 5 minutes. One drive at the defaults makes 24 listings, 48 RU, a minute. Throttling returns 429/503 with `Retry-After`. Microsoft publishes no limits for personal OneDrive accounts.
- **Drime** says only that it rate-limits and returns 429; no numbers are published. Hence the cautious default (30 s, 5 folders) and the backoff.

## D-032 Restoring a downloaded file brings it back downloaded, from the Recycle Bin when it can

When a downloaded file is deleted locally, its trash entry now also records the file's local size and modification time at the last sync (`TrashSnapshot.downloaded`; older entries read as empty). When the user restores it (Trash window, CLI or RPC), it first comes back as a placeholder, as before, so nothing is ever missing. Then a journaled `recover` op runs. If the cloud copy is unchanged since that sync, and the OS still holds the deleted copy (on Windows, an entry in the current user's Recycle Bin with exactly that original path, size and modification time, and the same hash when the drive compares hashes), the copy is moved back through the same commit path a download uses. It is then a downloaded file in sync, with no transfer. Otherwise the file is downloaded again. If the copy has been taken out of the bin but cannot be put in place, it is kept in `Recovered`, never deleted. Restores the engine makes by itself (rule 8: the cloud copy changed after the delete) still bring back placeholders. A folder that went to the Recycle Bin as a whole comes back with its downloaded files downloaded again from the cloud: the bin holds the folder as one entry.

The Recycle Bin is read directly from `<volume>\$Recycle.Bin\<user SID>\`. `$I` records hold the original path, size and deletion time; `$R` items hold the content. "Restore" is moving `$R` back and deleting `$I`, as Explorer does. Only the current user's folder is read, and entries are matched by exact original path. The layer 3 trash test checks this on real Windows: a file deleted with Explorer's Delete key comes back downloaded, out of the bin, with no download.

The CLI test then found a race that this made more likely. A user who deleted the restored placeholder while its download was in flight got the file back when the download landed. Both providers used to accept "placeholder" and "absent" interchangeably as the expected state. Now a download expecting a placeholder is refused if the placeholder has vanished. The engine passes the real on-disk state as `expected`: absent in a folder never browsed, where Windows creates placeholders only on demand. Regression tests: `a_download_does_not_bring_back_a_placeholder_deleted_meanwhile` and `deleting_again_before_the_restore_finishes_is_a_delete`.

## D-033 Test runs leave the Recycle Bin as they found it

Layer 3 tests delete into the real Recycle Bin, as users do, and earlier runs left their entries there (40 on this PC). Each test now removes, at teardown, the bin entries whose original path is inside its own `target\tmp\w<pid>-<n>` folder. The first test of a run also removes entries left by earlier runs whose test folder belonged to a process that has ended. A process ID that has been reused counts as ended when that process started after the entry was deleted. Entries from anywhere else are never matched.

## D-034 One folder of a cloud: a stored root path per drive, a guard on every call, no overlaps

A drive can show a whole cloud or one folder of it, at any depth (`remote:Folder/Subfolder` in rclone's terms). The folder is stored in the drive's own row (`drives.root_path`, already in the schema since D-011). Every rclone call for a drive goes through `engine::cloud::Cloud`. It takes paths inside the drive and builds `remote:` + `root_path/<path>`. Then `scope::check` refuses anything that is not the folder or below it, before rclone sees it. The Windows provider's streaming read does the same check. Paths inside a drive (`RelPath`) cannot contain `..` in the first place, so the guard is a second barrier, against a damaged DB row for example. A test runs every kind of operation on a folder drive and asserts that no call named a path outside the folder (`folder_drives.rs`, using new path logging in `MockRclone::addressed`). A second test does the same against real rclone and the local backend through `synclonectl` (`one_folder_of_a_cloud_against_the_local_backend`).

Why not an alias remote per folder, as the live tests use (D-029)? An alias would put the same barrier inside rclone, but it has costs:

- It adds a remote to the user's rclone config for every folder, and those remotes would then be imported as drives of their own.
- It opens the sub-path as an fs root, which D-006 avoids for some WebDAV servers.
- It hides the account behind a new name, so reusing a sign-in, signing out and checking for overlaps would all have to look through aliases.

A root path keeps one remote per account, and one sign-in can serve any number of folders. The engine already threaded `root_path` through every call. The live tests keep their aliases, because there the barrier must hold even if Synclone's own code is wrong. Aliases the user made themselves still work, and the overlap check looks through them.

Details:

- **Schema 2:** `drives.remote_name` is no longer `UNIQUE`, so one remote can back several drives. A new column, `attention`, holds why a drive needs the user. SQLite cannot drop a constraint, so migration 2 rebuilds the table with foreign keys off (otherwise `DROP TABLE` would cascade into items, trash and ops), then runs `foreign_key_check`. Tested from a schema-1 database.
- **Sign-in is separate from connecting.** The wizard signs in first (`drive.sign_in` makes the remote only). Then it asks "The whole cloud" (the default) or "Just one folder", then the name, then connects (`drive.connect` with `root_path`). The folder picker lists folders only (`drive.folders`) and also takes a typed path. A remote made by the wizard is kept out of import (`hidden_remotes`), so closing the wizard after signing in never connects a whole cloud by surprise. Signed-in accounts of the chosen service are offered at the sign-in step ("The account used by …"), so a second folder needs no new sign-in. From the CLI, `synclonectl drive add <type> --folder P` and `drive connect remote:P` (or `--folder P`) do the same, and `drive folders remote:P` lists folders.
- **Default name:** the folder's own name (`Work/Projects` gives "Projects"), made unique as before ("Projects 2").
- **Overlaps are blocked.** Two connected drives may never show the same files: not the same folder, not one folder inside the other, and not a whole cloud plus any folder of it.
  - Letter case is ignored, since OneDrive is case-insensitive.
  - The check looks through aliases and other wrappers (`underlying`): `al:` = `gdrive:Work` overlaps `gdrive:Work/Projects`. Local folders behind aliases are compared as paths, so `C:\x` and `C:\x\y` overlap.
  - A wrapper that changes names (crypt) is taken to cover its whole target folder, which can only make the check stricter. Union and combine are not looked through.
  - The message names the other drive and says what to do. Import skips a remote that overlaps an existing drive and logs why. Reconnecting a disconnected drive checks again.

  Blocking was chosen over "the inner drive wins", because two drives on the same file would each upload, download and trash it on their own. That is a sure way to create conflicts or lose a delete.
- **The live-test aliases are never imported** (any alias into a `_synclone-test` folder), unless `SYNCLONE_ONLY_REMOTES` names them, which is how `scripts/trial.ps1` uses them.
- **Folder renamed, moved or deleted in the cloud:** the drive is held.
  - Detection: every full poll first stats the folder. So does `stat_remote`, before anything reads "not there" as a delete (rule 6 would turn that into removing the local copy), and so does `apply_missing`.
  - When the folder is gone, `attention` gets a plain explanation. While it is set, no ops run, hot folders are skipped, and nothing local is touched.
  - The tray says "Attention needed" and "<name> (attention needed)". The new Details… window (drive submenu) shows the explanation.
  - When the folder is back under the same name, the next poll clears the hold and syncing resumes.
  - A rename cannot be followed: rclone has no change feed (D-031), and a folder ID is not stable across services. So the explanation says to disconnect and add the folder again.
  - Disconnecting a held drive first copies every downloaded file to the Recovered folder, not just unsynced edits, because the cloud copy may be gone.
- **Signing out** of an account that other drives also use is refused, since it would break them.
- **Vocabulary:** the wizard says "cloud" and "folder". `remote:Folder/Subfolder` appears only in the "What does this do?" note, the Details window's note, the disconnect details, logs and the CLI (`tests/ui_text.rs` passes).

## D-035 Per-user install: the Cloud Files API needs no administrator rights

Checked on the Windows 11 PC (2026-11-28) from a shell at Medium integrity (not elevated). Two things show it:

- The layer 3 suite registers and unregisters real sync roots from that shell; `StorageProviderSyncRootManager` writes its HKLM keys through a system broker.
- An installed copy did the same. It was installed per-user by the NSIS installer, without a UAC prompt, into a folder under the user's profile; it registered a sync root, served placeholders, and the uninstaller unregistered it.

So the installer is per-user (`installMode: currentUser`), with no admin rights and no UAC prompt. The app registers its sync root at run time as the user, as before (D-022). A per-machine install would add a UAC prompt and gain nothing: the sync root is per user anyway.

## D-036 Windows pre-release: NSIS installer, distribution builds, and a safe uninstall

The owner moved an early Windows alpha ahead of the redesign and Phase 6 (28 Nov; a new user asked for an installer in issue #5). Version `0.1.0-alpha.1`, current interface.

- **Installer:** Tauri's NSIS bundle, per-user (D-035), x64. `tauri.release.conf.json` holds the bundle settings, and `cargo tauri build --config` merges it in. The base `tauri.conf.json` keeps `bundle.active: false`, so `cargo build` and CI never need the bundle's resources.
  - It installs to `%LOCALAPPDATA%\Synclone`, which is also Synclone's state folder. That is safe because Tauri's uninstaller deletes only the files it installed and removes the folder only if it is empty. Moving either folder would need a custom NSIS template or would strand the state of existing users.
  - The installer bundles the pinned rclone (`rclone.exe` next to `Synclone.exe`, where `locate::next_to_exe` finds it) and its MIT notice. It also bundles Synclone's licenses, `THIRD-PARTY-NOTICES.md`, and `THIRD-PARTY-LICENSES.txt`. `scripts/third-party-licenses.py` generates that last file from `cargo metadata`: all 307 Rust crates in `Synclone.exe` for the Windows target, each with the license files it ships. The script fails if a crate declares no license at all.
  - WebView2: `embedBootstrapper` (silent). Windows 11 always has the runtime, and most Windows 10 22H2 PCs do; where it is missing, the installer installs it (this needs internet).
- **Distribution builds:** the release workflow sets `SYNCLONE_DISTRIBUTION=1`, and `synclone_core::DISTRIBUTION` is then true.
  - Every developer, test or trial override in the environment is ignored (`dev_env`): `SYNCLONE_STATE_DIR`, `SYNCLONE_ROOT`, `SYNCLONE_SOCKET`, `SYNCLONE_RCLONE*`, `SYNCLONE_ONLY_REMOTES`, `SYNCLONE_SYNC_ROOT_ACCOUNT`, `SYNCLONE_PROVIDER`, `SYNCLONE_ADVANCED`, `SYNCLONE_DAEMON` and the test switches. So an installed copy can never run on the trial setup (`scripts/trial.ps1`), and only the rclone next to the executable is used.
  - The live-test aliases are never imported (D-034). `RCLONE_CONFIG`, rclone's own setting, is still honoured, so Synclone and the rclone CLI agree.
- **Google client:** the workflow passes `SYNCLONE_GOOGLE_CLIENT_ID` and `SYNCLONE_GOOGLE_CLIENT_SECRET` from repository secrets to the build step only. They are never printed, and GitHub masks them. A distribution build without them still succeeds. In that build Google Drive is clearly unavailable: the wizard's tile says "Not available in this copy", the sign-in page explains why, and the engine refuses before creating anything. The user's own client under Advanced still works. Developer builds keep rclone's shared client (D-030).
- **Uninstall:** a `NSIS_HOOK_PREUNINSTALL` hook runs `Synclone.exe --uninstall` (not on updates). The helper does three things:
  1. It stops the service.
  2. It releases the Synclone folder, retrying for up to 30 s while the stopped service still holds it. Every file with content (downloaded, or saved and not uploaded) is turned back into an ordinary file and stays. Cloud-only placeholders hold no data and are removed, as are folders left empty. The sync root is then unregistered, which removes the Explorer entry. If anything is kept, a "Read me - Synclone was removed.txt" note goes into the folder.
  3. It deletes Synclone's state (database, staging, logs) but keeps `Recovered`.

  It never starts rclone, so it makes zero remote calls of any kind. It never touches the rclone config file, and it writes `%TEMP%\Synclone uninstall.log`. Tauri's uninstaller already removes the autostart entry.

  Why keep downloaded files instead of deleting the folder? Downloaded files may hold the user's only up-to-date copy (unsynced edits). Deleting them silently would break the plan's first principle (§5). Leaving dead placeholders behind would leave files that cannot be opened once no provider serves them. Pending trash entries are simply forgotten: nothing was ever deleted from the cloud for them.

  Windows hides the cloud-files reparse attribute from ordinary processes. So the release tells placeholders apart by asking `CfRevertPlaceholder` (`ERROR_NOT_A_CLOUD_FILE` means an ordinary file), not by attributes. The layer 3 test caught this.
- **Release workflow** (`.github/workflows/release.yml`):
  - A `v*` tag builds on `windows-latest` and checks that the tag matches the app version. It attaches `Synclone-<version>-windows-x64-setup.exe` and its `.sha256`, and creates the release as a **draft pre-release**; a person publishes it.
  - Pull requests that touch packaging, and manual runs, build the installer as an artifact only.
- **Tested:**
  - Layer 3, real sync root: `uninstalling_keeps_files_with_content_and_removes_the_registration`.
  - End to end of the binary: `uninstall_mode_stops_the_service_and_keeps_files_and_sign_ins` (without rclone present).
  - First run with no rclone config folder and no data: `first_run_without_an_rclone_config_or_synclone_data`.
  - Google availability: `without_a_google_client_a_distribution_build_refuses_google_drive_plainly`.
  - A recorded local run of the real installer, in a folder under `target\tmp` and against a test sync root, config and cloud folder. It covered:
    - a per-user install with no UAC prompt, and the files in place;
    - the installed service running the bundled rclone and registering its sync root, with a download working;
    - a silent uninstall that stopped the service, removed the program and its entry, and unregistered the sync root;
    - the downloaded file, Recovered and the rclone config kept, and the cloud unchanged.


## D-037 The 0.1.0-alpha.1 clean-account trial: causes, fixes, and the owner's new rules

The owner tested the alpha.1 installer in a new Windows account with real OneDrive and Drime accounts (29 Nov). Nothing was published. Each bug was reproduced in a test before it was fixed; the layer 3 ones are in `crates/synclone-provider-windows/tests/alpha1_trial.rs`, on a real sync root. The trial account's logs could not be read from here (another user's profile), so causes come from reproductions, not from those logs.

**Measured, Drime through the live-test alias and the TestRoot guard** (`live_metadata_after_upload`): Drime reports **no hash** and **cannot keep modification times** (rclone precision "not supported"); each upload is stamped with the server's time, to the second; size, time and ID stayed the same for 150 s after the upload, in both `stat` and listings. OneDrive: QuickXorHash, 1 s precision, the local time kept, also stable.

Causes and fixes:

1. **Reconnect widened a folder drive to the whole cloud.** The tray's "Connect again" called `drive.connect` with the account name only, which connects the whole cloud (and made a second drive). It now reconnects that drive by ID (`Engine::reconnect`), with its own folder. Test `connect_again_keeps_the_drives_folder`.
2. **Sync arrows forever.** Two causes. Folders made on this computer stayed ordinary folders inside the sync root, which Explorer can never show in sync; they now become full placeholder folders marked in sync (`Provider::mark_dir_synced`). And Windows clears a file's in-sync mark when it is renamed or moved, while the engine's "unchanged" path never set it again; now it does (`Provider::refresh_in_sync`, which never touches pin states). Tests `uploaded_files_and_their_folders_show_in_sync`, `renamed_and_moved_files_stay_in_sync_and_can_be_freed`.
3. **"Free up space" stopped working.** Freeing asked Windows to dehydrate only if Windows itself considered the file in sync, so a file that had lost the mark (cause 2) could never be freed, and the first such file aborted the whole folder. Freeing now checks the engine's own record (the file must be exactly the version last synced) under an exclusive handle, then marks it in sync and dehydrates; a file that cannot be freed is kept and the rest go on. Test `freeing_works_when_windows_lost_the_in_sync_mark` (fails with the old condition).
4. **False conflicts on Drime, and a conflict copy that kept coming back.** The owner's guess (uploads never recorded as in sync) was not it: uploads are recorded, and steady polls change nothing on Drime (`uploaded_files_stay_in_sync_over_many_polls`). Three causes:
   - With no hash and no kept times, "is the local file the same as the cloud's?" could only answer "no". Every situation that asks it made a conflict copy of an unchanged file: an upload retried after its answer was lost, the same file already on both sides, and the like. It now compares the bytes (the cloud copy is downloaded to staging). Tests in `drime_like.rs`, against a mock that behaves as Drime was measured to (`MockRclone::like_drime`).
   - On Windows, a real conflict could never finish: after the local version was saved as a copy, the cloud version could not take the name, because Windows refuses to dehydrate an edited placeholder (`ERROR_CLOUD_FILE_DEHYDRATION_DISALLOWED`, raised by Windows, not by Synclone's callback). The download now replaces the content in place, in the same file, under an exclusive handle.
   - While that step waited (also whenever a program reads the file: Explorer keeps photos and audio open for previews), each retry made a new conflict copy if the user had deleted the previous one. Conflicts now record which local version they saved (schema 3), and a retry never copies that version again; it waits a moment instead of looping. Test `a_deleted_conflict_copy_does_not_come_back`.
5. **A terminal window.** rclone is a console program; started by the service, which has none, Windows gave it a console window of its own, and when the user closed it the supervisor restarted rclone with a new one. rclone now starts with `CREATE_NO_WINDOW`. Test `the_service_and_rclone_have_no_console_window` (asks Windows whether each process has a console window).
6. **"The cloud operation is invalid" on drag and drop.** Synclone's own rename callback refused any placeholder or folder leaving its drive (D-022). Now allowed, under the rule of item 13 below. Dropping a file onto a cloud folder that is still a placeholder could **not** be reproduced: `dropping_onto_an_unopened_cloud_folder_works` passes for both copy and move through the Shell's copy engine. The owner's case may have been a drag from another drive, which this fixes; it is on the manual checklist (item 19).
7. **A restored file did not show in the open folder.** The engine handles repeated delete-and-restore correctly (`files_deleted_and_restored_in_the_cloud_come_back_every_time`). But the daemon ran full polls and open-folder checks in one loop, drive after drive, so one long full poll held up the 20–30 s checks everywhere; after bug 1 had made the whole OneDrive one drive, crawling it took minutes. Full polls now run per drive in their own task, and open folders in their own loop (`loops.rs`; test `open_folders_are_checked_while_a_long_full_poll_runs` with a slow mock cloud). This is the cause that can be shown; without the trial's logs it is not proven to be the only one.
8. **The Trash delete button "needed two presses".** It did nothing visible: the first press opened the confirmation, but in a list longer than the window it appeared below the bottom edge, out of sight (measured through WebDriver: the question at y 485–526 in a 520 px window). It is now scrolled to the middle of the window, a double click is not taken as "yes", and the window says "Deleting N items from the cloud…" while it works. Test `trash_empty_asks_once_and_shows_what_it_does` (WebDriver, with `SYNCLONE_WEBDRIVER_TRASH=1`).
9. **"Attention needed" with no explanation.** The tray's top line, when it says so, opens "What needs attention": drives on hold, steps that failed (with Try again), conflicts, items that cannot sync. RPC `attention` and `attention.retry`. Test `attention_needed_explains_itself`.

The owner's decisions (items 10–17), as built:

- **10:** the folder no longer opens by itself after connecting; "Open folder" on the wizard's last page. **11:** each setting saves as it changes; there is no Save button. **17:** after the browser sign-in, the wizard comes back to the front (set on top for a moment, since Windows lets a background app only flash its taskbar button).
- **12, Disconnect keeps what is here.** Files with content become ordinary files in place, cloud-only placeholders are removed, the folder keeps its name and place, and nothing is sent to the cloud (zero remote calls, still tested). The drive's records stay: its folder limit, every file's last-synced state, and its pending trash entries (hidden from the Trash window until it is back). This replaces PLAN §3.1/§6.5's "remove the local folder" and the Recovered folder for disconnects; uninstall is unchanged. Reconnecting the same drive (`resume`) puts removed placeholders back, shows unchanged downloads in sync again with no transfer, and reconciles the rest by the usual rules: changed here uploads, changed there downloads, both makes a conflict copy, new here uploads, deleted here goes to the Trash. If the whole folder is gone by then, the reconnect starts fresh (otherwise every file would look deleted). Tests `reconnecting_resumes_with_the_three_way_rules`, `edits_made_offline_sync_by_the_same_rules_when_back` (the network down with the drive connected, `MockRclone::set_offline`), and on a real sync root `disconnect_keeps_files_in_place_and_reconnecting_resumes`. Four older tests asserted the old behaviour (folder removed, disconnect blocked by unsynced edits, Recovered copies); they were rewritten to the new rule rather than weakened, and their zero-remote-calls assertions stay.
- **13, moving out is copying.** Out of a cloud drive, to an ordinary folder or to another cloud drive, the cloud original stays: it shows again as a placeholder (`movedout` op) and no trash entry is made. Out of the Synclone folder, Windows downloads the content before calling the rename callback (observed) and sends no "renamed" notification, so the rename callback reports the move. Into another drive (same sync root: a plain rename, no content moves), the engine copies what was only in the first cloud straight to the second through rclone (`copyin` op, `Cloud::copy_to`, each path through its own drive's guard), never over an existing name, and uploads what has content here; a folder listing in the destination waits for that copy. A move within one drive stays a move; deleting, also to the Recycle Bin, still goes to the Trash. Limitation: a move to another disk is a copy plus a delete to Windows, so its delete goes to Synclone's Trash (nothing is deleted from the cloud). Tests `moving_between_two_cloud_drives_copies`, `moving_out_to_an_ordinary_folder_keeps_the_cloud_original`.
- **14:** a file deleted and restored in the cloud comes back as a placeholder, or downloaded inside an "Always keep" folder (tests in `hot_and_restore.rs`). **15:** "Free up space" on one file inside an "Always keep" folder sticks: a `freed` table (schema 4) overrides the inherited keep, and the file is set explicitly online-only (with no pin state of its own it inherits the folder's, and Windows downloads it again; observed). Opening it, or keeping it explicitly, clears that. Test `freeing_one_file_in_a_kept_folder_sticks`.
- **16:** after a local delete, the tray shows "Moved to Synclone Trash. Nothing has been deleted from the cloud." (tauri-plugin-notification, once per new trash entry). Windows' own online-only delete warning: no supported way for a provider to suppress or replace it was found; the Cloud Files API documents none, and the only switch is the user's own "Don't ask me again" in that dialog. Nothing is done about it.

## D-038 The 0.1.0-alpha.1 retest: causes, fixes, and the owner's decisions 5–8

The owner ran the 13-step retest in the clean Windows account with OneDrive and Drime, each limited to `_synclone-test` (1 Dec). All 13 passed at their core; these are the last fixes before the pre-release. The version stays `0.1.0-alpha.1`, and no tag exists. Each bug was reproduced in a test that fails on the old code before it was fixed. The Explorer ones are layer 3 tests in `crates/synclone-provider-windows/tests/alpha1_retest.rs`, on a real sync root. Those tests read the icon Explorer draws: the Shell's `System.StorageProviderState` ("property for the cloud file state icon", propkey.h), from another process. In Windows' in-sync flag a folder could be "in sync" and still show no icon, so they no longer go by that flag.

**Bugs:**

1. **Conflicts window blank, then the app frozen.** Windows were built inside the tray's menu handler and inside a synchronous Tauri command (`open_window`, used by "Open Conflicts" in the attention window). Building a WebView2 window there deadlocks the main thread; Tauri documents this on `WebviewWindowBuilder::build`. The result was a white window, and once it closed nothing answered. Windows are now always built off the main thread, and the window commands are async. Test `conflicts_window_opens_shows_its_list_and_closes` (WebDriver): one ordinary conflict and one whose copy no longer exists, opened from the attention window, closed, and opened again.
2. **Conflict count did not go down.** Nothing ever resolved a conflict except "Done". Now a conflict resolves itself once either of its files is in Synclone's Trash or gone here and in the cloud (`Engine::open_conflicts`, which the tray count, the Conflicts window and the attention window all use). Restoring the file later does not reopen it. `conflict_saving` now also matches resolved conflicts, so a deleted copy is still never made again (trial bug 4). Tests `deleting_either_file_of_a_conflict_resolves_it` and `a_conflict_whose_file_is_gone_clears_by_itself`.
3. **Status icons.**
   - *Folders with no icon after uploading or freeing:* an ordinary file inside a sync root shows sync arrows. Explorer then gives the folder holding it the "pending" state (`STORAGEPROVIDERSTATE_PENDING_UNSPECIFIED`, 10), which draws no icon. Files Synclone never syncs (`Thumbs.db`, `desktop.ini`, the ignore list) stayed ordinary files, and a photo folder always has one. Seen directly: one `desktop.ini` turned its folder's state from 1 (cloud) to 10. Such files now become placeholders in the **excluded** pin state (`CF_PIN_STATE_EXCLUDED`, `Provider::mark_excluded`). Explorer draws no icon for that, checked with a screenshot. "Free up space" or "Always keep" reaching them excludes them again.
   - *Items in no cloud:* a folder made at the top of the Synclone folder, and a disconnected drive's kept files, are excluded too. This happens when they appear, at start, and on disconnect. Connecting the drive again clears the state first; the pin bits are ordinary attributes, so a revert alone would keep them. The files then come back as ordinary files and reconnect as before (D-037 item 12). `Attr::pinned`/`unpinned` exclude this state (both bits set), so the dehydrate callback never frees an excluded file, which has no cloud copy.
   - *Drime's stuck arrows:* **not reproduced**. A conflict on a drive that compares like Drime (no hash, no kept times), with the file held open by a reader, ends in sync in the test (`a_conflict_on_a_drime_like_drive_ends_in_sync`). As a safety net, the scan, which runs every minute, now marks every file the engine knows is clean, and every synced folder, in sync again. A mark that something else cleared, or that a step left off because a file was busy, is repaired within a minute.
   - *Also found:* a folder moved into a drive from the same disk arrives as one rename, with no event for anything inside it. Its files waited up to a minute for the scan. A new folder now queues its contents (`queue_local_children`).
4. **Restore after a cloud delete downloaded the file again (Drime).** An open folder's listing that sees a downloaded file vanish does not count it as deleted: it asks for a full poll (D-031, since one listing cannot tell a move from a delete). Restored before that poll, the file simply looked changed, and rule 2 downloaded it. The open-folder listing now remembers downloaded files it saw vanish. If one is back in a later listing, it was deleted and restored: the local copy goes to the Recycle Bin, as rule 6 would have done, and the file returns as a placeholder, or downloaded inside an "Always keep" folder. It had nothing to do with pinning. Tests in `hot_and_restore.rs` (restamped or not, and in a kept folder).

**The owner's decisions:**

- **5, ordinary downloads.** Opening a cloud-only file, adding a file, or uploading one leaves an ordinary download (outlined tick). Only the user's "Always keep on this device" pins, and that survives a new version from the cloud. Opening a file the user freed clears "Free up space". PLAN §3.1 pinned every download so that Storage Sense could not free it. That protection now rests on two things that do not depend on pins:
  1. The sync root is registered with no hydration-policy modifiers, so `AutoDehydrationAllowed` is off, now set explicitly and tested (`WindowsProvider::auto_dehydration_allowed`). Windows' automatic freeing needs that modifier.
  2. The dehydrate callback refuses every system reason (low space, not used lately, an OS upgrade), and allows another program's manual request only for a file the user marked "Free up space".

  Tested on Windows: `CfDehydratePlaceholder` from another process on an unpinned download is refused. With Synclone stopped, Windows refuses it itself (`0x8007016A`, `ERROR_CLOUD_FILE_PROVIDER_NOT_RUNNING`) and the file stays. **Remaining risk:** another sync tool or a script could still mark files "Free up space" (`attrib +U`), and Synclone would then free them as the user's choice. And a future Windows could change how Storage Sense treats roots without that modifier. Neither happens by itself today.

  Tests that asserted the old automatic pin now assert the ordinary download (`cloud_files.rs`, three places). That is the owner's new rule, not a weaker check. The same holds for the assertion that a disconnected drive's kept files are ordinary files (`alpha1_trial.rs`): they now show no sync status (bug 3).
- **6, Quit asks first.** Tray, then Quit opens a small window in the owner's words, with Quit and Cancel (`quit.html`, `quit_app`). Signing out or shutting down never goes through the menu, so it does not ask.
- **7, Disconnect shows progress.** "Disconnecting…" with a spinner, and both buttons disabled until the service answers. The spinner is one new class in `style.css`; nothing else changed in the look.
- **8, where the Synclone folder lives.** On first run only, before any cloud is added, the wizard opens on "Where should the Synclone folder be?". The default is `%USERPROFILE%\Synclone`; another folder can be typed or chosen with Windows' folder picker (`tauri-plugin-dialog`, called from Rust). A whole drive or a folder already in use is offered a new `Synclone` folder inside it. `synclone_provider_windows::location` refuses, each with a plain reason:
  - network locations and network drives;
  - removable drives, including USB disks and memory cards, which Windows reports as fixed (read from the storage bus type);
  - volumes not formatted NTFS (the Cloud Files API needs NTFS);
  - the root of a drive;
  - folders that are not empty;
  - the temp folder (Windows refuses sync roots there, D-021);
  - folders inside another app's cloud folder (sync roots cannot nest).

  The choice is written to `<state>\folder.txt`; `SYNCLONE_ROOT` still wins in developer builds. The app then restarts the service. The service moves Windows' registration (the code path existed) and removes the old default folder if it is empty; a folder with anything in it is never removed. Settings shows the folder, read-only. Once a cloud exists, `location.set` is refused. Moving the folder later is not built. Tests:
  - unit tests of every reason;
  - the UI layer (first run only, written down, refused after a cloud);
  - WebDriver (the step, a refusal shown in plain words);
  - layer 3 (`starting_on_a_newly_chosen_folder_moves_the_registration`).

**Test tooling:** this PC now reserves TCP 4400–4499 for Hyper-V, which covers tauri-driver's default ports 4444 and 4445. The WebDriver tests therefore pick free ports. `--open=<page>?<query>` opens a window with a query, as the tray does for Disconnect.

Found by CI: GitHub's `windows-latest` runner builds on a D: drive formatted **ReFS** (a Dev Drive), and the whole layer 3 suite passes there. So the Cloud Files API works on ReFS too, at least on that Windows Server image. The owner's rule is NTFS only, and the check keeps it: ReFS is refused with the file-system reason. The two location tests that need an NTFS folder say so and stop early on such a drive; the reason itself is still asserted. Allowing ReFS would be a one-line change if the owner wants it.

## D-039 The retest of PR #9: Defender, the folder step, pause, pins, icons, signing and the all-users installer

The owner retested PR #9 in the clean account (1 Dec): true first run, Synclone folder on `D:\Synclone`. The Conflicts window, conflict counts, opened files (outlined tick), restores on the website, Quit, Disconnect and Storage Sense passed. Six things did not. The version stays `0.1.0-alpha.1`; no tag, nothing published. Each bug was reproduced in a test that fails on the old code, then fixed. The Explorer ones are layer 3 tests in `crates/synclone-provider-windows/tests/pr9_retest.rs`. The whole-service ones are in `crates/synclone-daemon/tests/windows_service.rs`: a real `Daemon` with all its loops, a real sync root, rclone and an alias cloud.

**1a. Microsoft Defender: `Behavior:Win32/DefenseEvasion.A!ml`.** The trial account is on this PC, so Defender's own records could be read (`Get-MpThreatDetection` and the Defender/Operational event log; no files of that account were opened).
- The app (pid 524) and the service (pid 5004) were started from Explorer at 19:23:26. The detection came at 19:27:59, four and a half minutes in, during first-run use, not at launch. Both processes were killed and `Synclone.exe` was quarantined.
- The blocks at install time (20:14) name only `Synclone.exe` as written by the installer, which is the cloud verdict on that file's hash, not new behaviour. Microsoft's analyst found nothing in the installer itself.
- What was new in PR #9, and runs in the first-run folder step:
  1. `location.rs` opened the raw volume (`\\.\D:`) and sent `IOCTL_STORAGE_QUERY_PROPERTY` to read its bus type. MITRE ATT&CK lists raw volume access as T1006 "Direct Volume Access", under the **Defense Evasion** tactic.
  2. After the folder was chosen, the app stopped its own service and started `Synclone.exe --service` again, as a hidden, detached child (`CREATE_NO_WINDOW | DETACHED_PROCESS`). A program killing and respawning itself hidden is a classic evasion pattern.
- Older, and not flagged before: rclone started without a window (needed, since it is a console program), its login passed in environment variables (so it is not on the command line), the start-at-login entry, and pin and in-sync attribute changes through the Cloud Files API.

Done:
- (1) is gone. The bus check now asks Plug and Play (cfgmgr32), which opens no device: the disk whose removal relations hold the volume, then that disk's ancestry, which counts as USB or a card for `USB\`, `USBSTOR\`, `UASPSTOR\`, `SD\` and `SDBUS\`. `GetDriveTypeW` still catches sticks and cards. On this PC, C: maps to its NVMe disk. The folder check also reads other apps' cloud folders from the registry (`SyncRootManager`, where Windows keeps them) instead of through WinRT: on GitHub's Windows image, asking WinRT for them from a test thread crashed the process (traced in CI). A USB hard disk could not be checked here (none attached), so it is on the retest list.
- (2) is gone: the service moves onto the chosen folder in its own process (item 2).
- The service is started plainly: the installed `Synclone.exe` is a windowed program, so it needs no hiding or detaching flags. They stay only for a console build, which is read from the PE header (developer builds, `SYNCLONE_DAEMON`).
- Not changed: rclone keeps `CREATE_NO_WINDOW`. Renaming it would itself be masquerading, a defense-evasion technique. Its login stays out of the command line.

Whether Defender's model still flags the build cannot be tested here. The developer account builds and runs Synclone daily and has never been flagged. The retest is the check, and a signature (1b) gives the files a reputation.

**1b. Signing.** The release workflow signs with Microsoft Artifact Signing through GitHub OIDC: `azure/login` with a federated credential, with no client secret anywhere. `scripts/sign-windows.ps1` signs with signtool, the Artifact Signing dlib (NuGet `Microsoft.ArtifactSigning.Client` 1.0.128) and Microsoft's timestamp server `http://timestamp.acs.microsoft.com`, then checks the signature. It is used:
- for `rclone.exe` before the build. rclone is MIT licensed, which allows it, and its Windows build is published unsigned, so there is no original signature to keep;
- by Tauri (`bundle.windows.signCommand`) for `Synclone.exe`, the uninstaller (`!uninstfinalize`) and the installer.

Signing is on only when the repository variable `ARTIFACT_SIGNING_ACCOUNT` is set, and only for tags and manual runs. Those run in the GitHub environment `release`, which is what the federated credential trusts. Pull requests run in an environment called `pull-request` and never sign. Without the variables, the build succeeds unsigned with a warning. Owner steps: HUMAN_TODO 8.

**2. First-run folder: "the Synclone service did not start".** Reproduced exactly: "moving the Synclone folder: The cloud operation is invalid. (0x8007017C)" is what Windows answers when the old sync root registration is removed while another process is still connected to it. Measured on a stopped service: its pipe went away after 90 ms, but the process, and so its connection, lasted 1.8 s. The app waited only for the pipe and then 0.5 s before starting the new service. Explorer windows, open handles and a deleted old folder do not cause the error (tried).

Why it lasted until sign-out cannot be shown from here. The likeliest explanation is a service that never finished exiting: Defender killed both Synclone processes during this same first run (1a). A killed provider with Cloud Files requests in flight can linger until the session ends.

Fixes:
- The service moves itself, in one process: `location.set` writes the choice, and `run` returns. It releases the old folder first (`Daemon::release`, which disconnects the sync root) and shuts rclone down. `run_from_env` then starts again on the new folder.
- Removing the old registration retries for up to 15 s while another process lets go. Registering retries 0x801F000F ("do not attach the filter to the volume at this time", the filter busy) for about 15 s too. A start of rclone that exits at once (its port taken meanwhile) tries another port.
- If the new folder still cannot be connected, the service goes back to the previous one and records a plain reason (`folder-error.txt`, shown through `settings.get` as `location_error`).
- The wizard waits for the service to answer from the new folder (`wait_service`). Any error shows in plain words with a **Try again** button.
- A service that does not answer is now `rpc::NotRunning`. Windows show "Synclone's background service is not running right now. Try again in a moment." with no pipe name, log path or command; the CLI keeps the technical text.
- A folder with files in it still gets a `Synclone` folder inside it, now for typed paths too. "Your Synclone folder will be: …" shows before Next, and the hint says so.

Tests: `a_new_folder_is_taken_over_once_the_old_service_lets_go` (layer 3: the old provider lets go after 2 s; on the old code `start` failed at once with the same error) and `choosing_the_folder_on_first_run_moves_the_running_service` (whole service, over the real pipe). The WebDriver folder step now checks the shown path and a refusal.

**3. Pause did not stop uploads.** Not reproduced as the owner saw it. A drive paused through `drive.pause` in the full service held these, with every loop running, a scan and a "Refresh":
- in-place saves, ReplaceFile saves, temp-and-rename saves;
- new files, deletes, cloud changes.

What the reproduction did find:
- **A ReplaceFile save made on both sides lost the cloud's change on resume, with no conflict copy.** Editors save this way: the file is renamed to a backup name, the new file takes its name, and the backup is deleted. The engine applied the rename as a cloud move, which carried the website's version off to the backup name; the local file then uploaded as new. Now a rename whose new name is already gone again, with a file back at the old name, is an edit of the old name. The three-way rules then apply and make the conflict copy.
- **Pause rested on each step reading a fresh copy of the drive.** Now every cloud call that moves data (upload, download, copy, move, delete, mkdir) reads the paused flag from the database at that moment, in `engine::cloud`. A refusal is a "wait" for the op runner, not a failure. `update_drive` no longer writes `paused`, so an older copy of a drive written back cannot resume it.
- Resuming makes the drive's waiting ops due at once and scans the drive.

Opening a cloud-only file while paused still downloads it: it is the user's own request, and refusing would make the open fail. OneDrive behaves the same.

Tests: `a_paused_drive_holds_every_change_and_resumes_by_the_usual_rules` (whole service; failed on the old code at the conflict copy) and `a_step_that_read_the_drive_before_the_pause_sends_nothing` (engine; failed on the old code with an upload).

**4. New files were pinned.** Windows copies the pin attributes along with a file. A file dragged in from a folder kept on the device (a OneDrive-backed Desktop or Documents) arrives as "Always keep on this device", and one from a freed folder arrives as "Free up space". Seen directly: a file with `attrib +P` copied in by the Shell, or moved in, kept `0x80000` through the upload. Now, when a file or folder becomes a placeholder after its first upload, it gets no pin state of its own, unless its folder is kept on the device. Test: `files_added_from_a_kept_or_freed_folder_are_ordinary_downloads` (Shell copy and move; kept, freed and plain sources; a kept folder).

**5. Icons needed F5.** Windows does not tell Explorer when a provider changes a pin or in-sync state. A Shell-level change listener (as an open Explorer window uses) heard nothing at all for a folder made in the Synclone folder. Now `SHChangeNotify(SHCNE_UPDATEITEM)` goes out after every such change: pin states (excluded, kept, freed, cleared), marks in sync, folder marks, freeing, reverting on reconnect, and the drive's folder on connect. Test: `explorer_is_told_about_every_status_change` (a folder in no cloud, an upload, disconnect, reconnect).

**6. Installer: for me, or for everyone.** Tauri's `both` mode uses NSIS's MultiUser.nsh. That asks every administrator account for elevation as soon as the installer starts, defaults to all users, and would run the installer elevated even for "just me". So `crates/synclone-app/windows/installer.nsi` is a copy of Tauri's template (tauri-bundler 2.11.0, used by the pinned tauri-cli 2.13.0) with only that part replaced:
- a page "Who should Synclone be installed for?", with **Just for me (recommended)** preselected, which installs in `%LOCALAPPDATA%\Synclone` with no prompt;
- **Anyone who uses this computer**, which starts the installer again elevated with `/ALLUSERS` and installs in Program Files, under HKLM. It is preselected when Synclone is already installed that way;
- an uninstaller that asks for elevation itself only for an all-users copy.

Silent and update runs keep their mode. The app is still started as the user after installing (Tauri's `RunAsUser`).

What each mode means:
- The Cloud Files registration and start at login are per user in both modes. The service runs as each user and registers that user's own folder, and the autostart entry is in HKCU.
- The uninstall hook releases the folder of the user who uninstalls. Other users of an all-users copy keep their files and their own registration, which then points at a program that is gone (their Explorer keeps a dead Synclone entry). Recorded as a limitation; each user should quit Synclone before an all-users copy is removed.

The per-user mode was installed and uninstalled here; the all-users mode needs a UAC prompt, so it is on the owner's list (checklist item 26).

## D-040 Tauri's sign command in the object form, and an unsigned check of it on every packaging pull request

The first signed run of "Windows release" (all six variables set, OIDC working) signed rclone.exe and then failed when Tauri signed Synclone.exe: `Processing -File '"D:\a\...\sign-windows.ps1"' failed: Illegal characters in path`. Cause, read in tauri-cli 2.13.0 (`helpers/config.rs`): a `bundle.windows.signCommand` **string** is split on bare spaces (`command.split(' ')`), so the quotes the workflow put around the script path stayed inside the argument, and a path with spaces would have been cut into pieces. The **object** form `{ "cmd": "powershell", "args": [..., "-File", "<script>", "%1"] }` passes every argument whole; tauri-bundler 2.11.0 builds both the direct calls (Synclone.exe, rclone.exe as a resource, the NSIS plugin DLLs, the installer) and the uninstaller's `!uninstfinalize` line from that same argument list (the latter through `Command`'s Debug form, which quotes each argument; NSIS's template escaping keeps the quotes). `scripts/set-windows-sign-command.ps1` now writes it, for both builds.

So that a quoting mistake fails on pull requests rather than in the release, every unsigned build of the workflow (pull requests touching packaging or the two signing scripts, and manual runs without signing) sets the same command with `sign-windows.ps1` copied into a folder named `sign check (spaces)`, and with `SYNCLONE_SIGN_CHECK` set: the script then signs nothing, only checks it got one existing file and logs its path. A step after the build requires Synclone.exe, rclone.exe, the installer and exactly one NSIS uninstaller temp file (`nst*.tmp`) in that log. This runs the real command through the real Tauri and NSIS, which a hand-written imitation of Tauri's parsing would not. Recorded local run (2026-12-03, tauri-cli 2.13.0, script under a path with spaces and parentheses): the build passed and the log listed Synclone.exe, rclone.exe, five NSIS plugin DLLs, `%TEMP%\nst70E.tmp` (the uninstaller) and the installer.

Also learnt: Entra shows GitHub federated credential subjects in GitHub's ID form for this repository, `repo:seantoler@24786854/Synclone@1474765023:environment:release` (owner and repository with their numeric IDs), not `repo:seantoler/Synclone:environment:release`; HUMAN_TODO 8 now says so.

## D-041 The signing metadata is written without a byte-order mark

With the quoting fixed (D-040), the next signed run signed rclone.exe and then failed on Synclone.exe with signtool's only message, `An unexpected internal error has occurred`, three times. The difference was the host: the workflow's own step runs `sign-windows.ps1` in pwsh 7, while Tauri starts `powershell`, Windows PowerShell 5.1, where `Set-Content -Encoding utf8` writes a UTF-8 byte-order mark (`EF BB BF`, checked on this PC). Reproduced locally with Microsoft.ArtifactSigning.Client 1.0.128 and a placeholder account: with a BOM the library fails in `System.Text.Json` inside `DigestSigner..ctor` (reading the `/dmdf` metadata) and signtool prints the same message; without it, it gets as far as authentication. The script now writes the metadata with `UTF8Encoding($false)` and refuses a file that does not start with `{`. Check mode now writes and checks the metadata too (with placeholder values), so the unsigned pull request build, where Tauri also runs the script under 5.1, catches this class of mistake. signtool's output also goes to stderr when it fails, because Tauri shows only stderr, and the library's real error was hidden.

## D-042 Tauri runs the sign script with pwsh

With D-041 in, signtool got past the metadata for Synclone.exe, and the script then failed on its own check afterwards: `The 'Get-AuthenticodeSignature' command was found in the module 'Microsoft.PowerShell.Security', but the module could not be loaded` (`CouldNotAutoloadMatchingModule`). The build step runs in pwsh 7, so the `powershell` (5.1) child Tauri started inherited pwsh 7's `PSModulePath` and tried to load pwsh 7's copy of the module. Reproduced here under 5.1 with a Core-only `Microsoft.PowerShell.Security` first on `PSModulePath`: the same error. The sign command now runs `pwsh`, the host of the "Sign rclone.exe" step, which has signed and verified in every signed run so far. The script also resets `PSModulePath` to 5.1's own when it runs as Windows PowerShell (checked against the same reproduction), and check mode now calls `Get-AuthenticodeSignature` too, so the unsigned pull request build exercises every command the signing path uses after signtool.

## D-043 The signature check looks inside the installer

The first run with D-042 signed everything: rclone.exe, Synclone.exe, five NSIS plugin DLLs, the uninstaller and the installer, each "Succeeded" with the Artifact Signing certificate. "Check the signatures" then failed: `target/release/Synclone.exe is not signed and timestamped: NotSigned`. That is Tauri by design: tauri-bundler 2.11.0 (`bundle.rs`) copies the unsigned main binary aside, patches and signs it for each bundle type, builds the bundle from it, and then writes the **unsigned, unpatched** original back ("Restore unsigned and unpatched binary"). `target/release/Synclone.exe` therefore never shows what users get. The check now verifies the installer and the copies of Synclone.exe, rclone.exe and uninstall.exe inside it, extracted with 7-Zip (on GitHub's Windows image; checked here that it extracts all three from our NSIS installer), and requires a valid signature, a timestamp and one signer across all of them. The extraction runs on every build, in "Check the installer's contents", so pull requests check it too. Known and accepted: NSIS's `UserInfo.dll` (used by the all-users choice) is not in Tauri's list of plugins to sign; it is unpacked to a temporary folder while the signed installer runs, which SmartScreen does not judge separately.

## D-044 What the 4 Dec retest found: data apart from the program, folder first, release as administrator, background readers

The owner retested Windows release run #25 (6964694, 0.1.0-alpha.1) in the trial account test_user_01. The version stays 0.1.0-alpha.1; nothing is tagged or published. Each finding was first reproduced by a test that failed; the tests are named in PROGRESS.md.

**Program and data apart (findings 1, 9).** The per-user copy was installed in `%LOCALAPPDATA%\Synclone`, which is also Synclone's data folder, and Tauri's uninstaller deletes `$LOCALAPPDATA\${PRODUCTNAME}` whenever its box is ticked or during a reinstall; our own `--uninstall` step also cleaned the state folder unconditionally. Programs now go to `%LOCALAPPDATA%\Programs\Synclone` (the per-user convention Windows uses for VS Code, Teams and others); the data stays put, so a downgrade or a reinstall of an older build still finds it. `Synclone.exe --uninstall` deletes data only with `--delete-data`, which the hook passes only when the box is ticked, and the box now says what it deletes and what it keeps. The previous copy is always uninstalled with `/UPDATE` before an install (our copy of Tauri's `reinstall.nsh`), because an install follows and must keep the folder, its registration and the drives. A copy found in the data folder is moved out: the reinstall page uninstalls it with `/UPDATE`, and since silent installs show no pages, `NSIS_HOOK_PREINSTALL` deletes its program files (only `Synclone.exe`, `rclone.exe`, `uninstall.exe`, `licenses\`). A kept data folder after uninstall would leave stale drives pointing at a released folder, so the uninstall marks the drives as released (disconnected, placeholders gone) and sets `resume_after_uninstall`; the next start reconnects them, and cloud-only files come back as placeholders. `scripts/installer-test.ps1` checks the layout, a same-version reinstall, an uninstall that keeps data, the move out of the data folder and an uninstall that deletes data, on every release workflow build; it refuses to run outside CI.

**The folder first (finding 2).** A first run (no `SYNCLONE_ROOT` and no `folder.txt`) with rclone remotes already configured imported them as drives and registered `%USERPROFILE%\Synclone` before the wizard asked where the folder goes. A first run now starts with no sync root registered (a stub provider in the state folder), imports nothing, and refuses to add, sign in or connect a drive with "Choose where your Synclone folder goes first."; choosing the folder writes `folder.txt` and restarts the service on it, and only then are the remotes imported. An upgrade from a build without `folder.txt` but with drives is not a first run: `folder.txt` is written from the current folder.

**Releasing other people's folders as administrator (finding 3).** The all-users uninstaller runs elevated, possibly as another account, and the old code released only the folder of the account it ran as (and, run as the developer, walked that account's `%USERPROFILE%\Synclone`, which here is this repository: it removed `.git\refs\tags` and wrote the uninstall note into it). Releasing as each owning user would need their logged-on session or credentials, which an uninstaller does not have; an administrator can do every step directly. With `--all-users` and elevation, Synclone now lists `HKLM\...\SyncRootManager\Synclone!*` and, for each registration: removes the cloud-only placeholders and empty placeholder folders under its registered path (never a folder that is not registered: the repository incident), converts the rest to ordinary files, calls `CfUnregisterSyncRoot`, removes that user's Explorer entry from their hive (loading `NTUSER.DAT` and `UsrClass.dat` with `reg.exe` when they are signed out), and deletes the HKLM record. Each user's data folder is deleted or marked for resume like the uninstaller's own. Anything that fails is listed in the closing message with the person's name and the manual `Unregister` command (README, Troubleshooting); nothing is left half-done silently. Not elevated, it says plainly that it cannot release other people's folders. On a first run, a registration of this account left by an earlier install is released before the folder is chosen. Only the release of the account the test runs as can be tested automatically (elevated, in CI); the cross-account case is checklist item 30.

**The navigation pane icon (finding 4).** Registering again rewrote the icon entry but Explorer kept its cached generic icon. After registering, Synclone now tells Explorer about the folder and that icons changed (`SHChangeNotify` with `SHCNE_UPDATEITEM` and `SHCNE_ASSOCCHANGED`).

**Sign-in (findings 5, 6).** rclone opened the browser itself while the wizard also opened it. rclone now runs with `config_auth_no_browser` and Synclone opens the page once; rclone's success page is replaced (`config_template`) by one that says to go back to Synclone. The wizard is brought to the front after sign-in; Windows only lets a background program do that while it is attached to the foreground window's input, so it attaches for that moment.

**Downloads nobody asked for (finding 7).** The Cloud Files API names the process that asked for each download. Every download is now logged with that process (name, PID, package) and shown in Recent activity's details. Requests from a fixed list of Windows background readers (Windows Search's indexer and its hosts, thumbnail and preview hosts, the Start menu and shell hosts, widgets, Phone Link, Microsoft Defender and SmartScreen), from session 0 or from the System process, are refused with "access denied", the same answer a file that is not available offline gives, which these programs handle by skipping the file. The alternatives were worse: marking files to be skipped by the indexer would also hide them from search by name, and refusing every process that is not in the foreground would break copying and command-line tools. A program a person uses (Notepad, Photos, Explorer's copy) still downloads. Each refusal is in Recent activity, at most once per file per 10 minutes. Thumbnails of cloud-only images therefore stay generic until a file is opened; that is what OneDrive does for files that are online only.

**Rename races (finding 8).** A rename queued before an earlier rename of the same file had run, or during the file's first upload, did not know which cloud file it was and uploaded a new one. It now takes the earlier rename's record, renames of one item run in order, and a file renamed while its first upload was on its way is recognised by its fingerprint.

**Start at sign-in by default (finding 10).** A new install (no folder chosen yet) turns on "Start Synclone when I sign in to this computer". A choice already made is kept, and an existing entry is rewritten to point at the running copy, since an update can move the program.

**Tests clean up their registrations (finding 11).** Every test and probe registers with an account named `test-<pid>-<n>` (or `test-<name>`), unregisters in a `Drop` (so also when it fails), and each run sweeps `test-*` registrations whose process is gone. A test that deletes its folder before unregistering leaves a record Windows no longer lists, which only an administrator can remove (the daemon service tests did; they now unregister first); the sweep does that when elevated (CI) through the uninstaller's administrator path, and HUMAN_TODO 4 has the command for this PC.

**Also found and fixed.** A sub-folder the cloud will not list (OneDrive's locked Personal Vault: "ObjectHandle is Invalid", in the round 2 logs) failed every full check of that cloud; it is now skipped for that check, said once in Recent activity, and nothing under it is compared. A folder made directly in the Synclone folder showed sync arrows for two seconds (finding 14); an ordinary item there can never be a drive folder, so it is marked not synced at once. GitHub Actions moved to versions on Node.js 24 (finding 13): checkout v7, upload-artifact v7, download-artifact v8 (downloads by pattern; its path and digest changes do not apply), azure/login v3.

## D-045 What the 5 Dec retest found: freed files, paths that are gone, the uninstaller's window, one-step upgrades

The owner retested the signed Windows release run #31 (0.1.0-alpha.1) in the trial account test_user_01. The version stays 0.1.0-alpha.1; nothing is tagged or published. Each fix has a test that failed first, except where this entry says otherwise.

**F9, a freed file read back as zeros.** Cause, shown by experiment: "Free up space" called `CfUpdatePlaceholder` with the dehydrate flag and no metadata. A file that became a placeholder while it was empty (New > Text Document is uploaded as 0 bytes, then filled) kept that size in the placeholder's own record; after freeing, Windows served everything past the recorded size as zeros and never asked Synclone for data. Passing the file's identity alone did not help; passing its size did. Freeing now restates size, modification time and identity. This is older than PR #16: the call dates from 27 and 29 Nov (5b78397, 7422d7a). The engine then saw an ordinary file where it had recorded a freed one, with no remembered fingerprint, and took it for a local edit: it "uploaded" the zeros. In all three cases in the trial's `rclone.log` nothing was sent, but only because rclone skips a copy whose size and time match the cloud's; that was luck, not protection. Three changes make it protection: freeing keeps the fingerprint; a file recorded as freed that shows up with content is compared with the cloud (hash, or bytes) and is either marked downloaded or fetched again from the cloud, and is never uploaded; and `operations/copyfile` now runs with `IgnoreTimes`, because the same skip would silently drop a real edit that keeps a file's size on a service without modification times (Drime). The last one is checked against real rclone with a local folder, not on Drime itself. A zero-filled file can still reach the cloud in one way: if a person saves it as a new edit; nothing can tell that from intent.

**F6, rename or delete before the first upload.** The upload step ran for a path that no longer existed and rclone answered "object not found", which is not retried, so the step failed for good and raised "Attention needed". When a step fails and the file is no longer what it was when the step started, the engine now looks at the path again after the usual short wait (not at once: a file some program keeps writing would otherwise be retried without a pause) and does nothing more (the rename or delete has its own step). Real failures are worded plainly in Recent activity ("Could not upload X yet. Synclone will try again."), with rclone's text under the entry's details.

**F11, the uninstaller did nothing.** Cause: PR #16's checkbox text contains an apostrophe ("Synclone's") and was written into a single-quoted `System::Call`. NSIS ended the string at the apostrophe, the System plug-in got half a call and crashed (access violation, Application event 1000, module System.dll) while the first page was being built. `/S` shows no pages, so every CI step passed. The text is now passed in a register. A regression from PR #16. CI's installer test now presses the buttons of the real windows (`scripts/installer-gui.ps1`: window messages, no mouse), and `scripts/uninstaller-window-check.ps1` checks any uninstaller's first page on any computer without uninstalling; it fails on run #31's uninstaller and passes on this build's. Also fixed while there: the all-users uninstaller, when it asked for administrator rights, did not pass its folder on (it usually runs from a copy in the temp folder), and closed without a word when the rights were refused.

**F1 and F12, installing over a copy.** Tauri's "Already Installed" page is gone for Synclone (kept only for a WiX copy, which never existed). Installing over a copy keeps its folder and its mode (found by the entry in "Installed apps", this person's first, then everyone's), asks nothing, replaces the files in place and never runs the previous uninstaller, which for run #31 is the broken one. A copy for everyone makes the installer ask for administrator rights at once. "Who should Synclone be installed for?" always starts on "Just for me": it used to read a key that stays behind after an all-users uninstall. Downgrades are installed the same way (Tauri's default allows them); there is no older release to protect yet.

**F3, downloads asked for by explorer.exe: not reproduced, not fixed.** On the development PC an Explorer window with large thumbnails on cloud-only pictures, the same after downloading and freeing them, and Explorer's Home with the pictures in Recent (details and large icons) downloaded nothing. The first two are now a layer 3 test. Refusing explorer.exe outright would break copying out of a drive, and nothing in hand tells a thumbnail read from a copy, so nothing is refused yet. Every download request is now logged with what Windows says about it (priority 0 to 15, whether it was an explicit request for the whole file, the bytes wanted). If the next retest still shows it, that line decides between refusing low-priority reads from explorer.exe and registering a thumbnail provider for the Synclone folder (as OneDrive does), which is the larger piece of work.

**F10, several uploads for one save.** The trial's `rclone.log` shows the second transfer replaced identical content and a third only changed the time. Notepad's exact sequence was not reproduced (an in-place save in the tests gives one upload); the fix is by reasoning from that log: a file whose time changed but whose size did not is compared with what was uploaded (hash, or bytes up to 8 MiB) and is not uploaded again when it is the same.

**F8, arrows on a stray folder.** Measured: 0.1 to 0.25 s from creating the folder to "not synced". Windows draws arrows for anything new in a sync root until the provider marks it, and the mark cannot be inherited from the Synclone folder (setting it on the folder is ignored). That is the floor; the test now samples every 15 ms and allows no arrows after half a second.

**F7** emptying the Trash is logged per item. **F4** opened entries are keyed and stay open across the 5-second refresh; long lines wrap. **F2** no test registration was left by this session's runs; the one test that deletes a registered folder on purpose now cleans up also when it stops halfway.
