//! Layer 3 reproductions of what the 0.1.0-alpha.1 clean-account trial
//! found (PROGRESS.md, D-037). Real sync root, real rclone, real engine;
//! user actions run in a separate PowerShell process through the Shell's
//! own copy engine, the one Explorer uses for drag and drop.
#![cfg(windows)]

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use synclone_core::*;
use synclone_provider_windows::{in_sync, is_dehydrated};

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

fn names(dir: &Path) -> String {
    ps(&format!(
        "((Get-ChildItem -LiteralPath {} -Force).Name | Sort-Object) -join ','",
        q(dir)
    ))
}

/// What Explorer does on drag and drop: the Shell's copy engine
/// (`Folder.CopyHere` / `MoveHere`), with no dialogs (FOF_NOCONFIRMATION |
/// FOF_NOERRORUI | FOF_SILENT | FOF_NOCONFIRMMKDIR). It runs in another
/// process and finishes on its own thread, so wait for `done` there.
fn shell_op(verb: &str, src: &Path, dest_dir: &Path, done: &Path) -> String {
    ps(&format!(
        "$sh = New-Object -ComObject Shell.Application; $f = $sh.NameSpace({}); $f.{verb}({}, 1556); \
         $t = [DateTime]::Now; while (-not (Test-Path -LiteralPath {}) -and ([DateTime]::Now - $t).TotalSeconds -lt 30) {{ Start-Sleep -Milliseconds 200 }}; \
         Start-Sleep -Milliseconds 1500; Test-Path -LiteralPath {}",
        q(dest_dir),
        q(src),
        q(done),
        q(done)
    ))
}

/// Bug 2: after an upload finished, files and folders kept Explorer's sync
/// arrows for good, even after "Free up space" on the folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploaded_files_and_their_folders_show_in_sync() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("photos")).unwrap();
        std::fs::write(c.join("photos/old.jpg"), b"old photo").unwrap();
    })
    .await;
    names(&h.local(""));
    names(&h.local("photos"));
    let outside = h.base.join("outside");
    std::fs::create_dir_all(outside.join("album")).unwrap();
    std::fs::write(outside.join("new.jpg"), vec![1u8; 300_000]).unwrap();
    std::fs::write(outside.join("album/song.mp3"), vec![2u8; 200_000]).unwrap();
    assert_eq!(
        shell_op(
            "CopyHere",
            &outside.join("new.jpg"),
            &h.local("photos"),
            &h.local("photos/new.jpg")
        ),
        "True"
    );
    assert_eq!(
        shell_op(
            "CopyHere",
            &outside.join("album"),
            &h.local(""),
            &h.local("album/song.mp3")
        ),
        "True"
    );
    wait_for("uploaded", 30, || {
        h.cloud_file("photos/new.jpg").map(|b| b.len()) == Some(300_000)
            && h.cloud_file("album/song.mp3").map(|b| b.len()) == Some(200_000)
    })
    .await;
    // Settled: the engine has nothing left to do.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let report = |p: &str| format!("{p}: in_sync {:?}, item {:?}", in_sync(&h.local(p)), h.item(p));
    for p in ["photos/new.jpg", "album/song.mp3", "photos", "album", ""] {
        wait_for(&format!("{} shows in sync", report(p)), 15, || {
            in_sync(&h.local(p)) == Some(true)
        })
        .await;
    }
    // "Free up space" on the folder: content goes, the folder stays in sync.
    ps(&format!(
        "attrib +U -P {} /S /D; attrib +U -P {}",
        q(&h.local("album\\*")),
        q(&h.local("album"))
    ));
    wait_for("freed", 20, || is_dehydrated(&h.local("album/song.mp3"))).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for p in ["album/song.mp3", "album"] {
        assert_eq!(in_sync(&h.local(p)), Some(true), "{}", report(p));
    }
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
}

/// Bug 6a: dropping a file onto a cloud folder that is still a placeholder
/// (never opened) failed with "The cloud operation is invalid".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropping_onto_an_unopened_cloud_folder_works() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("unopened/inner")).unwrap();
        std::fs::write(c.join("unopened/there.txt"), b"there").unwrap();
    })
    .await;
    names(&h.local(""));
    assert!(h.local("unopened").exists());
    let outside = h.base.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("dropped.txt"), b"dropped here").unwrap();
    std::fs::write(outside.join("moved.txt"), b"moved here").unwrap();
    // Dropped onto the folder's icon: Explorer copies (or moves) into it.
    let copied = shell_op(
        "CopyHere",
        &outside.join("dropped.txt"),
        &h.local("unopened"),
        &h.local("unopened/dropped.txt"),
    );
    let moved = shell_op(
        "MoveHere",
        &outside.join("moved.txt"),
        &h.local("unopened/inner"),
        &h.local("unopened/inner/moved.txt"),
    );
    assert_eq!((copied.as_str(), moved.as_str()), ("True", "True"));
    wait_for("uploaded", 30, || {
        h.cloud_file("unopened/dropped.txt").as_deref() == Some(b"dropped here".as_slice())
            && h.cloud_file("unopened/inner/moved.txt").as_deref() == Some(b"moved here".as_slice())
    })
    .await;
    assert_eq!(h.cloud_file("unopened/there.txt").unwrap(), b"there");
    assert!(!outside.join("moved.txt").exists());
}

/// Bug 6b, and the rule the owner set (item 13): dragging from one cloud
/// drive to another works, for downloaded files, placeholders and
/// folders, and it is a copy. The originals stay in the first cloud and
/// come back there as placeholders; nothing goes into Synclone's trash.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_between_two_cloud_drives_copies() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("downloaded.txt"), b"downloaded one").unwrap();
        std::fs::write(c.join("placeholder.txt"), b"only in the cloud").unwrap();
        std::fs::create_dir_all(c.join("album/disc")).unwrap();
        std::fs::write(c.join("album/a.mp3"), b"track a").unwrap();
        std::fs::write(c.join("album/disc/b.mp3"), b"track b").unwrap();
    })
    .await;
    let (other, other_cloud) = h.add_drive("Other").await;
    names(&h.local(""));
    names(&h.local_in(&other, ""));
    assert_eq!(
        ps(&format!("[IO.File]::ReadAllText({})", q(&h.local("downloaded.txt")))),
        "downloaded one"
    );
    wait_for("downloaded", 10, || {
        h.item("downloaded.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    let dst = h.local_in(&other, "");
    for (name, done) in [
        ("downloaded.txt", "downloaded.txt"),
        ("placeholder.txt", "placeholder.txt"),
        ("album", "album/disc/b.mp3"),
    ] {
        let r = shell_op("MoveHere", &h.local(name), &dst, &h.local_in(&other, done));
        assert_eq!(
            r,
            "True",
            "{name} arrived in the other drive
ops {:?}
activity {:#?}
there: {}",
            h.eng.db.ops(None).unwrap(),
            h.eng
                .db
                .activity(15)
                .unwrap()
                .into_iter()
                .map(|a| a.message)
                .collect::<Vec<_>>(),
            ps(&format!(
                "(Get-ChildItem -Recurse -Force {} | % {{ $_.FullName }}) -join ' | '",
                q(&dst)
            ))
        );
    }
    let in_other = |p: &str| std::fs::read(other_cloud.join(p)).ok();
    wait_for("uploaded to the other cloud", 40, || {
        in_other("downloaded.txt").as_deref() == Some(b"downloaded one".as_slice())
            && in_other("placeholder.txt").as_deref() == Some(b"only in the cloud".as_slice())
            && in_other("album/a.mp3").as_deref() == Some(b"track a".as_slice())
            && in_other("album/disc/b.mp3").as_deref() == Some(b"track b".as_slice())
    })
    .await;
    // The first cloud keeps everything, and shows it again as placeholders.
    for (p, body) in [
        ("downloaded.txt", &b"downloaded one"[..]),
        ("placeholder.txt", b"only in the cloud"),
        ("album/a.mp3", b"track a"),
        ("album/disc/b.mp3", b"track b"),
    ] {
        assert_eq!(h.cloud_file(p).as_deref(), Some(body), "{p} kept in the first cloud");
    }
    wait_for("originals back as placeholders", 20, || {
        h.local("downloaded.txt").exists() && h.local("placeholder.txt").exists() && h.local("album").exists()
    })
    .await;
    assert!(is_dehydrated(&h.local("placeholder.txt")));
    let trash = h.eng.trash_list().unwrap();
    assert!(trash.is_empty(), "no trash entries: {trash:?}");
    // Everything shows in sync on both sides.
    tokio::time::sleep(Duration::from_secs(3)).await;
    for p in [
        h.local_in(&other, "downloaded.txt"),
        h.local_in(&other, "placeholder.txt"),
        h.local_in(&other, "album/disc/b.mp3"),
        h.local_in(&other, "album"),
        h.local("downloaded.txt"),
        h.local("placeholder.txt"),
    ] {
        assert_eq!(in_sync(&p), Some(true), "{} in sync", p.display());
    }
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
}

/// Bugs 2 and 3: files that were moved around stayed on sync arrows, and
/// "Free up space" then no longer worked on their folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn renamed_and_moved_files_stay_in_sync_and_can_be_freed() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("a")).unwrap();
        std::fs::create_dir_all(c.join("b")).unwrap();
        for n in ["one", "two", "three"] {
            std::fs::write(c.join(format!("a/{n}.jpg")), format!("photo {n}")).unwrap();
        }
    })
    .await;
    names(&h.local(""));
    names(&h.local("a"));
    names(&h.local("b"));
    for n in ["one", "two", "three"] {
        ps(&format!(
            "[IO.File]::ReadAllText({}) | Out-Null",
            q(&h.local(&format!("a/{n}.jpg")))
        ));
    }
    wait_for("downloaded", 15, || {
        ["one", "two", "three"]
            .iter()
            .all(|n| h.item(&format!("a/{n}.jpg")).map(|i| i.local_state) == Some(LocalState::Downloaded))
    })
    .await;
    // Rename one, move one to another folder and back again.
    ps(&format!(
        "Rename-Item -LiteralPath {} -NewName 'uno.jpg'",
        q(&h.local("a/one.jpg"))
    ));
    shell_op("MoveHere", &h.local("a/two.jpg"), &h.local("b"), &h.local("b/two.jpg"));
    wait_for("moved in the cloud", 20, || {
        h.cloud_file("b/two.jpg").is_some() && h.cloud_file("a/uno.jpg").is_some()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    shell_op("MoveHere", &h.local("b/two.jpg"), &h.local("a"), &h.local("a/two.jpg"));
    wait_for("moved back in the cloud", 20, || h.cloud_file("a/two.jpg").is_some()).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let report = |p: &str| {
        format!(
            "{p}: in_sync {:?}, attrs {:?}, item {:?}
activity {:?}",
            in_sync(&h.local(p)),
            synclone_provider_windows::attributes(&h.local(p)),
            h.item(p).map(|i| (i.local_state, i.local_base)),
            h.eng
                .db
                .activity(8)
                .unwrap()
                .into_iter()
                .map(|a| a.message)
                .collect::<Vec<_>>()
        )
    };
    for p in ["a/uno.jpg", "a/two.jpg", "a/three.jpg", "a", "b"] {
        wait_for(&format!("{} in sync", report(p)), 15, || {
            in_sync(&h.local(p)) == Some(true)
        })
        .await;
    }
    // "Free up space" on the folder frees every file in it.
    ps(&format!(
        "attrib +U -P {} /S /D; attrib +U -P {}",
        q(&h.local(r"a\*")),
        q(&h.local("a"))
    ));
    wait_for(
        &format!(
            "all freed: {} / {} / {}",
            report("a/uno.jpg"),
            report("a/two.jpg"),
            report("a/three.jpg")
        ),
        20,
        || {
            ["a/uno.jpg", "a/two.jpg", "a/three.jpg"]
                .iter()
                .all(|p| is_dehydrated(&h.local(p)))
        },
    )
    .await;
    assert!(h.eng.trash_list().unwrap().is_empty());
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
}

/// Bug 3, the second half: "Free up space" used to require Windows' own
/// in-sync mark, so a file that had lost it (a rename clears it) could
/// never be freed again. The engine's record decides now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn freeing_works_when_windows_lost_the_in_sync_mark() {
    require_cloud_files!();
    let mut h = harness_with(|c| {
        std::fs::write(c.join("song.mp3"), b"la la la").unwrap();
    })
    .await;
    names(&h.local(""));
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("song.mp3"))
    ));
    wait_for("downloaded", 15, || {
        h.item("song.mp3").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    wait_for("in sync", 10, || in_sync(&h.local("song.mp3")) == Some(true)).await;
    // What a rename does to the mark, without anything telling the engine.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .access_mode(0)
            .share_mode(7)
            .custom_flags(0x0200_0000 | 0x0010_0000) // BACKUP_SEMANTICS | OPEN_NO_RECALL
            .open(h.local("song.mp3"))
            .unwrap();
        let mut ph = cloud_filter::placeholder::Placeholder::from(f);
        ph.mark_in_sync(false, None).unwrap();
    }
    assert_eq!(in_sync(&h.local("song.mp3")), Some(false));
    h.eng.free(h.d.id, &rp("song.mp3"), false).unwrap();
    assert!(is_dehydrated(&h.local("song.mp3")), "freed");
    assert_eq!(h.item("song.mp3").unwrap().local_state, LocalState::Placeholder);
    assert_eq!(h.cloud_file("song.mp3").unwrap(), b"la la la");
    // An edited file is never freed, mark or no mark.
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("song.mp3"))
    ));
    wait_for("downloaded again", 15, || {
        h.item("song.mp3").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    h.stop();
    ps(&format!(
        "[IO.File]::AppendAllText({}, ' edited')",
        q(&h.local("song.mp3"))
    ));
    let kept = h.eng.free(h.d.id, &rp("song.mp3"), false).unwrap();
    assert_eq!(kept, vec![rp("song.mp3")]);
    assert_eq!(std::fs::read(h.local("song.mp3")).unwrap(), b"la la la edited");
}

/// Bug 4, the loop: deleting a conflict copy made it come back a moment
/// later, again and again. Explorer keeps photos and audio files open for
/// reading (previews, thumbnails, properties), so the last step of a
/// conflict (the cloud version takes the name) has to wait; while it
/// waited, every retry made a new copy if the old one was gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_conflict_copy_does_not_come_back() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("cover.jpg"), b"cloud v1").unwrap();
    })
    .await;
    names(&h.local(""));
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("cover.jpg"))
    ));
    wait_for("downloaded", 15, || {
        h.item("cover.jpg").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    // A real conflict: changed here and in the cloud.
    h.put_cloud("cover.jpg", b"cloud v2, edited in the browser");
    ps(&format!(
        "[IO.File]::WriteAllText({}, 'local edit')",
        q(&h.local("cover.jpg"))
    ));
    // Something reads the file the whole time (as Explorer's preview does).
    let mut reader = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "$f = [IO.File]::Open({}, 'Open', 'Read', 'ReadWrite'); Start-Sleep -Seconds 25; $f.Close()",
                q(&h.local("cover.jpg"))
            ),
        ])
        .spawn()
        .unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.poll().await;
    let copies = |dir: &Path| -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("(conflict - "))
            .collect()
    };
    // The same wait as `wait_for`, saying what Synclone was doing if it
    // runs out (it did once in CI on PR #18, with nothing to go by).
    let until = std::time::Instant::now() + Duration::from_secs(20);
    while !(copies(&h.local("")).len() == 1 && copies(&h.cloud).len() == 1) {
        if std::time::Instant::now() > until {
            panic!(
                "timed out waiting for: conflict copy made and uploaded
here: {:?}
in the cloud: {:?}
steps: {:?}
Recent activity: {:?}",
                copies(&h.local("")),
                copies(&h.cloud),
                h.eng
                    .db
                    .ops(None)
                    .unwrap()
                    .iter()
                    .map(|o| format!(
                        "{} {} {} tries={} {:?}",
                        o.kind, o.path, o.state, o.attempts, o.last_error
                    ))
                    .collect::<Vec<_>>(),
                h.eng
                    .db
                    .activity(100)
                    .unwrap()
                    .iter()
                    .rev()
                    .map(|a| a.message.clone())
                    .collect::<Vec<_>>()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let copy = copies(&h.local("")).remove(0);
    ps(&format!("Remove-Item -LiteralPath {}", q(&h.local(&copy))));
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(copies(&h.local("")).is_empty(), "came back: {:?}", copies(&h.local("")));
    assert_eq!(
        copies(&h.cloud).len(),
        1,
        "one copy in the cloud: {:?}",
        copies(&h.cloud)
    );
    // Once the reader lets go, the cloud version takes the name.
    let _ = reader.wait();
    let dbg = format!(
        "{:?}
{:?}",
        h.eng.db.ops(None).unwrap(),
        h.eng
            .db
            .activity(10)
            .unwrap()
            .into_iter()
            .map(|a| a.message)
            .collect::<Vec<_>>()
    );
    wait_for(&format!("the cloud version takes the name {dbg}"), 30, || {
        std::fs::read(h.local("cover.jpg")).ok().as_deref() == Some(b"cloud v2, edited in the browser".as_slice())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(copies(&h.local("")).is_empty(), "came back: {:?}", copies(&h.local("")));
    assert_eq!(copies(&h.cloud).len(), 1);
    assert_eq!(h.eng.db.conflicts(true).unwrap().len(), 1);
}

/// Item 13: moving out to an ordinary folder is copying too. The files
/// arrive with their content (Windows downloads them on the way out), the
/// cloud keeps them, they come back here as placeholders, and nothing goes
/// into Synclone's trash. Deleting (to the Recycle Bin) still does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_out_to_an_ordinary_folder_keeps_the_cloud_original() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("downloaded.txt"), b"downloaded one").unwrap();
        std::fs::write(c.join("placeholder.txt"), b"only in the cloud").unwrap();
        std::fs::create_dir_all(c.join("album/disc")).unwrap();
        std::fs::write(c.join("album/disc/b.mp3"), b"track b").unwrap();
        std::fs::write(c.join("deleted.txt"), b"deleted").unwrap();
    })
    .await;
    names(&h.local(""));
    ps(&format!(
        "[IO.File]::ReadAllText({}) | Out-Null",
        q(&h.local("downloaded.txt"))
    ));
    wait_for("downloaded", 10, || {
        h.item("downloaded.txt").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    let outside = h.base.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    for (name, done) in [
        ("downloaded.txt", "downloaded.txt"),
        ("placeholder.txt", "placeholder.txt"),
        ("album", "album/disc/b.mp3"),
    ] {
        assert_eq!(
            shell_op("MoveHere", &h.local(name), &outside, &outside.join(done)),
            "True",
            "{name}"
        );
    }
    assert_eq!(
        std::fs::read(outside.join("placeholder.txt")).unwrap(),
        b"only in the cloud"
    );
    assert_eq!(std::fs::read(outside.join("album/disc/b.mp3")).unwrap(), b"track b");
    wait_for("originals back as placeholders", 20, || {
        h.local("downloaded.txt").exists() && h.local("placeholder.txt").exists() && h.local("album").exists()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(is_dehydrated(&h.local("downloaded.txt")));
    assert!(
        h.eng.trash_list().unwrap().is_empty(),
        "{:?}",
        h.eng.trash_list().unwrap()
    );
    for p in ["downloaded.txt", "placeholder.txt", "album/disc/b.mp3", "deleted.txt"] {
        assert!(h.cloud_file(p).is_some(), "{p} kept in the cloud");
    }
    // A delete is still a delete: into Synclone's trash.
    ps(&format!(
        "Add-Type -AssemblyName Microsoft.VisualBasic; [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile({}, 'OnlyErrorDialogs', 'SendToRecycleBin')",
        q(&h.local("deleted.txt"))
    ));
    wait_for("in the trash", 20, || h.eng.trash_list().unwrap().len() == 1).await;
}

/// Item 15: "Free up space" on one file inside an "Always keep on this
/// device" folder sticks for that file; the folder's setting does not
/// download it again. Opening it or "Always keep" on it brings it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn freeing_one_file_in_a_kept_folder_sticks() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::create_dir_all(c.join("music")).unwrap();
        std::fs::write(c.join("music/a.mp3"), b"track a").unwrap();
        std::fs::write(c.join("music/b.mp3"), b"track b").unwrap();
    })
    .await;
    names(&h.local(""));
    ps(&format!("attrib +P {}", q(&h.local("music"))));
    wait_for("folder kept", 30, || {
        h.local("music/b.mp3").exists()
            && !is_dehydrated(&h.local("music/a.mp3"))
            && !is_dehydrated(&h.local("music/b.mp3"))
    })
    .await;
    wait_for("recorded", 10, || {
        h.item("music/b.mp3").map(|i| i.local_state) == Some(LocalState::Downloaded)
    })
    .await;
    ps(&format!("attrib -P +U {}", q(&h.local("music/b.mp3"))));
    wait_for("freed", 20, || is_dehydrated(&h.local("music/b.mp3"))).await;
    // Polls, scans and reconciles: it stays free.
    for _ in 0..3 {
        h.poll().await;
        h.eng.scan_drive(h.d.id).unwrap();
        h.eng.enqueue_reconcile(h.d.id, &rp("music/b.mp3"), 0).unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert!(
        is_dehydrated(&h.local("music/b.mp3")),
        "downloaded again: {:?}",
        h.item("music/b.mp3")
    );
    assert!(!is_dehydrated(&h.local("music/a.mp3")), "the rest stays kept");
    // A new file in the kept folder still downloads by itself.
    h.put_cloud("music/c.mp3", b"track c");
    h.poll().await;
    wait_for("new file kept", 20, || {
        h.local("music/c.mp3").exists() && !is_dehydrated(&h.local("music/c.mp3"))
    })
    .await;
    // Opening the freed file downloads it again.
    assert_eq!(
        ps(&format!("[IO.File]::ReadAllText({})", q(&h.local("music/b.mp3")))),
        "track b"
    );
}

/// Item 12 on a real sync root: Disconnect keeps the folder, its downloaded
/// files and edits as ordinary files, removes cloud-only placeholders, and
/// makes no cloud calls; connecting again resumes with the three-way rules.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnect_keeps_files_in_place_and_reconnecting_resumes() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("kept.txt"), b"kept").unwrap();
        std::fs::write(c.join("edited.txt"), b"before").unwrap();
        std::fs::write(c.join("cloud.txt"), b"cloud v1").unwrap();
        std::fs::write(c.join("online.txt"), b"only in the cloud").unwrap();
        std::fs::create_dir_all(c.join("sub")).unwrap();
        std::fs::write(c.join("sub/deep.txt"), b"deep").unwrap();
    })
    .await;
    names(&h.local(""));
    names(&h.local("sub"));
    for p in ["kept.txt", "edited.txt", "cloud.txt"] {
        ps(&format!("[IO.File]::ReadAllText({}) | Out-Null", q(&h.local(p))));
    }
    wait_for("downloaded", 15, || {
        ["kept.txt", "edited.txt", "cloud.txt"]
            .iter()
            .all(|p| h.item(p).map(|i| i.local_state) == Some(LocalState::Downloaded))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let cloud_before = h.cloud_snapshot();
    h.eng.disconnect(h.d.id, false).await.unwrap();
    assert_eq!(h.cloud_snapshot(), cloud_before, "nothing changed in the cloud");
    assert!(h.local("").is_dir(), "the folder keeps its place and name");
    // Kept with their content, and shown as not synced: no cloud icon, no
    // sync arrows (retest bug 3; until then they were ordinary files,
    // which Explorer shows with sync arrows inside a sync root).
    for p in ["kept.txt", "edited.txt", "cloud.txt"] {
        assert!(!is_dehydrated(&h.local(p)), "{p} keeps its content");
        assert_eq!(explorer_icon(&h.local(p)), Icon::Other(9), "{p} shows no sync status");
    }
    assert_eq!(std::fs::read(h.local("kept.txt")).unwrap(), b"kept");
    assert!(!h.local("online.txt").exists(), "cloud-only placeholder removed");
    assert!(!h.local("sub/deep.txt").exists());
    // While disconnected.
    std::fs::write(h.local("edited.txt"), b"after, edited while disconnected").unwrap();
    std::fs::write(h.local("new.txt"), b"new while disconnected").unwrap();
    h.put_cloud("cloud.txt", b"cloud v2, longer");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        h.cloud_file("edited.txt").unwrap(),
        b"before",
        "nothing syncs while disconnected"
    );
    // Connect again.
    h.eng.reconnect(h.d.id).await.unwrap();
    h.poll().await;
    wait_for("changes synced", 30, || {
        h.cloud_file("edited.txt").as_deref() == Some(b"after, edited while disconnected".as_slice())
            && h.cloud_file("new.txt").as_deref() == Some(b"new while disconnected".as_slice())
            && std::fs::read(h.local("cloud.txt")).ok().as_deref() == Some(b"cloud v2, longer".as_slice())
            && h.local("online.txt").exists()
    })
    .await;
    assert!(is_dehydrated(&h.local("online.txt")), "back as a placeholder");
    assert_eq!(names(&h.local("sub")), "deep.txt");
    tokio::time::sleep(Duration::from_secs(3)).await;
    for p in ["kept.txt", "edited.txt", "cloud.txt", "new.txt", "online.txt", ""] {
        assert_eq!(in_sync(&h.local(p)), Some(true), "{p} in sync");
    }
    assert!(h.eng.db.conflicts(false).unwrap().is_empty());
    assert!(h.eng.trash_list().unwrap().is_empty());
    let names_now = names(&h.local(""));
    assert!(!names_now.contains("conflict"), "{names_now}");
}
