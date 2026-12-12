# Progress

_Last updated: 2026-12-11 (alpha.2 approved as it is, release notes in main at c9b057a, tag and publish with the owner; progressive hydration on branch `progressive-hydration`, not merged; its round waits for the published alpha.2)._

## Current work: progressive hydration, branch `progressive-hydration` (asked 11 Dec)

The owner released alpha.2 as it is, with Explorer's 0% as a known behaviour. #39 (release notes) merged as c9b057a; the steps to tag and publish are HUMAN_TODO 16 (in PR #40, not merged). Then, on a new branch from main, not merged without the owner's word: progressive hydration (D-067).

- [x] Failing Windows-level tests first (`crates/synclone-provider-windows/tests/progressive.rs`). Under the old registration: the copy engine's first bytes came at the end, with 0 of 97 progress calls in the first four fifths of the download. Content that did not match the cloud was handed over whole.
- [x] Registered with `HydrationType::Progressive`. The copy engine's first bytes now come at 434 ms of 4299 ms, with 77 of 97 progress calls in the first four fifths, before Synclone's own progress reaches 100.
- [x] Found: a program opening a file the ordinary way waits in the *open* until all of it is here, under either registration (3795 ms open, 92 ms read; most likely the antivirus scan on open). Only copying moves; D-067 says so, and the release notes must not promise more.
- [x] Safety (D-067):
  - the last ≤ 1 MiB is held until the size and the content check pass (the cloud's hash as it streams, quickxor checked against rclone; otherwise the SHA-256 last synced, or one more look at the cloud's file);
  - one download per file, with Windows' further requests waiting on it;
  - a download cancelled, failed or cut by a crash leaves a cloud-only file (dropped at once, or at the next start).
- [x] Existing users: the registration is changed in place by the start that runs anyway. Tested: no event, no file changed, nothing transferred, the policy reads Progressive. D-067 also records what the Arborclone rename needs (a frozen sync root id).
- [x] Kit check 12, tightened: at least three falling readings of Explorer's dialog while Synclone's download is under way, the first fall before Synclone reaches 50%; each reading carries Synclone's percentage. Failed runs still report every reading. The service's trash is emptied (through the guard) for every drive whose large file was written, passed or failed. `kit_check12_explorer.rs`: 9 tests.
- [x] alpha.2 published by the owner (tag on c9b057a); #40 merged. Snapshot "Agent - alpha.2 installed (signed release), three clouds, one-folder drives (12 Dec)": the signed alpha.2 installed over the alpha.1 snapshot, its test accounts recorded for the guard.
- [x] **The round on this branch's build (c500da0), upgrading over alpha.2, run `20261212-025023`.** Upgrade and installer check 4 of 4. Desktop checks 22 of 22 in each mode. Kit, whole clouds: 74 passed, 3 failed (12 on all three); one folder: 76 passed, 4 failed (12 on all three; 6a on Drime, known). Check 11 passed on all three. No service asked for a slower pace or refused. Requests (Synclone + kit), whole clouds: Google 1415 + 87, Drime 1462 + 92, OneDrive 1580 + 85; one folder: 1354 + 88, 1399 + 92, 1323 + 85. Every hash matched.
- [ ] **Check 12 still fails: the branch does not move Explorer's copy dialog.** Every reading (seconds since the copy began, Synclone's percentage): Google whole cloud 8.00 GB at 4 s (1%), 3.07 GB at 120 s (100%), 861 MB at 122 s; Drime whole cloud 8.00 GB at 2 s (0%), 3.36 GB at 100 s (100%), 1.36 GB at 101 s; OneDrive whole cloud 2.00 GB at 3 s (12%), nothing else; Google one folder 8.00 GB at 2 s (0%), 2.90 GB at 124 s (100%), 970 MB at 126 s; Drime one folder 8.00 GB at 2 s (0%), 2.42 GB at 98 s (100%), 810 MB at 100 s; OneDrive one folder 2.00 GB at 2 s, nothing else. The registration in the machine reads Progressive (the in-place update works), but Synclone's log shows Explorer's copy (Shell.Application CopyHere, the shell's copy engine) asks for the whole file in one *explicit* request (bytes 0 to the end) before copying anything, unlike CopyFileEx, which the branch's tests used and which asks in 1 MiB pieces. So the tests proved the wrong copy path. Not fixed; next: a Windows-level test through the shell's own copy engine, then try per-request progress (`CfReportProviderProgress2` with the request key and session).
- [x] The first attempt (`20261212-004152`) was cut 1.5 h in: Windows Update restarted the machine (event 1074). The kit now holds Windows Update for a round, stops when the machine restarts, and cleans up run folders an interrupted run left (D-068); the second attempt removed the 11 Dec interrupted run's folders and a 10 Dec one from all three clouds, the service trash emptied through the guard. Found there and fixed: the kit's "I emptied it" answer missed drives whose id had not been through check 11 (an Int32 key looked up as Int64).

## Earlier: post-release batch 1, then the alpha.2 round (asked 10 and 11 Dec)

Pull requests are merged only at the owner's word. No tag, publish or release.

- **Merged into main:** #32 (issue #31, D-059; version 0.1.0-alpha.2; the kit's waits by a stopwatch, D-063). #35 (#33's work: Remove a drive, the account per drive, D-061; #33 itself was merged into #32's branch by mistake, so #35 brought it to main). #36 (the kit empties a service's own trash only for the recorded test accounts, on a recorded snapshot, D-064).
- **Merged: #37 `drime-stall`** (rebased on main after #36, merged at the owner's word once its CI passed): whole files read off the service's async workers, so it answers during a 4 GB upload (D-065); an upload never goes ahead with the size and time of a file still being written (found in the first of five Drime runs: 4 GB sent twice); a folder the cloud will not list, such as OneDrive's Personal Vault, asked again only when it changes, and an empty one not shown (D-066). Five Drime runs of check 12 on build f573e08: all passed (11 Dec).
- **#38 `installer-test-flake`:** the CI installer test removed the uninstaller's folder with a question a console-less shell cannot show (PowerShell 7: "Object reference not set"); fixed without loosening.
- **#34 `progress`** (rebased on main; not to be merged until the owner says): per-file progress (D-062), kit check 12. Added on the rebase: check 12 timed by the stopwatch again (the dropped merge commit had done that); the trash emptying asks #36's guard; check 12 fails unless Explorer's remaining size is read at least three times, falling, during the copy (`kit_check12_explorer.rs`); D6 makes `what?.txt` and `star*.txt` where the cloud refuses `nul.txt` and `aux.txt` (OneDrive; tried in the test OneDrive: stored as look-alike characters, listed back with `?` and `*`).
- **Merged: #34 and #38** (11 Dec, at the owner's word). Main's head: f656783.
- **The alpha.2 round on main's head** (run `20261211-150149`; installer built on this PC from f6567832a1f1 exactly, as signed builds are made only for tags; from the new snapshot "Agent - alpha.1 installed, three clouds, one-folder drives (11 Dec)", the signed alpha.1 installed over the 10 Dec snapshot). Upgrade over alpha.1 and the installer check with uninstall: 6 of 6. Desktop checks, both modes: all passed (Google 6, Drime 8, OneDrive 6 including D6 now, machine 2). Kit, whole clouds: 75 passed, 2 failed (12 on Google Drive and OneDrive); one folder: 78 passed, 2 failed (12 on OneDrive, 6a on Drime). Check 11 passed on all three. No service asked for a slower pace or refused. Trash emptied only through the guard (D-064).
- **Check 12 fails on Explorer's progress, a real finding.** A diagnostic run that logged the copy dialog every 0.4 s (`20261211-171133`): the dialog says 0% complete for the whole download (about 115 s on Google Drive, 12 s on OneDrive) while the service's percentage rises 0 to 100; it moves only in the last seconds, copying the file once it is here (3, 77, 89, 99, 100 %). The remaining size likewise stays at 8.00 GB (2.00 GB) until then. Cause: the sync root is registered with full hydration (`HydrationType::Full`, provider.rs), so Windows holds the copy's first read until the whole file is down; the progress Synclone reports (`CfReportProviderProgress`) does not move the copy dialog. Drime and Google one-folder passed only because three readings fell in those last seconds. D-062's line that Explorer's progress shows the download is corrected there. Not fixed; the owner decides (progressive hydration is the likely change).
- **Next:** the owner's decision on Explorer's progress before alpha.2; then release notes (drafted in `.github/release-notes.md`) and the tag, at the owner's word.

### Batch 1's first round (10 and 11 Dec)

**The round** (installer built from the combined code at 9651198 on the local branch `integration-batch1`, not pushed; from the snapshot "Agent - three clouds, one-folder drives, build fe5196b (10 Dec, OneDrive back)"; new snapshot "Agent - batch 1 round, build 9651198 (10 Dec)"). Runs `20261210-210322` (full), then `20261210-233406` and `20261211-001123` (checks 11, 12 and 9 again after the kit's fixes).
- Upgrade over the snapshot's build, the installer check with uninstall and reinstall: 6 of 6. Desktop checks, both modes: all passed (Google 6, Drime 8, OneDrive 5 and 1 skipped, machine 2).
- Kit, both modes: checks 1 to 10 passed on all three except 6a on Drime in one-folder mode (below). Check 10 (#31's sequence with Empty Trash) passed on all three in both modes.
- Check 11, Remove and add back: passed on all three one-folder drives, the cloud unchanged, the same name, the same account (the test account's email) shown; not applicable on whole-cloud drives. Its first run failed on two kit faults (D-061).
- Check 12, the large file, five times per service over the runs: all passed with matching SHA-256 except once on Drime (below). The copy dialog's remaining figure is twice the file: 8.00 GB for 4097 MB, 2.00 GB for 1024 MB (D-062).
- No service asked Synclone or the kit for a slower pace, or refused, in any run.

**Kit faults found and fixed in the round:** the clock jumping after a restore (D-063); check 11's account read and its whole-cloud guard; the kit's own cleanup of a leftover folder now answers "I emptied it"; `-Only` arriving as one text through `powershell -File`; the runner's test for a desktop already on the screen (it read `$Matches` after another `-match`), and a session on the screen is now cut off and put back; the copy dialog's *More details* opened; the services' own trash emptied after every run (Drime through its API, as rclone cannot).

### Open after batch 1

- **Drime, 6a, one-folder mode, once:** no download and nothing compared after the rename, but the file's Modified time became Drime's time for the move (1 s after it). It passed in whole-cloud mode the same round. Not fixed.
- **Drime, check 12, once in five 4 GB runs:** the service did not answer for 5 s. Cause proven and fixed in #37 (D-065).
- **OneDrive's Personal Vault** listing error recurred in rclone's log. Fixed in #37 (D-066).
- **Known issue, for after alpha.2: OneDrive names with full-width characters.** Synclone uses rclone's default name encoding for OneDrive, which stores `?`, `*`, `:` and other characters Windows and OneDrive refuse as full-width look-alikes (`？`, `＊`, `：`) and turns them back on listing. A real OneDrive file whose name holds `？` therefore reaches Synclone as `?` and is listed as not synced ("Windows does not allow the character '?'"), although Windows could hold its real name. Seen while giving kit check D6 two items on OneDrive (11 Dec: `what?.txt` made through rclone was stored as `what？.txt`). Not changed for alpha.2; the likely fix is to list OneDrive without that decoding, or to map the look-alikes back on this side, with a test either way.
- Not run: the two-account uninstall in the machine (needs a second local account, HUMAN_TODO 15); the removable-drive check stays manual.

## Earlier: two pieces asked for on 10 Dec, each its own pull request

The owner wants the agent to run the retests itself in the Hyper-V machine "Synclone-Test". Part 1: OneDrive will not connect on a new personal Microsoft account (possible release blocker). Part 2: a runner that drives the test machine.

The machine can be reached since the owner signed in again (HUMAN_TODO 7, done). The agent drives it from this PC: PowerShell Direct with the tester credential, and a scheduled task with an interactive sign-in for whatever must run on tester's desktop. Snapshots made by the agent: "Agent - as found 10 Dec, before the first agent run" and "Agent - three clouds signed in, whole-cloud drives, local build fe5196b (10 Dec)".

### Part 1, branch `onedrive-personal-drive` (D-052)

- [x] **O1** Cause found by reading rclone 1.76.0: Synclone answers rclone's "which drive" question with rclone's default, the first drive of Microsoft's list, and stopped at the error. Fixed: the first drive that can be read is connected. Failing test first, against a stand-in that returns such a list.
- [x] **O2** A failed sign-in is one plain paragraph; the technical text is under "Details".
- [x] **O3** Test added for the Personal Vault on a whole drive; it passed without a change (D-052 says what that does and does not show).
- [x] Checked in the test machine with installers built on this PC from the branch (a6d124a, 030fe42, fe5196b): OneDrive connects; the drive is Microsoft's own drive for the account (same ID as `/me/drive`); a file made in the machine is on onedrive.com (screenshot) and a file made in the cloud appears and opens in the machine. No password was needed: Edge's session was enough.
- [x] The account's list of drives (the old logs did not hold it; the sign-in now logs it): four "personal" drives, three GUID-named ones with "b!" IDs that cannot be read, and "OneDrive" third. D-052.
- [x] The Personal Vault on the real OneDrive: quiet, as asked. On the way: its warning is logged once, and a deleted folder is no longer reported with the vault's line. D-052.
- [x] At the owner's word, the fault with cloud-only entries (D-053) ships in this pull request; checked on the real OneDrive.
- Last local run: `cargo test --workspace --no-fail-fast`, 59 test binaries, 368 passed, 0 failed; clippy clean.

### Part 2, branch `vm-runner` (on top of Part 1): the runner (D-054)

- [x] The runner, `scripts/retest/vm-run.ps1` with `vm-guest.ps1`: restores a snapshot, puts tester's desktop on the machine's screen, copies in an installer (signed or built here) and the kit, installs, connects the test drives from the sign-ins in the machine, runs `installer-check.ps1`, `retest.ps1` and `desktop-checks.ps1`, copies the reports to `target\vm-runs\<time>`, prints a summary per drive.
- [x] The kit against a whole cloud (`retest.ps1 -WholeCloud`) for accounts whose top holds `synclone-throwaway-account.txt`; the `_synclone-test` guard for everything else.
- [x] The manual page's steps as `desktop-checks.ps1`: D1 Home, D2/D3 Send to, D4 Compress to, D5 icons, D6 What needs attention, D7 Windows Security's history, D8 navigation pane, D9a/D9b Drime's website editor (Edge in the machine, mouse and keys). `docs/RETEST_MANUAL.md` is down to how the windows read and the installer part.
- [x] The three tests PR #24 left out: two engine tests and two layer 3 tests. **One failed on main and found a fault, fixed:** a folder deleted in the cloud that held entries never downloaded was made again in the cloud, empty, with every folder inside it (D-053; shipped in Part 1's pull request at the owner's word).
- [x] How to refresh the snapshots: `scripts/retest/README.md`.
- [x] The owner signed in again on 10 Dec; Microsoft went on refusing programs for a quarter of an hour, then stopped (HUMAN_TODO 12). Pull requests #25 and #26 were merged on 10 Dec at the owner's word.
- [x] **The full round on all three clouds, `20261209-192312`** (local build fe5196b, both modes). Installer check 4 of 4. Kit, whole clouds: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive (6a); OneDrive 21 passed, 1 skipped; nothing failed (8a and 9b passed). Kit, one folder: Google and Drime as before; OneDrive 20 passed, **2a failed** again with the `mkdir` `itemNotFound` entry (finding 2 below, now twice). Desktop checks, one folder: Google 5 of 6, Drime 7 of 8, OneDrive 4 of 5 and 1 skipped, machine 2 of 2. Desktop checks, whole clouds: **did not run.**
- [ ] **Open from that round, not yet looked into further:** (a) the whole-cloud desktop checks stopped for every drive because on OneDrive `look on this device.txt` still showed the cloud icon 45 s after it was opened: either OneDrive was slow or a download did not happen, not known; and one drive not ready should not stop the others. (b) D3 on OneDrive: the script took Windows' own "Compressing..." box for an error (the picture shows the box at work); a fault of the check. (c) D6 on Google: the window was open with its heading and no items when the script read it; D6 on Drime then waited in vain for the list to empty. Both passed in the two rounds before; whether the check reads too early or the window was empty is not known.

Rounds in the machine, local build fe5196b (reports in `target\vm-runs`, not in the repository):
- `20261209-124801`, kit only, both modes: installer check 4 of 4. Whole clouds: 67 passed, 0 failed, 1 inconclusive (Drime 6a), 2 skipped. One folder: 1 failed, **8a on Drime**.
- `20261209-140841`, with the desktop checks, both modes: installer check 4 of 4. Whole clouds: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive (6a); OneDrive 20 passed, **2a failed**. Desktop checks: Google 6 of 6, Drime 6 of 6, machine 2 of 2; OneDrive 5 failed and 1 skipped, all after Microsoft withdrew the sign-in. One folder: Google and Drime all passed (6a inconclusive on Drime), desktop checks 6 of 6 each; OneDrive not connected.
- D9a and D9b, run by themselves on the one-folder Drime drive afterwards: both passed.
- `20261209-160128`: **the runner's own failure.** With OneDrive's sign-in dead the connect step's cloud calls never ended, and the kit stopped at the first cloud it could not read. Both fixed (4f974c3).
- `20261209-163552`, the round after that fix, both modes, OneDrive's sign-in still dead: installer check 4 of 4. One folder: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive (6a); desktop checks Google 6 of 6, Drime 8 of 8 (with D9a, D9b), machine 2 of 2; nothing failed. Whole clouds: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive, **8a failed again**; **9b failed** (status stayed "Syncing", 4 waiting, with the dead OneDrive drive connected); desktop checks Google 6 of 6, Drime 8 of 8; OneDrive left out of the kit with one failure line, and 5 desktop checks failed on it, all from the dead sign-in.

Known failures and findings of those rounds, **not fixed** (not part of this work):
1. **8a on Drime, twice in four rounds:** two files with the same content swapped between two drives at the same moment are read in the Drime drive as a rename, so the file moved out is renamed in the cloud when it should have stayed. Passed in the other rounds; both failures were in rounds where a OneDrive drive was among the drives.
2. **2a on OneDrive, once:** a new folder's `mkdir` got `500 itemNotFound` from OneDrive; the upload then worked, but a "Could not sync" entry stayed in What needs attention. A passing error of the cloud should not end as an entry.
3. **A sign-in withdrawn by the cloud:** the log warns every 20 s, downloads fail with wording about the network, a new file keeps its arrows. What the tray and What needs attention say then was not looked at. In the last round the drive read "connected" and the status never left "Syncing" (4 waiting), which failed 9b.
4. Windows Terminal shows the window of the runner's scheduled task although it is asked to be hidden. Harmless so far.
5. Left in the throwaway accounts: `_retest-manual` at the top of Google's and Drime's clouds, from a clean-up that stopped when OneDrive refused (the clean-up now goes drive by drive).

### The follow-up to the first three-cloud round, branch `passing-cloud-errors` (D-055)

- [x] **2a on OneDrive:** OneDrive answered `itemNotFound: Item not found` to making a folder inside a folder made a moment before; Synclone read "not found" as final. A new folder is now asked for again and never given up at that answer. Five engine tests, all failed before.
- [x] **A service that refuses an account for a time** (Microsoft, some hours on 9 and 10 Dec): the drive waits, says so in plain words ("Waiting for OneDrive" in the tray, a sentence in the drive's Details, one line in Recent activity), asks once a minute and later once in five, fails nothing for good, and carries on at the first answer. Three engine tests (two failed before) and two for the headline.
- [x] **The kit:** the cloud icon after 45 s was the kit not opening a file an earlier run had left in the cloud; a drive that is not ready no longer stops the others; D3's progress box; D6 read while the list was replaced, and its two files always removed.
- [x] **Counting and pacing:** requests per cloud in every report and in the runner's summary, with whether a service asked for a slower pace; the kit's own questions two seconds apart, three seconds between checks.
- Local: clippy clean; `cargo test --workspace --no-fail-fast`: 60 test binaries, 378 passed, 0 failed; the kit with `-Local`: 46 passed, 2 skipped.

**The round on that build, `20261209-211610`** (local build b8513f5, three clouds, both modes). Installer check 4 of 4. Desktop checks: every one passed on every drive in both modes (Google 6, Drime 8, OneDrive 5 and 1 skipped, machine 2). Kit, whole clouds: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive (6a), **8a failed**; OneDrive 21 passed, 1 skipped. Kit, one folder: Google 21 passed, 1 skipped; Drime 21 passed, 1 inconclusive (6a); OneDrive 20 passed, 1 skipped, **2d failed**. No service asked for a slower pace or refused. Requests to rclone per cloud over the whole round (Synclone's plus the kit's): Google Drive about 2,190, Drime about 2,040, OneDrive about 2,420.

### After the round `20261209-211610`, branch `moves-between-drives` (D-056)

- [x] **8a:** a file that came in from another drive, beside one of the same size and time that had just left, was read as a rename and renamed in the cloud. Fixed; engine tests (the logged timing failed before), a layer 3 guard.
- [x] **2d:** a listing landing between a rename and its answer took the record away; the next rename of the chain uploaded the file as new. Fixed; engine tests with the stand-in answering a rename late (failed before, ending exactly as the round did).
- [x] **A sign-in gone for good:** one item in What needs attention with "Sign in again", at once for an invalid sign-in and after a day of a hold; the button signs in anew, checks it is the same account and carries on. Engine tests and one through the service.
- [x] **The CI test that timed out three times by 8 Dec (D-051), and on #29:** the check of a deleted drive folder was put off again by every waiting step, forever while a few waited out of step. Fixed; engine test (failed before).
- [x] **2d on Drime (round `20261209-232213`):** a rename ran before an older one of the same file that was waiting its turn. Fixed; engine test (failed before). Logging added for the exact trigger.
- [x] **The kit told to slow down:** Drime's 429 to the kit failed check 5 and was not in the summary; now asked again after a pause and counted.
- [x] **Memory (D-057):** the run stopped for low memory was 24 compilers (17.9 GB) and 17 linkers (8.6 GB) at once beside the 8 GB test machine; the tests stay flat. Builds capped at 8 jobs here; the runner shuts the machine down after a round and starts none during a build.
- [x] **Round `20261210-011913`** (local build 3158540, three clouds, both modes): **passed**. Installer check 4 of 4. Desktop checks all passed (Google 6, Drime 8, OneDrive 5 and 1 skipped, machine 2) in both modes. Kit, both modes: Google 22 passed, 1 skipped; Drime 22 passed, 1 inconclusive (6a); OneDrive 21 passed, 1 skipped. 8a and 2d passed on every drive; the new log shows renames of the chain waiting for the older one, and no "not in the cloud yet". No service asked Synclone or the kit for a slower pace or refused.
- [ ] **Open, found on the way:** a POSIX-style rename between two drives' folders is seen as a delete (the cloud keeps the file; it shows in Synclone's Trash).

## Earlier: what the 8 Dec retest found (D-051), merged as pull request #24

Build #56 (91c3f6a) was retested on 8 Dec in a Hyper-V machine, the kit's first run against real clouds: 41 passed, 4 failed, 1 skipped; all passed on Drime; the installer check 6 of 6; the manual page passed on both drives. Evidence in `target\retest-vm-2026-12-08` (not in the repository). Causes, fixes and what is not known are in D-051.

- [x] **B1** A conflict copy was itself taken for a conflict (five deep on OneDrive). The copy's own look ran beside the step still uploading it, which Refresh makes happen. **Not from pull requests #19 to #23:** the code is from 27 Nov, and the new tests fail the same way on dcdd0fb (build #46). Fixed: the step keeps the copy's name to itself until the copy is uploaded and recorded; a recorded conflict copy is never judged a conflict.
- [x] **B2** Refresh did not answer in 300 s: a fault of its own (it ran "until idle" and made every wait due again each round), set off by what B1 and B3 left. Fixed: Refresh makes waits due once, leaves waiting and failing steps to the service's loop, and the service answers after 30 s at most while the work goes on.
- [x] **B3** A folder deleted in the cloud stayed here and its "What needs attention" entry came back: OneDrive answers a question about a path in a deleted folder with an error; folders inside a deleted folder were never looked at; a failed step was never dropped. Fixed, all three; the state build #56 left clears up by itself.
- [x] **D1** "What needs attention": Close and "Try all again" stay at the window's bottom edge.
- [x] **Kit** K1 `installer-check.ps1` finds the installer or says what it needs (no prompt); K2, K3 `INCONCLUSIVE` as a result of its own, 2e far more likely to catch the upload, 6a says whether Drime moved the time; K4 clean-up looks and fails with `NOT CLEANED UP`; K5 renaming a drive's folder is supported today (D-022) and is the new check 8d.
- [x] **CI timeouts** looked into, **not explained**: B1 was the suspect for the two conflict tests, but `a_deleted_conflict_copy_does_not_come_back` timed out once here with B1 fixed (one of three whole-workspace runs; 14 runs afterwards passed), so B1 is not its cause, or not alone; the drive-folder one has nothing to do with B1 or B2. No timeout lengthened, no test changed except that the drive-folder wait prints what Synclone knew. D-051.
- [x] **Found by CI on this pull request:** the service starting again on a newly chosen folder ended with "Access is denied" when a program was still connected to it (an old race, also seen once on 8 Dec). Fixed with a test; D-051, last paragraph.
- [x] **Found by CI on this pull request, second run:** the new layer 3 folder test failed in one of two Windows jobs: a folder inside the deleted folder was made again in the cloud and kept. Reproduced here under load (1 in 11). The folder rule is now: kept only for something that is on this computer alone. Two engine tests, both failed before. Which of two known ways it happened in CI is not known. D-051, last paragraph.
- Last local run after that: `cargo test --workspace --no-fail-fast` 58 test binaries, 354 passed, 0 failed; the layer 3 folder test 25 times under load, 25 passed.
- [x] Docs: D-051, HUMAN_TODO 6 (the next round), `docs/MANUAL_CHECKLIST.md` items 49 to 53, `docs/RETEST_MANUAL.md`, `scripts/retest/README.md`.
- [ ] The owner's next round in the virtual machine (HUMAN_TODO 6, "The round after the 8 Dec fixes").

Recorded runs (2026-12-09, this PC, Windows 11 26300):
- `cargo test --workspace --no-fail-fast`: 58 test binaries, 350 passed, 1 failed: `a_deleted_conflict_copy_does_not_come_back` timed out (see "CI timeouts" above and D-051); it passed in the 14 runs made afterwards. The run before it, against the first form of the B3 change, had 347 passed and 1 failed: the new layer 3 folder test, which found a real fault in that change (D-051, B3).
- `synclone-provider-stub --test dec8_retest`: 19 passed. `synclone-provider-windows` (all its tests, layer 3 included): 4 runs, all passed.
- WebDriver, `SYNCLONE_WEBDRIVER=1 SYNCLONE_WEBDRIVER_ATTENTION=1`: `attention_buttons_stay_in_reach_with_two_items` failed before the D1 change and passes after.
- The kit, `retest.ps1 -Local`: run `_retest-20261209-015647`, 46 passed, 0 failed, 0 inconclusive, 2 skipped (6a is for Drime only); 2e caught its upload on both drives. The run before it failed 8d on both drives: the check counted Trash entries that earlier checks had left; it now compares before and after.
- `installer-check.ps1` with no arguments and no installer: says what it needs, exit 2.

Not verified: anything of this round against the real OneDrive or Drime (the agent has no sign-in and must not use the owner's); what OneDrive answers about a file whose upload is still running; the Windows Recycle Bin with the 287-character name left in the virtual machine; the kit's new checks against real clouds.

Known flakes, unexplained and unchanged: `deleting_the_drive_folder_disconnects_without_touching_the_cloud` (CI only so far), `a_deleted_conflict_copy_does_not_come_back` (CI, and once here on 9 Dec with the B1 fix in), `a_conflict_on_a_drime_like_drive_ends_in_sync` (CI only so far).

## Earlier: the retest kit (D-049), then other cloud services

The owner retested each build by hand for a week, about 70 minutes a round, and each round found something new. Asked for, as two pull requests: **A**, most of that retest as a script run in the test account; **B**, where Synclone stands on cloud services other than the three priority ones (audit of the pinned rclone, an explicit comparison method per drive, `docs/PROVIDERS.md`, a WebDAV plan). The version stays `0.1.0-alpha.1`; no tag, nothing published. **Neither is to be merged without the owner's yes.**

### Part A, branch `retest-kit`

- [x] `scripts/retest/retest.ps1`: checks 1 to 9 of the retest list on the test drives, through the service's own interface (a fixed list of calls) and the bundled rclone, everything inside `_retest-<time>` of each drive; `report.txt` and `logs.zip` under `C:\Users\Public\synclone-retest-<time>\`; exit code 0 only if every check passed. Options: `-Drives`, `-LargeFileMB`, `-KeepRunFolder`, `-TimeoutScale`, `-PrepareManual` / `-RemoveManual`.
- [x] `-Local`: the same checks against a developer build on two drives backed by rclone's local backend, nothing of the developer's own Synclone or rclone used. Runs in `ci.yml` on Windows; the release workflow runs it against the installed build (`-InstalledCopy`).
- [x] `scripts/retest/installer-check.ps1`: the new installer over the running copy; with `-AlsoUninstall`, uninstalled keeping settings and installed again. No administrator. Exercised by the release workflow on its runner.
- [x] The release workflow uploads the kit as the artifact `synclone-retest-kit` (not a release asset).
- [x] The service's `status` carries the build's commit (from `GITHUB_SHA`), for the report's first lines.
- [x] **Found by the kit's first full run and fixed:** a save that replaces the file (Windows' ReplaceFile without a backup name; Word) left `name~RF....TMP` / `~WRL....tmp` in the cloud for good. A rename to a name that is never synced is no longer sent to the cloud. Tests (`rename_races.rs`, each failed before): `a_save_that_replaces_the_file_leaves_no_temporary_file_in_the_cloud`, `a_save_the_way_word_does_it_leaves_no_temporary_file_in_the_cloud`, `a_file_renamed_to_a_never_synced_name_is_not_renamed_in_the_cloud`.
- [x] `docs/RETEST_MANUAL.md` (one page: what only a person can check, each step naming the files that must show the cloud icon first); HUMAN_TODO 6 rewritten around the kit; `scripts/retest/README.md`.
- [ ] The owner's first run in the test account (HUMAN_TODO 6). The kit has never met a real cloud.

Recorded runs (2026-12-08):
- The kit, `-Local`, Windows 11 (26300), Windows PowerShell 5.1, developer build: **44 passed, 0 failed, 2 skipped** (6a on both drives: the local backend does not move a file's time as Drime does), 5 min 33 s. Before the engine fix the same run reported 6 failures, all from the temporary file (3a and 3b: a temporary file in the cloud; 8c: it was downloaded after connecting again).
- `-Local -PrepareManual`: both drives ready, each file with the icon its step needs.
- Local: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace --no-fail-fast`: 312 passed, 0 failed.
- CI on 9ca65d7: the kit's `-Local` run passed on the Windows runner (`ci.yml`), and so did the kit against the installed build in the release workflow. `installer-check.ps1` ran there for the first time: 5 of 6, the sixth being the check's own wrong expectation about an empty Synclone folder (fixed in 079e44a). One of the two CI runs failed in the layer 3 test `deleting_the_drive_folder_disconnects_without_touching_the_cloud` ("timed out waiting for: drive disconnected"); the same commit passed it in the other run and locally, and the test carries a note that CI once timed out there. Not changed, not skipped: recorded here as a known flake.

Not verified: everything about real clouds (timeouts, check 6a, the large-file option); `-RemoveManual` in a later process than `-PrepareManual`; `installer-check.ps1` in a standard account with real drives (the runner is an administrator with no cloud connected and an unsigned build; there it is run with `-AllowUnsigned` and the administrator condition lifted).

Seen in CI on the last commits (2026-12-08), recorded as they were:
- Windows, one of two runs of b2d4d49: `a_new_folder_is_taken_over_once_the_old_service_lets_go` failed in its setup with "rclone starts: 401 Unauthorized". Two rclone services started in parallel met on one port; the start already tried another port when rclone "exited right away", and now does so for this shape too. No test forces the race.
- macOS, twice: the job was cancelled by GitHub after about 15 minutes with "The job was not acquired by Runner of type hosted" (no macOS runner free). Nothing ran; the same commit's other macOS job passed.
- The release workflow's installer-check step timed out once in its own setup (waiting for the installed copy to take its folder); it now waits 300 s and prints the service's log if that happens again. It passed on the next run.

- After the merge, CI on main (d433f80): the kit's check 2e failed on the Windows runner; a half-written upload's working file (`movie final.bin.aaa1c01f.partial`) had been taken in from a cloud listing as a file. Fixed on branch `partial-names` (D-050 addendum), with a test that failed before.

### Part B, branch `other-clouds` (on top of `retest-kit`)

- [x] The audit: `scripts/provider-audit.py` writes `docs/PROVIDER_AUDIT.md` and `docs/provider-audit.json` from the pinned rclone's own data (`rclone config providers`), file IDs from rclone's source (`scripts/rclone-file-ids.txt`); notes and groups are documentation and are marked so. CI checks that the files match.
- [x] The way a drive tells changes is explicit (`compare::CompareMethod`): content hash; else size and modified time; else size with the content deciding when the time is new or missing (the service's name for the content on Drime, else reading the file back). Logged at connect, in the "Connected" entry's details, in `drive.list` and in the drive's Details window.
- [x] Reading back when in doubt now holds for **every** drive with neither a hash nor kept times, not only Drime. Before: a restamp was a download, a restamp under a local edit a conflict copy, the Trash refused a restamped file, and a missing time counted as "unchanged". Tests: `tests/other_clouds.rs` (11; four failed before), unit tests in `compare.rs`.
- [x] `docs/PROVIDERS.md` (tested / should work, not tested / needs care / not a place for a synced folder / wrappers) and the README section "Which cloud services work".
- [x] `docs/plans/webdav.md`, with a first automated test against `rclone serve webdav` (`crates/synclone-rclone/tests/webdav.rs`); the feature is not built.
- [x] `docs/plans/missing-sync-clients.md`: a plan only.
- [ ] Not done, by design: no service was added to the wizard, nothing about WebDAV was built.

Recorded runs (2026-12-08), Part B:
- Local, Windows 11 (26300): `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace --no-fail-fast`: all passed (count in the pull request).
- `python scripts/provider-audit.py --check`: matches rclone v1.76.0.

Not verified, Part B: no service other than OneDrive and Drime has been run with Synclone; the read-back's cost on a real service other than Drime; the Details window's new line in the running app; whether rclone's data is identical on the macOS and Linux builds of the pin.

## Earlier: Drime content signal (D-048), merged as PR #20


The owner gave a Drime API token to measure what Drime's own API reports, so that changes on Drime are detected without reading files back (D-047's cost). The version stays `0.1.0-alpha.1`; no tag, nothing published. One PR on branch `drime-content-signal`; **not to be merged without the owner's yes**.

- [x] Measured on the real Drime, inside a scratch folder that is gone again (table in D-048): `file_hash` is an MD5 that exists only after a save in place; the version list grows at each save in place; `file_name` (the stored object) is new after every content change and the same through rename, move, metadata write, trash and back. The website's editor saves with `POST file-entries/{id}/replace-content`.
- [x] `synclone-rclone`: `drime.rs` (one read-only request), `RcloneApi::content_tag` (default: no answer), `RcClient` answers for a remote of type `drime` with the token from rclone's configuration; the fake cloud answers in Drime mode with `with_content_tags()`.
- [x] `synclone-core`: schema 8 `items.synced_tag`; `synced_content_still_there` asks the name first and reads back only without one; the name is noted at upload and download, and learned once for files already in sync; a drive that does not answer is left alone for ten minutes.
- [x] Tests, engine (`synclone-provider-stub` `tests/drime_content_signal.rs`, 13): nothing read back after an upload Drime restamps, after a rename there or here, when an opened file is restamped; a same-size in-place edit downloaded; an edit here against one there gives a conflict copy and is never uploaded over; an edit here after a restamp uploads with nothing read; the Trash's check; names learned without reads; no name on record means one read, then none; a failing API and a drive with no answer behave as PR #19. Ten of the 13 failed with the new path switched off (the other three assert what PR #19 already did). Unit: `drime::tests` (4). `dec7_retest.rs` and `dec6_retest.rs` unchanged.
- [ ] The owner's retest (HUMAN_TODO 6), and revoking the test token (HUMAN_TODO 6, first line).

Recorded runs (2026-12-08):
- Local, Windows 11 (26300): `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace`: all passed.
- By hand against the real Drime, read-only: `drime::tests::live_content_tag` (a name, a 404 for an entry that is not the account's, a 403 for a wrong token with nothing of the token in the error).
- Drime afterwards: `_synclone-test/claude-api-probe` is no longer in `_synclone-test` (it is in Drime's trash, which was not emptied); the 25 other entries of `_synclone-test` have the IDs, sizes and times they had before.

Not verified: a workspace other than the default; files of several GB; Drime's own restamp after an upload was not seen in this run (D-048 says why the name is expected to survive it); nothing was tried in the installed app.

## Earlier: what the 7 Dec retest found (D-047)

The owner retested the signed release run 47756441844 (dcdd0fb, with PR #18) in the trial account test_user_01. The version stays `0.1.0-alpha.1`; no tag, nothing published. One PR on branch `dec7-retest-fixes`; **not to be merged without the owner's yes**. Each item's test failed before its fix unless it says otherwise.

- [x] T1 (blocker). A same-size edit made in Drime's website editor keeps the file's ID and was read as unchanged. A new time on the same ID and size is now settled by content: the cloud's copy is read and compared with a SHA-256 kept at the last sync (schema 7). Tests, engine (`synclone-provider-stub` `tests/dec7_retest.rs`, fake cloud in Drime mode with `edit_in_place`): `a_same_size_edit_in_drimes_editor_is_downloaded`, `the_open_folders_check_notices_a_same_size_edit_too`, `an_edit_here_on_top_of_an_in_place_edit_there_makes_a_conflict_copy` (a same-size and a longer local edit; before the fix the website's version was overwritten), `a_restamp_is_checked_once_and_changes_nothing_here`, `files_synced_by_an_older_version_are_verified_or_kept_twice`, `emptying_the_trash_never_deletes_a_file_edited_in_place_meanwhile` (all six failed before); `a_cloud_only_file_edited_in_place_opens_with_the_new_content` and `an_edit_here_after_a_restamp_is_checked_then_uploaded` passed before and guard. Unit: `on_drime_a_new_time_on_the_same_id_is_neither_same_nor_changed` (rewritten from PR #18's rule), `migration_7_adds_the_synced_contents_digest`. Layer 3 guard: `on_a_drime_like_drive_a_same_size_cloud_edit_arrives_and_conflicts`. **Changed assertions, not weakened behaviour:** `an_uploaded_file_is_not_downloaded_when_drime_restamps_it` and `the_next_cloud_checks_report_no_change_after_a_restamp` (`dec6_retest.rs`) said "no transfer at all"; they now say "one read of the cloud's copy, no upload", because that read is the fix. Everything else N4 asserts is unchanged: no "Downloaded" line, no "changed" count, the local file and its time untouched, a rename transfers nothing.
- [x] T4. A plain read by explorer.exe is served when the file is selected in the Explorer window showing its folder. Tests: unit `explorer_gets_a_file_the_person_has_selected`; layer 3 `explorer_reading_the_file_a_person_selected_downloads_it` (a real Explorer window with a selection, a stand-in named explorer.exe reading; failed before; needs `SYNCLONE_EXPLORER_WINDOW_TEST=1`), `the_send_to_zip_target_zips_a_cloud_only_file` (the real Send to target, driven in PowerShell; a guard, it passed before). `explorer_reading_a_file_by_itself_downloads_nothing` (Home's case) still passes.
- [x] T5. Explorer is told about each new placeholder. Tests, layer 3: `a_file_restored_in_the_cloud_appears_in_the_open_window` (reads the real window's list; with `SYNCLONE_EXPLORER_WINDOW_TEST=1`), `explorer_is_told_about_a_new_cloud_file` (runs in CI). Both failed before.
- [x] T2. "Delete selected from the cloud". Tests: engine `deleting_selected_entries_from_the_cloud_leaves_the_rest`; app `deleting_selected_trash_items_leaves_the_others` (failed before: it would have deleted everything); WebDriver, below.
- [x] T3. No stale question or note; one name for each trash. Tests: engine `each_trash_is_called_by_one_name` (failed before); WebDriver `trash_selected_delete_and_no_stale_question_or_note` (failed before; `SYNCLONE_WEBDRIVER=1 SYNCLONE_WEBDRIVER_TRASH=1`, not in CI).
- [x] T6. Three tests that register a second account now unregister it however they end. Tests: `every_test_that_registers_its_own_account_unregisters_it_whatever_happens` (failed before, naming the three), `a_test_that_stops_halfway_leaves_no_registration`.
- [x] T7. "Not downloaded: File Explorer wanted a preview of X". Test: unit `a_refusal_reads_plainly`; the layer 3 tests of 4 and 6 Dec assert the new line.
- [x] HUMAN_TODO 6 rewritten with the next retest order; `docs/MANUAL_CHECKLIST.md` 44 to 47 new, 38 and 40 reworded; README's Trash section.
- [ ] The owner's retest (HUMAN_TODO 6).

Recorded runs (2026-12-07):
- Local, Windows 11 (26300): `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace --no-fail-fast`: 291 passed, 0 failed (layer 3 included).
- With `SYNCLONE_EXPLORER_WINDOW_TEST=1` (real Explorer windows): `dec7_retest` 7, `dec6_retest` 6, `dec5_retest` 6, `cloud_files` 13 (without the 5 GiB one): all passed.
- With `SYNCLONE_WEBDRIVER=1 SYNCLONE_WEBDRIVER_TRASH=1`: `trash_selected_delete_and_no_stale_question_or_note`, `trash_empty_asks_once_and_shows_what_it_does`, `wizard_and_trash_windows_through_webdriver`: passed.
- Before each fix, its tests were run and failed as listed above (T1: six engine tests, among them the local edit uploaded over the website's version; T4: the selected file refused; T5: the placeholder in the folder and not in the window; T2: everything deleted; T3: three names, and the question still open; T6: three tests named).
- Measurements with the real Explorer (`tests/measure_explorer.rs` and scripts kept outside the repository): D-047. Afterwards: no `Synclone!*` registration on this PC under the owner's account, no dialog left open.
- CI on PR #19 (26f4562): all six checks passed: CI on Windows, macOS and Linux, for the push and for the pull request. "Windows release" did not run: this pull request changes none of the installer files that trigger it.

Not verified: anything against the real Drime (no Drime test account on this PC; T1's cause is read from the trial's database, the fix is tested against a stand-in); the Send to menu inside the real explorer.exe (its target was driven in PowerShell); the Details tab of Properties; Send to's other targets; reopening the Trash window from the real tray (the page's reset is tested, the tray's call to it is not).

## Current work: what the 6 Dec retest found (D-046)

The owner retested the signed release run 47688446039 (7b89ada, with PR #17) in the trial account test_user_01. The version stays `0.1.0-alpha.1`; no tag, nothing published. One PR on branch `dec6-retest-fixes`; **not to be merged without the owner's yes**. Each item's test failed before its fix unless it says otherwise.

- [x] N4 (must fix). On Drime, files were downloaded again after an upload or a rename, and took the cloud's time. Drime's time is the entry's, not the content's; on Drime the file's ID now marks the version (schema 6 keeps the synced version's ID). Tests, engine (`synclone-provider-stub` `tests/dec6_retest.rs`, against the fake cloud in Drime mode): `an_uploaded_file_is_not_downloaded_when_drime_restamps_it` (4.9 MB), `a_renamed_file_is_not_downloaded_though_drime_stamps_the_rename` (small, empty, 3 MB), `the_next_cloud_checks_report_no_change_after_a_restamp`, `a_file_replaced_in_the_cloud_with_the_same_size_is_still_downloaded`, `an_edit_after_a_restamp_uploads_without_a_conflict`, `services_with_hashes_are_compared_as_before`; unit `where_the_id_marks_the_version_the_time_is_not_looked_at`, `migration_6_gives_synced_versions_their_own_id`. Layer 3 (`synclone-provider-windows` `tests/dec6_retest.rs`): `a_download_into_a_renamed_empty_file_tells_explorer` (the sync arrows that stayed; failed before), `on_a_drime_like_drive_upload_and_rename_download_nothing` (a guard: it passes without the fix too, because the layer 3 cloud is a folder and cannot restamp files as Drime does).
- [x] F3 (must fix). explorer.exe reading a file without asking for it by name downloads nothing; its copies, moves and double-clicks ask by name and work as before. Tests: unit `explorer_downloads_only_when_it_asks_for_the_whole_file`; layer 3 `explorer_reading_a_file_by_itself_downloads_nothing` (a stand-in named explorer.exe; failed before), `explorer_copying_or_moving_a_file_out_still_downloads_it` (the real Explorer; opens windows, so only with `SYNCLONE_EXPLORER_WINDOW_TEST=1`; run that way here). **Not reproduced** with the real Home page on this PC (its "Recommended" section is off here). Checklist 38.
- [x] N6 (must fix). The uninstall stops every Synclone and rclone process running from the install folder and waits for them before releasing or deleting; the installer waits until the program files are free. Tests: layer 3 `programs_running_from_the_install_folder_are_stopped_before_it_is_deleted`; app `uninstall_stops_what_runs_from_the_install_folder_and_leaves_no_empty_data_folder` (failed before); CI installer test step 10b (Synclone itself running while installed over and while uninstalled with the box ticked: nothing left in Program Files, no process, no data folder). Step 10b runs only in CI; it passed on PR #18.
- [x] R1. No cause found in the installer's changes; D-046 and HUMAN_TODO 9.
- [x] N1 (closed without asking), N2 (no desktop shortcut box on an upgrade), N3 and N5 (short box, what is kept under it, empty data folder removed). Tests: CI installer test (steps 7, 7b, 9, 10, 10b check N2 and N1; steps 8 to 10b the page's text); `scripts/uninstaller-window-check.ps1` run locally on a local build: passes.
- [x] N7. Lines name their drive; sizes are under the entry. Tests: unit `activity_lines_name_their_drive_once`, `sizes_are_written_for_people_and_exactly`; engine `sizes_are_in_the_details_of_an_activity_entry_not_in_its_line`; app `recent_activity_lines_name_their_cloud_drive`.
- [x] Found by CI on the PR: a file renamed while its first upload is still running was kept in the cloud under both names, the old one in Synclone's Trash (Windows reports such a rename only as two changed names). This is the failure of `a_rename_or_delete_before_the_first_upload_is_not_an_error` that PR #17 left unexplained; it is a fault in Synclone, older than this round, and is now handled as the rename it is. The new name also kept its sync arrows; fixed. Tests: engine `a_rename_reported_only_as_two_changes_is_still_a_rename` (both orders; failed before), `a_delete_next_to_a_new_file_is_still_a_delete`; layer 3 `a_rename_seen_as_gone_and_new_is_one_cloud_file_with_a_tick` (failed 6 of 6 before the arrows fix, passes 6 of 6 after). The old test is unchanged: 1 failure in 12 runs before, 1 in 25 with the first half of the fix (the arrows), 0 in 26 with both.
- [x] HUMAN_TODO 6 rewritten (order: N4, F3, short F9 and F6, the list not tested on 6 Dec, installer items); HUMAN_TODO 9 (blocked download); `docs/MANUAL_CHECKLIST.md` 38 rewritten, 41 to 43 new.
- [ ] The owner's retest (HUMAN_TODO 6).

Recorded runs (2026-12-06):
- Local, Windows 11 (26300): `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace --no-fail-fast`: 265 passed, 0 failed (layer 3 included). `explorer_copying_or_moving_a_file_out_still_downloads_it` was also run with `SYNCLONE_EXPLORER_WINDOW_TEST=1`: passed.
- The first whole run failed in `registering_over_a_stale_registration_updates_the_icon_and_tells_explorer` (PR #16): its account was named `test-icon<pid>`, which the leftover sweep reads as owned by nobody, so a test starting in parallel unregistered it in the middle. The same mistake as `test-gone<pid>` in the last round; now `test-<pid>-icon`. The test itself is unchanged.
- `a_conflict_on_a_drime_like_drive_ends_in_sync` (the one that timed out once in PR #17's CI): 6 of 6 runs pass here after the N4 change, 14 to 15 s each. Why it timed out that once is still not known.
- Local: the installer built with tauri-cli 2.13.0 and NSIS 3.13 (the changed script compiles); `scripts/uninstaller-window-check.ps1` passes on it (the page shows the short box and the two lines under it; Cancel closes it). Nothing was installed on this PC.
- CI on PR #18 (74cc985): every check passed: CI on Windows, macOS and Linux (push and pull request), and "Windows release" (unsigned, as for every pull request) with the installer test, including the new step 10b: Synclone, its service and rclone running from `C:\Program Files\Synclone` while installed over (closed without a message, three pages, no shortcut box) and while uninstalled with the box ticked (no process left, the folder gone, the data folder gone).
- CI on PR #18, next commit (3ce45a4, PROGRESS.md only): **both Windows runs failed**, push and pull request, in step "Tests (layers 1-2)", test `a_rename_or_delete_before_the_first_upload_is_not_an_error`, "the old name in the cloud (Synclone's Trash: [\"New Text Document.txt\", ...])". Re-running the failed jobs passed both, but the failure is real and reproduces locally (see above), so it was fixed, not left as a flake.
- Local after that fix: fmt and clippy clean; `cargo test --workspace --no-fail-fast`: 268 passed, 0 failed.
- CI on the fix (c7d14a8): the pull-request run and "Windows release" passed; the **push run's Windows job failed** in step "Tests (layers 1-2)", in a different test, `a_deleted_conflict_copy_does_not_come_back` (`alpha1_trial.rs`): "timed out waiting for: conflict copy made and uploaded" (20 s). Not one of the known flakes and never recorded before. **Not reproduced**: 14 runs of the test alone, 10 runs of its whole test binary and the whole suite pass here. Reading the code, the rename detection added in c7d14a8 cannot apply (the conflicted file is neither gone nor of the copy's size and time), but that is reasoning, not proof. The cause is **not known**. The test now prints the copies, the pending steps and Recent activity when that wait runs out; what it checks is unchanged.
- CI on 6adb6d2 (that diagnostic): all seven checks passed, both Windows runs included. The conflict-copy timeout did not recur, so it is still unexplained; one occurrence in three Windows runs of this code.

Not verified: anything against the real Drime (no Drime test account on this PC); F3 on the real Home page, a drag with the mouse, Send to Compressed folder, the preview pane; administrator prompts and the switch-user case of N6 (CI is one account, already an administrator); whether the browser block (R1) goes away.

## Current work: what the 5 Dec retest found (D-045)

The owner retested the signed release run #31 in the trial account test_user_01. The version stays `0.1.0-alpha.1`; no tag, nothing published. One PR (#17) on branch `dec5-retest-fixes`; **not to be merged without the owner's yes**. Each item's test failed before its fix unless it says otherwise.

- [x] F9 (blocker). A file made here, uploaded and freed read back as zeros. Freeing restates the file's size to Windows; a freed file that shows up with content is checked against the cloud and fetched, never uploaded; `copyfile` never skips. Older than PR #16. In the trial no zero-filled upload was sent (`rclone.log` has no transfer at those times). Tests: layer 3 `dec5_retest` `a_small_file_made_here_and_freed_comes_back_with_its_bytes`, `an_empty_file_made_here_and_freed_is_not_uploaded_again`, `a_large_file_made_here_and_freed_comes_back_with_its_bytes`; engine (`synclone-provider-stub` `tests/dec5_retest.rs`) `a_freed_file_that_reappears_with_other_bytes_is_fetched_not_uploaded`, `a_freed_file_that_reappears_unchanged_is_not_uploaded`; real rclone (`synclone-rclone` `tests/rcd.rs`) `copyfile_sends_the_file_even_when_size_and_time_match`.
- [x] F6 (blocker). Rename or delete before the first upload raised "Attention needed". A step whose file changed while it ran is looked at again after the usual short wait. Tests: engine `a_file_renamed_before_its_first_upload_is_not_a_failure`, `a_file_deleted_before_its_first_upload_is_not_a_failure`, `a_file_renamed_twice_before_its_first_upload_is_not_a_failure`, `a_real_upload_failure_is_reported_in_plain_words`; layer 3 `a_rename_or_delete_before_the_first_upload_is_not_an_error`.
- [x] F11 (blocker). The uninstaller crashed before its first page (an apostrophe in PR #16's checkbox text). Tests: `scripts/uninstaller-window-check.ps1` (fails on run #31's installer, passes on this build's; run locally); CI `scripts/installer-test.ps1` steps 6 to 10, which press the buttons of the real windows.
- [x] F1, F12. Installing over a copy is one step and keeps place and mode; "Just for me" first. Tests: CI installer test steps 6, 7, 7b, 9, 10 (older version number, same version, another folder, a copy for everyone, a broken uninstaller in place).
- [ ] F3. Downloads asked for by explorer.exe: **not reproduced** here (folder window with thumbnails, freed pictures, Home with the pictures in Recent), so not known to be fixed. Each request's priority, kind and byte range are now logged. Test: layer 3 `an_explorer_window_with_thumbnails_downloads_nothing` (passes before and after; it opens Explorer windows, so it runs only with `SYNCLONE_EXPLORER_WINDOW_TEST=1`, like the existing Explorer-window test, and was run that way here). Checklist 38.
- [x] F4. Opened entries stay open; long lines wrap. Test: WebDriver `opened_entries_stay_open_and_long_lines_wrap` (SYNCLONE_WEBDRIVER=1 SYNCLONE_WEBDRIVER_ENTRIES=1; run locally).
- [x] F10. One save, one upload. Notepad's own sequence was not reproduced; the fix follows the trial's `rclone.log`. Tests: engine `a_file_touched_without_new_content_is_not_uploaded_again`; layer 3 asserts at most the expected uploads in the F9 tests.
- [x] F7. Emptying the Trash is in Recent activity. Test: engine `emptying_the_trash_is_in_recent_activity`.
- [x] F8. Arrows on a folder beside the drives: 0.1 to 0.25 s measured, which is the platform's floor (D-045). No code change. Test: layer 3 `a_folder_made_in_the_synclone_folder_loses_its_arrows_at_once` (sampled every 15 ms).
- [x] F2. No test registration left on this PC after this session's runs; the test that deletes a registered folder cleans up also when it stops halfway. HUMAN_TODO 4 rewritten.
- [x] Found by CI on the PR: `a_deleted_folder_leaves_an_orphan_record_and_registering_again_works` (PR #16) named its account `test-gone<pid>`, which the leftover sweep reads as owned by nobody, so a test starting in parallel could unregister it in the middle (it failed once in CI with "only supported on files under a cloud sync root"). Now `test-<pid>-gone`. And the new F6 layer 3 test expected a file deleted half a second after it was made to be in no cloud; one that had already uploaded is, by design, in Synclone's Trash. The expectation was wrong, not the engine; corrected (10 of 10 runs pass). It also failed once in CI with the renamed file's **old name still in the cloud**; that did not happen in more than 20 local runs and is **not explained**. The test now prints Recent activity and the Trash if it happens again.
- [x] F0. HUMAN_TODO 6 rewritten for the next retest; paths say `C:\Users\talle\dev\Synclone`; `docs/MANUAL_CHECKLIST.md` items 34 to 40.
- [ ] The owner's retest (HUMAN_TODO 6), which starts by installing over run #31.

Recorded runs (2026-12-05):
- Local, Windows 11 (26300): `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace`: 246 passed, 0 failed (layer 3 included; WebDriver tests are opt-in and were run for F4 alone).
- Local: the installer built with tauri-cli 2.13.0 and NSIS 3.13; `scripts/uninstaller-window-check.ps1` fails on run #31's installer ("ended without showing a window", exit code -1073741819) and passes on the new one.
- CI on PR #17: "Windows release" (unsigned, as for every pull request) passed with all ten installer test steps, steps 6 to 10 through the real windows. Its first run failed in step 8 on the test's own mistake (it asked for the exit code of a process Windows had started), which is fixed. One macOS job failed once before running anything (the runner could not download an action; a network error on GitHub's side) and was run again. After the test fixes above (dfbadbe), every check on the PR passed: CI on Windows, macOS and Linux (push and pull request), and "Windows release" with the installer test. On the next (docs-only) commit one of the two Windows runs failed in `a_conflict_on_a_drime_like_drive_ends_in_sync` (alpha1_retest; "timed out waiting for: the cloud version takes the name"). That test had not failed in CI before this round, passes 8 of 8 here, and passed in every later run (five Windows runs on bfe4768 and 4878585), so it is **not explained, and this round's engine changes cannot be ruled out as the cause**. It now prints the file, the cloud copy, the queued steps and Recent activity when it times out. All checks pass on 4878585.

Not verified: the Drime upload after a same-size edit (no Drime test account on this PC); every administrator prompt (CI is already an administrator); installing over the real run #31 in the trial account (the agent does not install on the owner's accounts; CI installs over a copy whose uninstaller was replaced by a broken file).

## Current work: what the 4 Dec retest found (D-044)

The owner retested release run #25 (6964694) in the trial account test_user_01. The version stays `0.1.0-alpha.1`; no tag, nothing published. One PR on branch `dec4-retest-fixes`. Each item's test failed before its fix.

- [x] 1. "Just for me" uninstall deleted settings, the DB and logs with the box unticked. Program in `%LOCALAPPDATA%\Programs\Synclone`, data stays; data deleted only when the box is ticked; upgrades always uninstall with `/UPDATE`; an old copy in the data folder is moved out. Tests: `synclone-app` `tests/uninstall.rs` `uninstalling_keeps_synclones_data_unless_asked_to_delete_it`; `scripts/installer-test.ps1` in the release workflow (CI only: install, reinstall, uninstall keeping data, move from the data folder, uninstall deleting data); drives reconnect after a reinstall: `synclone-provider-stub` `tests/uninstall_resume.rs`.
- [x] 2. First run with existing sign-ins skipped the folder step. Nothing is registered, imported or connected until the folder is chosen. Tests: `synclone-daemon` `windows_service` `a_first_run_with_existing_sign_ins_asks_for_the_folder_first`, `tests/first_run.rs`.
- [x] 3. All-users uninstall by another administrator left the registration and an unusable folder. Released as administrator for every registered user (hives loaded when signed out); failures named in plain words; a stale own registration is released on a first run. Tests: `dec4_retest` `an_administrator_release_leaves_a_usable_folder_and_no_registration` (elevated only: **skipped locally, runs in CI**), `windows_service` `a_stale_registration_is_released_on_a_first_run`, `tests/uninstall.rs` `a_folder_that_is_not_registered_is_never_touched`. The cross-account case is manual (checklist 30).
- [x] 4. Generic navigation pane icon after installing over a stale registration. Explorer is told after registering. Test: `dec4_retest` `registering_over_a_stale_registration_updates_the_icon_and_tells_explorer`.
- [x] 5. Sign-in page opened twice; rclone's success text. Test: `synclone-rclone` `sign_in_opens_the_page_once_and_ends_on_a_synclone_page`.
- [x] 6. Wizard to the front after sign-in. Not testable automatically (foreground rules depend on a real person's input); checklist 31.
- [x] 7. Files downloaded by themselves. Each download logs and shows who asked; Windows' background readers are refused. Test: `dec4_retest` `background_readers_do_not_download_and_downloads_name_who_asked`. Which program caused the retest's downloads is **not known** (the retest build did not log it); checklist 32 checks it with this build.
- [x] 8. Rename right after creating left two cloud files. Tests: `synclone-provider-stub` `tests/rename_races.rs`.
- [x] 9. Uninstaller checkbox wording (NSIS; checked in the local build, checklist 28).
- [x] 10. Start at sign-in on by default for new installs. Test: `gui.rs` `autostart_entry_wanted` unit test.
- [x] 11. Leftover registrations. Tests unregister in a `Drop`; each run sweeps stale `test-*` registrations, and orphaned records when elevated. Test: `dec4_retest` `a_leftover_probe_registration_is_swept`. `test-exitprobe` and `trial` are gone from this PC; four orphaned `test-*` records need an administrator (HUMAN_TODO 4).
- [x] 12. Logging: the sign-in page opening, each download with its requester, how each rename ended, the uninstall release steps (`uninstall.log`). No passwords or tokens.
- [x] 13. Actions on Node.js 24.
- [x] 14. A folder made beside the drives showed sync arrows for 2 s. Test: `dec4_retest` `a_folder_made_in_the_synclone_folder_shows_no_status_icon`.
- [x] Also: OneDrive's locked Personal Vault failed every full check (round 2 logs). Test: `synclone-provider-stub` `tests/unlistable_folder.rs`.
- [x] README (SmartScreen, install folder, uninstall, Troubleshooting with the manual `Unregister`), `docs/MANUAL_CHECKLIST.md` items 28 to 33.
- [x] CI on PR #16 passes on all three systems, including the elevated administrator-release test (it ran, not skipped) and every step of the installer test.
- [ ] The owner's retest (HUMAN_TODO 6).

Found by CI on the PR, and fixed:
- The daemon's service tests deleted their folder before unregistering. Windows then forgets the sync root but keeps its HKLM record (an orphan only an administrator can remove; pinned down by `dec4_retest` `a_deleted_folder_leaves_an_orphan_record_and_registering_again_works`). That is where this PC's orphaned `test-*` records came from. They now unregister first.
- While such orphans were present, CI's elevated run ended the provider unit tests with an access violation in `this_users_registrations_are_listed_with_their_folders`. It does not happen without orphans and was never reproduced here (not elevated), so **the faulting call is not known**. The test prints each registration before querying Windows; if it comes back, the log names the record.
- The finding-5 test's stand-in browser could sign in before Synclone offered the page (a race in the test only). It now waits for the offer.
- `deleting_the_drive_folder_disconnects_without_touching_the_cloud` timed out once in CI (10 of 10 passed here, then passed in CI). Not explained; it now says whether the delete itself failed, if it happens again.

Known: during this session the old elevated uninstall code, run by hand, walked `C:\Users\talle\Synclone` (this repository) as if it were a Synclone folder: it removed the empty `.git\refs\tags` folder (there were no tags) and wrote `Read me - Synclone was removed.txt` in the repository root. Nothing else was lost. The new code touches only registered folders, and a test covers it.

Recorded local run (2026-12-04): the installer built locally with tauri-cli 2.13.0 and NSIS 3.13 (`Synclone_0.1.0-alpha.1_x64-setup.exe`, 26.64 MiB). The full workspace test run is in the PR.

## Current work: the first signed build (D-040)

Signing is configured (all six repository variables; OIDC works). The first signed "Windows release" run failed when Tauri signed Synclone.exe: the sign command was a string, which tauri-cli splits on bare spaces, so the quotes around the script path reached PowerShell (`Illegal characters in path`).

- [x] The sign command is written in Tauri's object form (`scripts/set-windows-sign-command.ps1`); the same arguments are used for Synclone.exe, the uninstaller (NSIS `!uninstfinalize`) and the installer. Paths with spaces work.
- [x] Every unsigned build of the workflow (pull requests touching packaging or the signing scripts) runs that exact command through Tauri with the script under a path with spaces, in check mode (nothing signed), and fails unless it ran for Synclone.exe, rclone.exe, the uninstaller and the installer.
- [x] HUMAN_TODO 8: the federated credential subject in GitHub's ID format.
- [x] The signed run then failed on Synclone.exe (`An unexpected internal error has occurred`): under Windows PowerShell 5.1, which Tauri uses, the signing metadata JSON got a byte-order mark the signing library cannot parse. Written without one now; check mode checks it; signtool's output is shown on failure (D-041). Reproduced and checked locally with the signing library under 5.1.
- [x] The next signed run signed past that and failed in the script's own check afterwards: 5.1 started from pwsh 7 could not load `Get-AuthenticodeSignature`'s module. Tauri now runs the script with pwsh; 5.1 also works (its own module path); check mode calls that command too (D-042). Reproduced and checked locally.
- [x] The next run signed every file, and "Check the signatures" failed: Tauri writes the unsigned original back to `target/release/Synclone.exe` after bundling. The check now verifies the copies inside the installer (7-Zip), with one signer (D-043).
- [x] Signed manual run on `main` (run 47177584641, commit `6964694`, 2026-12-03): "Signed with Artifact Signing." and "Built with Synclone's Google client."; "Check the signatures" passed. The installer, and the Synclone.exe, rclone.exe and uninstall.exe inside it, are signed by CN=Sean Toler and timestamped by Microsoft. Artifact `synclone-windows-installer` (kept until 2027-03-03).
- [ ] The owner's retest of the signed build (HUMAN_TODO 6), then the tag.

Recorded local run (2026-12-03): `cargo tauri build --ci --config tauri.release.conf.json` (tauri-cli 2.13.0) with the check-mode command, script in `...\sign check (spaces)\`: built; the command ran for Synclone.exe, rclone.exe, five NSIS plugin DLLs, the uninstaller (`nst70E.tmp`) and the installer; the workflow's check step passed on that log.

## Current work: what the retest of PR #9 found (D-039)

The owner retested PR #9 in the clean account, on a true first run with the Synclone folder on `D:\Synclone`. Most of it passed. The version stays `0.1.0-alpha.1`; no tag, nothing published.

- [x] 1a. Defender's `Behavior:Win32/DefenseEvasion.A!ml`. Defender's records (readable on this PC) put the detection during first-run use, 4.5 minutes after launch. The two behaviours new in PR #9 there are removed:
  - raw volume access (`\\.\D:` plus `DeviceIoControl`; now Plug and Play lookups that open no device);
  - the app killing and re-spawning its own hidden service.

  The service is also started without hidden or detached flags. Whether Defender's model still flags the build can only be seen in the retest.
- [x] 1b. The release workflow signs with Artifact Signing through GitHub OIDC (Synclone.exe, rclone.exe, the uninstaller, the installer; Microsoft timestamps). It stays unsigned until the repository variables exist. Owner steps: HUMAN_TODO 8.
- [x] 2. First-run folder: reproduced exactly (0x8007017C while the old service was still connected). The service now moves onto the chosen folder in its own process, waits for a lingering holder, falls back to the old folder with a plain reason, and the wizard offers Try again. The final path shows before Next; the hint is fixed; no pipe names or commands in windows.
- [x] 3. Pause:
  - the exact immediate upload was **not reproduced**; the whole service held every kind of change;
  - pause is now enforced at every cloud call, read fresh from the database, and a stale copy of a drive can no longer resume it;
  - found and fixed: a ReplaceFile save made while the cloud also changed lost the cloud's change on resume, with no conflict copy.
- [x] 4. New files pinned: Windows copies the pin attribute with the file. Added files now settle to ordinary downloads (or follow a kept folder).
- [x] 5. Icons needing F5: Synclone now tells Explorer (`SHChangeNotify`) after every status change.
- [x] 6. Installer: "Just for me" (the default, no administrator prompt) or "Anyone who uses this computer" (Program Files, one prompt), through Synclone's copy of Tauri's NSIS template. Per-user install and uninstall checked here; all-users needs the owner (checklist 26).
- [x] `docs/MANUAL_CHECKLIST.md`: items 6, 14, 22 and the clean-machine steps updated; items 26 (who it is installed for) and 27 (pause) added. HUMAN_TODO 6 has the new retest list, and 8 the signing setup.
- [ ] Rebuild and the owner's retest (HUMAN_TODO 6); signing once the identity validation is through (HUMAN_TODO 8).

Recorded local run (2026-12-01):
- `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings` are clean;
- `cargo test --workspace` passes after one fix: the first run found a property-test case (below);
- CI found three more things, all fixed:
  - the folder check's WinRT list of other apps' cloud folders crashed the test process on GitHub's image; it now reads them from the registry;
  - an empty Plug and Play list buffer;
  - rclone's port race and longer filter-busy retries;
- the release installer (`cargo tauri build`, tauri-cli 2.13.0) built with the new template. A silent per-user install and uninstall worked: HKCU only, `Synclone.exe` a windowed program, the installed service started, and the uninstall left `problems: []`.

New tests from this session:

| Where | Tests |
|---|---|
| layer 3, real sync root (`pr9_retest.rs`) | 3: files added from kept or freed folders, the old service letting go of the folder, Explorer told about every status change (a Shell change listener) |
| whole service, real sync root (`synclone-daemon/tests/windows_service.rs`) | 2: a paused drive holds every change and resumes by the usual rules; choosing the folder on first run moves the running service |
| engine, stub + mock | a step that read the drive before the pause sends nothing (`engine_behaviour.rs`); a new property regression (rename, delete the new name, write the old name) |
| Windows unit | `location`: the system drive found in the device tree, USB and card device IDs |
| app | WebDriver folder step: the final path shown, a refusal in plain words |

## Before: the last fixes before the 0.1.0-alpha.1 pre-release (D-038)

The owner's 13-step retest of the fixed alpha.1 (clean Windows account, OneDrive and Drime limited to `_synclone-test`) passed at its core. These are the last fixes; nothing is published, the version stays `0.1.0-alpha.1`, and no tag exists.

- [x] Bugs 1–4 reproduced in tests that fail on the old code, then fixed: the Conflicts window deadlock, conflicts that never cleared, status icons (folders without icons, sync arrows on things in no cloud, a folder moved in waiting for the scan), and a restore made before the full poll downloading the file again. Drime's stuck arrows after a conflict were **not** reproduced; the scan now repairs in-sync marks every minute.
- [x] The owner's decisions 5–8: ordinary downloads (no automatic pin; Storage Sense still cannot free them), Quit asks first, Disconnect shows progress, the Synclone folder chosen on first run.
- [x] `docs/MANUAL_CHECKLIST.md`: items 1, 6, 10, 11, 13 updated; items 22–25 added (folder location, items in no cloud, restore on the website, Storage Sense). HUMAN_TODO 6 has the short retest list.
- [ ] Rebuild with the "Windows release" workflow and the owner's retest (HUMAN_TODO 6).

Recorded local run (2026-12-01): `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings` clean; `cargo test --workspace` 197 passed, 0 failed; WebDriver, all four tests (`SYNCLONE_WEBDRIVER=1` with `_TRASH`, `_CONFLICTS`, `_QUIT`): pass; the new layer 3 file three times in a row: pass.

New tests from this session:

| Where | Tests |
|---|---|
| layer 3, real sync root (`alpha1_retest.rs`) | 7: ordinary downloads, downloads stay without pins (another program's dehydrate refused, also with Synclone stopped), folder icons after upload and free, items in no cloud, a folder moved in, a Drime-like conflict, the folder location moving the registration |
| engine, stub + mock | conflicts resolve (`conflict_rules.rs`, 2), restored before the full poll (`hot_and_restore.rs`, 2), a folder that arrives whole (`engine_behaviour.rs`) |
| app | WebDriver: Conflicts window (bug 1), Quit and Disconnect, the wizard's folder step; UI layer: the folder chosen on first run only |
| Windows unit | `location`: every refusal reason, and facts read from this PC |

## Before: fixing what the 0.1.0-alpha.1 clean-account trial found

The owner tested the alpha.1 installer (built by a manual run of the "Windows release" workflow, with the Google client) in a new Windows account with real OneDrive and Drime accounts. It was not fit to publish; nothing was published and no tag exists. The version stays `0.1.0-alpha.1`. Causes, fixes and the owner's new rules are in D-037.

- [x] Bugs 1–5 and 7–9 reproduced in tests, then fixed. Bug 6 half reproduced: moving between drives was refused (fixed); dropping onto an unopened cloud folder could not be reproduced (it works in the test; checklist item 19).
- [x] The owner's decisions 10–17: no automatic folder opening, settings save as they change, Disconnect keeps local files and resumes on reconnect, moving out is copying, cloud restores come back as placeholders, Free up space sticks in kept folders, a notice after deleting, the wizard comes back after sign-in.
- [x] `docs/MANUAL_CHECKLIST.md`: both item 10s rewritten (Conflicts; Start at login, which had a Save button no longer there), and items 17–21 added (reconnect keeps the folder, no console window, drag and drop, delete notice, attention).
- [ ] Rebuild with the "Windows release" workflow and the owner's retest (HUMAN_TODO 6).

Recorded local run (2026-11-29): `cargo fmt`, `cargo clippy --workspace --all-targets -D warnings` clean; `cargo test --workspace` all pass except one intermittent failure (below); WebDriver (`SYNCLONE_WEBDRIVER=1`, both tests) pass; the live Drime/OneDrive metadata probe passes.

New tests from this session:

| Where | Tests |
|---|---|
| layer 3, real sync root (`alpha1_trial.rs`) | 9: in sync after upload, rename/move/free, free with a lost in-sync mark, drop onto an unopened folder, moves between drives, moves out of Synclone, deleted conflict copy stays gone, free sticks in a kept folder, disconnect and reconnect |
| engine, stub + mock | `drime_like.rs` (4), reconnect and offline (`engine_behaviour.rs`), restores in the cloud (`hot_and_restore.rs`, 2) |
| daemon (`polling.rs`) | open folders checked during a long full poll |
| app | console windows (`no_console.rs`), reconnect keeps the folder, attention, trash empty (`ui_layer.rs`); Trash window confirmation on screen (WebDriver) |
| layer 4 live | `live_metadata_after_upload` (Drime and OneDrive, through the TestRoot guard) |

## Phase exit criteria

### Phase 0: Bootstrap ✅
- [x] CI green on all three OSes; `synclonectl --version` runs; rclone v1.76.0 fetched and checksum-verified; `core/version` ≥ 1.73.

### Phase 1: rclone client and drive management ✅
- [x] Supervised `rclone rcd`, typed client and mock, OAuth state machine, `synclonectl drive list/add/remove`, rc unreachable without credentials, §2.5 VERIFY items (D-003).

### Phase 2: State DB and remote index ✅
- [x] 100,000 items with bounded memory; diff tests; folder listing under 50 ms.

### Phase 3: Sync engine with the stub provider ✅
- [x] Every §5 rule tested; property test 10,000 cases; kill-and-restart (Unix, and now Windows); every §1.1 action through `synclonectl`.

### Phase 4: Windows provider ✅ (local run and CI)
- [x] Spike: `cloud-filter` 0.1.0 chosen over raw `windows` bindings (D-021, with what Windows actually does).
- [x] Layer 3 Windows suite passes: `crates/synclone-provider-windows/tests/cloud_files.rs`, 10 tests plus the 5 GB test. Real sync root, real rclone, real engine; user actions run from a separate PowerShell process. It covers placeholders on browse, open to download (streamed, then kept and pinned), `attrib +P/+U` on folders, uploads and edits, renames and moves, deletes into the trash queue (restore, empty), cloud changes (rules 1 and 2), open-file detection, and drive folder delete (disconnect, cloud untouched) and rename.
- [x] A 5 GB file hydrates and uploads against a `local` (alias) remote: `five_gigabyte_file_hydrates_and_uploads` with `SYNCLONE_BIG_FILE_TEST=1`. 5 GiB hydrated in 46.1 s (including MD5 of it); 5 GiB written and uploaded in 19.9 s; MD5s match both ways.
- [x] Explorer status icons: `docs/evidence/windows-explorer-status.png` (regenerate with `scripts/evidence-windows.ps1`, which renders only the Explorer window of a sandboxed demo drive).
- [x] VERIFY (§7): the Cloud Files API works on GitHub's `windows-latest`. All 10 layer 3 tests ran and passed there, with none skipped (PR CI, 2026-11-28; D-021).

### Phase 5: Tray app and wizard ✅ (local run; live sign-ins pending)
- [x] Tauri 2 app `Synclone.exe`: the tray menu of §6.1 (status line, per-drive Open folder, Refresh, Pause/Resume, Disconnect…, Add cloud storage…, Trash (N)…, Conflicts (N)…, Recent activity…, Pause all, Settings…, Quit), the wizard, and the Trash, Conflicts, Recent activity, Settings and Disconnect windows. Start at login; the daemon lifecycle (the app starts `Synclone --service` and Quit stops it). See D-026.
- [x] WebDriver tests pass for the wizard with a local provider (`crates/synclone-app/tests/webdriver.rs`, `SYNCLONE_WEBDRIVER=1`). They drive the real windows through tauri-driver 2.0.5 and msedgedriver 158.0.4370.45: wizard, then a local (alias) cloud, then the Trash window's Restore and Empty.
- [x] Trash empty and restore work end to end from the UI layer: `tests/ui_layer.rs` (`trash_restore_and_empty_from_the_ui_layer`) and the WebDriver test.
- [x] HUMAN_TODO.md has the live sign-in checklist for Google Drive, OneDrive and Drime (item 3), plus `docs/MANUAL_CHECKLIST.md`.

## Recorded local test run (2026-11-27, Windows 11 Pro 10.0.26300, rustc 1.100.1)

`cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` are clean. `cargo test --workspace` passes with no failures, plus these opt-in runs:

| Suite | Tests | Result |
|---|---|---|
| synclone-rclone unit / vs real rclone (`rcd.rs`) | 12 / 7 | pass (new: `open_read_streams_objects_with_ranges`) |
| synclone-core unit / index scale | 10 / 1 | pass |
| conflict rules | 14 | pass |
| engine behaviour | 28 | pass (new: OS hydration ×2, drive-folder-gone, rename race D-025, rename-scan race D-027) |
| property test, 10,000 cases | 1 | pass (277 s on this PC) |
| Windows provider unit / layer 3 (`cloud_files.rs`) | 2 / 11 | pass; repeated runs stable after D-025 and D-027 |
| 5 GB hydrate + upload (`SYNCLONE_BIG_FILE_TEST=1`) | 1 | pass |
| CLI end to end (incl. new Windows kill-and-restart) | 5 | pass |
| app UI layer / UI text | 5 / 4 | pass |
| app WebDriver (`SYNCLONE_WEBDRIVER=1`) | 1 | pass |

The Windows kill-and-restart test was also checked the other way round: with the job object assignment disabled, it fails ("rclone … was left running").

### Layer 4: live cloud smoke tests ✅ (local run, 2026-11-28)
- [x] Harness: `crates/synclone-provider-stub/tests/live.rs` with the `TestRoot` guard (`synclone_rclone::TestRoot`) and the alias check (D-029). Its self-test `local_alias_round_trip` passes, refusals included.
- [x] Live round trips pass on all four test aliases: two Google Drive accounts (`gdrive-test1`, `gdrive-test2`), OneDrive (`onedrive-test`) and Drime (`drime-test`). Each did upload, cloud change and placeholder, download, modify, conflict, trash, empty and cleanup, with the rest of `_synclone-test` unchanged (121 s in all; OneDrive was the slowest at about 38 s). Re-run: set `SYNCLONE_LIVE_TEST_CONFIG` to `%USERPROFILE%/.synclone-live-test/rclone.conf` and `SYNCLONE_LIVE_TEST_REMOTES=gdrive-test1,gdrive-test2,onedrive-test,drime-test`, then `cargo test -p synclone-provider-stub --test live -- --nocapture`.
- [ ] Not covered yet (D-019): Google Docs as link files, and OneDrive for Business file mutation. Both need a test that creates a Google Doc or uses a work account; the aliases are ready for that.

### Google OAuth client and trial mode (D-030)
- [x] Synclone's own Google client is baked in from `SYNCLONE_GOOGLE_CLIENT_ID` / `SYNCLONE_GOOGLE_CLIENT_SECRET` and used for new Google Drive remotes (`tests/drive_setup.rs`, `tests/oauth_client.rs`: right fields, user's own client wins, nothing without it, secret redacted, never in a tracked file).
- [x] `SYNCLONE_ONLY_REMOTES` and `scripts/trial.ps1` (a trial on the test aliases, apart from a real install).
- [ ] A real sign-in with Synclone's client (wizard, then Google Drive) during the trial.

### After the first trial (D-031 to D-033)
- [x] Hot folders: open Explorer windows and recently used folders are checked every 20–30 s, with rate-limit backoff. Tests: `tests/hot_and_restore.rs` (stub) and `folders_open_in_explorer_are_checked_often` (real Explorer window, `SYNCLONE_EXPLORER_WINDOW_TEST=1`).
- [x] Restoring a downloaded file brings it back downloaded: from the Recycle Bin when it still matches the cloud, else downloaded again (stub tests, plus the real-Windows trash test).
- [x] Layer 3 tests remove their own Recycle Bin entries; the leftovers of earlier runs were swept (40 entries, all from `target\tmp`; the owner's 4 untouched).
- UI unchanged on purpose: the owner is designing the tray menu and windows.

### One folder of a cloud (D-034) ✅ (local run)
- [x] Wizard step after sign-in: "The whole cloud" (default) or "Just one folder", with a folder browser (any depth) and a typed path. The folder becomes the drive's root; the default name is the folder's name, deduplicated.
- [x] Every rclone call for a drive passes `scope::check` (`engine::cloud::Cloud`); test `a_folder_drive_never_addresses_anything_outside_its_folder` logs every path the mock is asked about across index, download, upload, edit, rename, cloud change, pin, free and trash empty, and finds none outside the folder. `the_guard_refuses_paths_outside_the_folder_before_rclone_sees_them`.
- [x] One account, several folders, one sign-in (wizard "The account used by …", `synclonectl drive connect remote:Folder`). Overlapping folders are refused, also through aliases and local paths. Import skips overlapping remotes and the live-test aliases.
- [x] Folder renamed or deleted in the cloud: "Attention needed", drive on hold, nothing local removed, resumes when the folder is back. Disconnecting a held drive keeps downloaded files in Recovered.
- [x] `synclonectl drive add <type> --folder P`, `drive connect remote:P`, `drive folders remote:P`.
- [x] Tests: `scope` unit tests, schema 1→2 migration, 9 engine tests (`folder_drives.rs`), real rclone + local backend through the CLI (`one_folder_of_a_cloud_against_the_local_backend`), UI layer (`wizard_connects_one_folder_and_reuses_the_account`), WebDriver (picker two levels down, same account, overlap refused, typed path). Screens use the existing look; the tray gains "(attention needed)" and a Details… item.

### Phase 7 (Windows half): installer and release workflow (D-035, D-036) — built; clean-machine run pending
- [x] Version `0.1.0-alpha.1`, shown in Settings ("About").
- [x] NSIS installer, per-user, no admin rights (VERIFY: the Cloud Files API needs none, D-035). It bundles the pinned rclone and its license, Synclone's licenses, `THIRD-PARTY-NOTICES.md` and a generated `THIRD-PARTY-LICENSES.txt` (307 crates, `scripts/third-party-licenses.py`). WebView2 is installed by the embedded bootstrapper if missing.
- [x] Distribution builds (`SYNCLONE_DISTRIBUTION=1`) ignore every dev/test/trial override, use only the bundled rclone, never import the live-test aliases, and show Google Drive as unavailable when built without the client secrets (test `without_a_google_client_a_distribution_build_refuses_google_drive_plainly`).
- [x] First run with no rclone config (not even its folder) and no Synclone data (`first_run_without_an_rclone_config_or_synclone_data`).
- [x] Uninstall: `Synclone --uninstall` from an NSIS hook (not on updates). It stops the service, keeps every file with content as an ordinary file, removes cloud-only placeholders, unregisters the sync root, deletes state except Recovered, and keeps the rclone config. It never starts rclone. Layer 3 test on a real sync root, plus an end-to-end test of the binary without rclone.
- [x] Release workflow: a `v*` tag builds on `windows-latest`, checks the tag against the version, attaches the installer and its SHA-256, and creates a **draft pre-release**. Pull requests touching packaging build the installer as an artifact. Google secrets are passed only to the build step.
- [x] README for users (install, SmartScreen, Google's unverified-app screen, start with one test folder, deletes and Trash, uninstall, reporting problems); clean-machine checklist in `docs/MANUAL_CHECKLIST.md`; owner steps in HUMAN_TODO 5 and 6.
- [x] Recorded local run (2026-11-28) of the real installer, against a test sync root, config and cloud under `target\tmp`:
  - install without a UAC prompt, from a non-elevated shell, with the files in place and an HKCU uninstall entry for 0.1.0-alpha.1;
  - the installed service started the bundled rclone, registered its sync root and downloaded a file;
  - a silent uninstall stopped it, removed the program files and the entry, and unregistered the sync root;
  - the downloaded file, Recovered and the rclone config were kept, and the cloud folder was unchanged.

  The first run found a timing bug (the release ran while the stopped service still held the folder). It now retries, and the second run was clean.
- [ ] Clean-machine install by a person, following only the README (HUMAN_TODO 6). Not possible from here: this PC has Rust, rclone and the owner's data.
- [ ] Start at login from the installed copy is in the checklist; not automated (needs the tray window).

## Next
1. Human: rebuild 0.1.0-alpha.1 with the "Windows release" workflow (manual run, no tag) and retest in a new account with the short list in HUMAN_TODO 6. If anything is still wrong, export the logs (HUMAN_TODO 7). Set up signing when the identity validation is approved (HUMAN_TODO 8).
2. Fix whatever the retest finds; then the tag and the draft release.
3. Phase 6 on the MacBook (not before the owner says so): spikes (App Group socket from a sandboxed extension; `.appex` in the Tauri bundle), then the File Provider shim. The tray app's code is cross-platform Tauri already. The daemon picks the stub provider on macOS until the native one exists (`SYNCLONE_PROVIDER`).

## Known gaps / failures
- **Not reproduced (D-039):** the paused Drime upload of the PR #9 retest. Pause is now enforced at every cloud call; checklist item 27 covers it.
- **CI flake, open (D-039):** on some GitHub Windows runners, the first sync root registration of the job, on the ReFS Dev Drive, is refused for over a minute with 0x801F000F ("do not attach the filter to the volume at this time"). The two whole-service tests then fail; a re-run of the same commit passed everything. The service retries this for about 15 s and the test waits up to a minute. Not skipped: a skip was refused as weakening a test. If it keeps happening, the cause to look for is on the runner (Dev Drive filter policy), or a test that leaves the filter busy.
- Defender (D-039): the triggers new in PR #9 are removed, but whether its machine-learning model still flags the build can only be seen on a real run; signing should add reputation.
- An all-users install (D-039) is not tested here (it needs a UAC prompt; checklist item 26). Uninstalling an all-users copy releases only the uninstalling user's folder.
- USB hard disks are refused through the device tree; not checked with a real one here (none attached).
- `crates/synclone-app/windows/installer.nsi` is a copy of tauri-bundler 2.11.0's template: when tauri-cli is updated, it must be updated too.
- **Not reproduced:** Drime's file and conflict copy staying on sync arrows after the conflict test (retest bug 3). The Drime-like test ends in sync; the scan's repair (every minute) is the safety net. Checklist item 10.9 covers it.
- The Conflicts window's tray path is not driven by a test (WebDriver cannot click the tray); it now goes through the same off-main-thread code as "Open Conflicts", which is tested.
- Moving the Synclone folder after a cloud is added is not built (owner: not this session); choosing it on first run is. A reinstall that imports sign-ins from the rclone config skips the first-run step, since clouds then exist.
- Storage Sense: the remaining risk is in D-038 (another program setting "Free up space" on files; a future Windows changing its rules).
- **Intermittent, open:** `renames_and_moves_apply_in_the_cloud` (layer 3) failed once in the full local run of 29 Nov, while a WebDriver build ran alongside: the Trash was not empty after the in-drive moves. Its message was not kept, and 17 reruns (alone, with the whole suite in parallel, and under CPU load) all passed. Not fixed, since the cause is not known; if CI or a later run catches it, the panic message lists the trash and activity.
- Moving something from a cloud drive to **another disk** is a copy plus a delete to Windows, so its delete goes to Synclone's Trash (nothing is deleted from the cloud; Restore brings it back). Moves on the same disk keep the cloud original as the owner asked (D-037).
- Bug 6a (dropping onto an unopened cloud folder) could not be reproduced; checklist item 19 covers it.
- Bug 7: the starvation of open-folder checks by long full polls is fixed and tested; without the trial's logs it is not proven to be the only cause.
- The delete notice needs the installed copy (Windows shows notifications only for an app with a Start menu entry); it is a checklist item, not automated.
- Disconnecting no longer uses the Recovered folder (D-037 item 12); Recovered is still used by uninstall and by trash restores that could not put a file back.
- CI on the PR found two more property-test cases (fresh random seeds each run). The Windows one was a test-model bug: a poll between a placeholder rename and an overwrite of the new name made the model forget what the placeholder stood for. The macOS one was an engine bug. When a pending local move was dropped because the cloud renamed the same file (rule 11), and the local file could not follow, nothing queued it, so it never uploaded. `relocate_local` now queues what it leaves behind. Both cases are now in `REGRESSIONS`. Pull requests run fixed seeds; random seeds run nightly and file an issue (D-028).
- When a layer 3 test process dies before unregistering, its sync root can be left as a stale HKLM registry key that WinRT no longer lists, so the harness sweep cannot remove it (two exist now; HUMAN_TODO 4). A test-only issue; the app's own registration is stable.
- A file opened while its parent folder is renamed, before the engine applies the cloud rename, fails to download with "try again" (FETCH_DATA reads from the new path). It works once the rename syncs, about 3 s later (D-022).
- Desktop notifications for conflicts are not built; the tray shows "Attention needed" and Conflicts (N) (D-026).
- Settings: diagnostics export (Phase 8), hiding imported drives, and moving the Synclone folder after setup are not built yet; ignore-list changes apply after a restart.
- macOS has no equivalent of `PR_SET_PDEATHSIG` or a job object yet (Phase 6).
- Google Docs handling (§4.7) still needs a live Drive account (D-019).
- Recursive fast-list for ListR backends is not implemented (D-016).
