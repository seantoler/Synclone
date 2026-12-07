//! Layer 3 reproductions of what the 6 Dec retest found (D-046). Real sync
//! root, real rclone, real engine; other programs run as separate
//! processes.
#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use synclone_provider_windows::is_dehydrated;

macro_rules! require_cloud_files {
    () => {
        if !cloud_files_supported() {
            return;
        }
    };
}

fn activity(h: &H) -> Vec<(String, Option<String>)> {
    h.eng
        .db
        .activity(500)
        .unwrap()
        .into_iter()
        .map(|a| (a.message, a.details))
        .collect()
}

fn downloads(h: &H) -> Vec<String> {
    activity(h)
        .into_iter()
        .map(|a| a.0)
        .filter(|m| m.starts_with("Downloaded") || m.starts_with("Fetched"))
        .collect()
}

async fn within(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        if std::time::Instant::now() > until {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    true
}

async fn wait_icon(what: &str, p: &Path, want: Icon, secs: u64) {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let now = explorer_icon(p);
        if now == want {
            return;
        }
        if std::time::Instant::now() > until {
            panic!("{what}: Explorer shows {now:?} for {}, expected {want:?}", p.display());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A copy of cmd.exe under `name` in the test's folder: a program that
/// Windows reports by that name when it reads a file.
fn program_named(h: &H, name: &str) -> PathBuf {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let dir = h.base.join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(name);
    std::fs::copy(Path::new(&sys).join(r"System32\cmd.exe"), &exe).unwrap();
    exe
}

/// What `exe` (a cmd.exe copy) reads from `file`: an ordinary read, as a
/// program does that never asks Windows for the whole file by name.
fn read_with(exe: &Path, file: &Path) -> String {
    let out = std::process::Command::new(exe)
        .args(["/d", "/c", "type"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

// ------------------------------------------------------------------
// N4: the sync arrows that stayed on q1b.txt
// ------------------------------------------------------------------

/// N4, what was seen in Explorer: after "Renamed q1a.txt to q1b.txt" and
/// the download that followed, q1b.txt kept its sync arrows until the
/// folder was refreshed. q1b.txt was an empty file. Windows clears a
/// file's in-sync mark when it is renamed; the download put the mark back,
/// but with nothing to write into an empty file Windows told Explorer
/// nothing, and neither did Synclone (it does after every other status
/// change). big2.jpg, which has content, did not keep its arrows.
///
/// Here the cloud's copy of a renamed empty file gets a new time on a
/// service that keeps times, which is a new version and still a download.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_into_a_renamed_empty_file_tells_explorer() {
    require_cloud_files!();
    let h = harness().await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    ps(&format!(
        "New-Item -ItemType File -Path {} | Out-Null",
        q(&h.local("q1a.txt"))
    ));
    wait_for("uploaded", 20, || h.cloud_file("q1a.txt").is_some()).await;
    wait_icon("uploaded", &h.local("q1a.txt"), Icon::Tick, 15).await;
    ps(&format!(
        "Rename-Item -LiteralPath {} -NewName 'q1b.txt'",
        q(&h.local("q1a.txt"))
    ));
    wait_for("renamed in the cloud", 20, || h.cloud_file("q1b.txt").is_some()).await;
    wait_for("the rename is finished", 20, || {
        h.eng.db.ops_for(h.d.id).unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;

    let listener = ShellListener::start(&h.root);
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(h.cloud_path("q1b.txt"))
        .unwrap()
        .set_modified(later)
        .unwrap();
    h.poll().await;
    wait_for("the download", 20, || {
        downloads(&h).iter().any(|m| m == "Downloaded q1b.txt")
    })
    .await;
    wait_icon("after the download", &h.local("q1b.txt"), Icon::Tick, 15).await;
    assert!(
        within(10, || listener.told(&h.local("q1b.txt"))).await,
        "Explorer was not told that q1b.txt is in sync again; heard {}",
        listener.dump()
    );
}

/// N4 on a real sync root, as a guard: on a drive compared as Drime is, a
/// picture of a few megabytes is uploaded and renamed; nothing is
/// downloaded, the file keeps its own modified time (2 Feb 2021 in the
/// trial; it became the time of the download), and Explorer shows it in
/// sync. The engine tests (`synclone-provider-stub` `dec6_retest`) are
/// the ones that fail without the fix: the fake cloud here is a folder,
/// which does not restamp files as Drime does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_a_drime_like_drive_upload_and_rename_download_nothing() {
    require_cloud_files!();
    let h = harness().await;
    let mut d = h.eng.drive(h.d.id).unwrap();
    d.hash_type = None;
    d.keeps_mod_times = false;
    d.provider_type = "drime".into();
    h.eng.db.update_drive(&d).unwrap();
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));

    let src = h.base.join("big.jpg");
    let data: Vec<u8> = (0..4_894_645usize)
        .map(|i| (i % 251) as u8 ^ (i / 4096) as u8)
        .collect();
    std::fs::write(&src, &data).unwrap();
    ps(&format!(
        "(Get-Item -LiteralPath {0}).LastWriteTimeUtc = [datetime]'2021-02-03T02:24:40Z'; Copy-Item -LiteralPath {0} -Destination {1}",
        q(&src),
        q(&h.local("big.jpg"))
    ));
    let taken = std::fs::metadata(&src).unwrap().modified().unwrap();
    wait_for("uploaded", 30, || {
        h.cloud_file("big.jpg").map(|b| b.len()) == Some(data.len())
    })
    .await;
    wait_icon("uploaded", &h.local("big.jpg"), Icon::Tick, 20).await;
    let listener = ShellListener::start(&h.root);
    ps(&format!(
        "Rename-Item -LiteralPath {} -NewName 'big2.jpg'",
        q(&h.local("big.jpg"))
    ));
    wait_for("renamed in the cloud", 20, || h.cloud_file("big2.jpg").is_some()).await;
    wait_for("the rename is finished", 20, || {
        h.eng.db.ops_for(h.d.id).unwrap().is_empty()
    })
    .await;
    h.poll().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    wait_for("nothing left to do", 20, || {
        h.eng.db.ops_for(h.d.id).unwrap().is_empty()
    })
    .await;

    assert!(downloads(&h).is_empty(), "{:?}", activity(&h));
    assert_eq!(
        std::fs::metadata(h.local("big2.jpg")).unwrap().modified().unwrap(),
        taken,
        "the file keeps its own modified time"
    );
    assert!(!is_dehydrated(&h.local("big2.jpg")));
    assert_eq!(std::fs::read(h.local("big2.jpg")).unwrap(), data);
    wait_icon("after the rename", &h.local("big2.jpg"), Icon::Tick, 15).await;
    assert!(
        within(10, || listener.told(&h.local("big2.jpg"))).await,
        "Explorer was not told that big2.jpg is in sync; heard {}",
        listener.dump()
    );
}

// ------------------------------------------------------------------
// F3: opening Explorer downloaded the most recent picture
// ------------------------------------------------------------------

/// F3: "downloading ...\Sean in backyard - cropped.jpg (169287 bytes):
/// requested by explorer.exe (process 24880) (priority 5, bytes
/// 0..169287)", with no "explicit", each time an Explorer window opened on
/// Home. A program called explorer.exe that just reads a cloud-only file
/// gets nothing and downloads nothing; any other program reading it the
/// same way downloads it, and Recent activity says how it was asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explorer_reading_a_file_by_itself_downloads_nothing() {
    require_cloud_files!();
    let h = harness_with(|c| {
        std::fs::write(c.join("Sean in backyard.jpg"), b"not really a picture").unwrap();
    })
    .await;
    h.poll().await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    let file = h.local("Sean in backyard.jpg");
    wait_for("the placeholder", 20, || file.exists()).await;
    assert!(is_dehydrated(&file));

    let explorer = program_named(&h, "explorer.exe");
    let read = read_with(&explorer, &file);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        is_dehydrated(&file),
        "a plain read by explorer.exe downloaded the file (it read {read:?})"
    );
    assert!(!read.contains("picture"), "explorer.exe was given the content");
    assert!(downloads(&h).is_empty(), "{:?}", activity(&h));
    let acts = activity(&h);
    assert!(
        acts.iter()
            .any(|(m, d)| m.starts_with("Did not download Sean in backyard.jpg")
                && m.contains("File Explorer")
                && d.as_deref().unwrap_or("").contains("explorer.exe")
                && d.as_deref().unwrap_or("").contains("not an explicit request")),
        "Recent activity says what was refused, who asked and how: {acts:?}"
    );

    // The same read by a program a person opens the file with downloads it.
    let viewer = program_named(&h, "viewer.exe");
    assert_eq!(read_with(&viewer, &file), "not really a picture");
    wait_for("downloaded", 15, || !is_dehydrated(&file)).await;
    wait_for("the download in Recent activity, with how it was asked for", 10, || {
        activity(&h).iter().any(|(m, d)| {
            m == "Downloaded Sean in backyard.jpg"
                && d.as_deref().unwrap_or("").contains("viewer.exe")
                && d.as_deref().unwrap_or("").contains("Not an explicit request")
        })
    })
    .await;
}

/// F3, the other half: what the real explorer.exe does when a person
/// copies or moves a cloud-only file out of the drive must keep working.
/// Its copy engine (the one behind paste and drag and drop) is driven
/// through the Explorer window's own folder object, so it runs inside
/// explorer.exe, and it asks for the whole file by name: an explicit
/// request, which is never refused.
///
/// Opens two Explorer windows for about twenty seconds, so it runs only
/// with `SYNCLONE_EXPLORER_WINDOW_TEST=1`, like the other Explorer-window
/// tests. (Not through the clipboard: a clipboard manager on the
/// development PC reads every copied file and downloaded it first.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn explorer_copying_or_moving_a_file_out_still_downloads_it() {
    require_cloud_files!();
    if std::env::var("SYNCLONE_EXPLORER_WINDOW_TEST").as_deref() != Ok("1") {
        eprintln!("SKIPPED: set SYNCLONE_EXPLORER_WINDOW_TEST=1 to open Explorer windows for this test");
        return;
    }
    let h = harness_with(|cloud| {
        std::fs::write(cloud.join("copy.jpg"), vec![7u8; 300_000]).unwrap();
        std::fs::write(cloud.join("move.jpg"), vec![9u8; 200_000]).unwrap();
    })
    .await;
    let dest = h.base.join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let dir = h.local("");
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&dir)));
    wait_for("placeholders", 30, || {
        is_dehydrated(&dir.join("copy.jpg")) && is_dehydrated(&dir.join("move.jpg"))
    })
    .await;
    let out = ps(&format!(
        "Start-Process explorer.exe -ArgumentList '\"{0}\"'; Start-Process explorer.exe -ArgumentList '\"{1}\"'; Start-Sleep 5; \
         $sh = New-Object -ComObject Shell.Application; \
         $src = @($sh.Windows() | Where-Object {{ $_.Document.Folder.Self.Path -eq '{0}' }})[0]; \
         $dst = @($sh.Windows() | Where-Object {{ $_.Document.Folder.Self.Path -eq '{1}' }})[0]; \
         if (-not $src -or -not $dst) {{ if ($src) {{ $src.Quit() }}; if ($dst) {{ $dst.Quit() }}; 'no windows'; return }}; \
         try {{ $dst.Document.Folder.CopyHere('{0}\\copy.jpg', 16); Start-Sleep 6; \
         $dst.Document.Folder.MoveHere('{0}\\move.jpg', 16); Start-Sleep 6 }} \
         finally {{ $src.Quit(); $dst.Quit() }}; 'done'",
        dir.display(),
        dest.display()
    ));
    if out.trim() == "no windows" {
        eprintln!("SKIPPED: no Explorer window could be opened here (no desktop)");
        return;
    }
    assert_eq!(
        std::fs::read(dest.join("copy.jpg")).ok().map(|b| b.len()),
        Some(300_000),
        "copied out"
    );
    assert_eq!(
        std::fs::read(dest.join("move.jpg")).ok().map(|b| b.len()),
        Some(200_000),
        "moved out"
    );
    wait_for(
        "both downloads in Recent activity as explicit requests by explorer.exe",
        15,
        || {
            ["copy.jpg", "move.jpg"].iter().all(|n| {
                activity(&h).iter().any(|(m, d)| {
                    m == &format!("Downloaded {n}")
                        && d.as_deref().unwrap_or("").contains("explorer.exe")
                        && d.as_deref().unwrap_or("").contains("Explicit request")
                })
            })
        },
    )
    .await;
    assert!(
        !activity(&h).iter().any(|(m, _)| m.starts_with("Did not download")),
        "{:?}",
        activity(&h)
    );
}

// ------------------------------------------------------------------
// N6: the uninstaller left rclone.exe behind
// ------------------------------------------------------------------

/// N6: an uninstall of the copy for everyone left `C:\Program
/// Files\Synclone\rclone.exe`: it was still running (for another person)
/// when its file was deleted. Programs running from the install folder are
/// stopped, whoever they belong to, and have exited when the call returns,
/// so their files can be deleted at once. A program of the same name
/// somewhere else is left alone.
#[test]
fn programs_running_from_the_install_folder_are_stopped_before_it_is_deleted() {
    use std::process::{Command, Stdio};
    let tmp = tempfile::tempdir().unwrap();
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let cmd = Path::new(&sys).join(r"System32\cmd.exe");
    let install = tmp.path().join("Program Files").join("Synclone");
    let elsewhere = tmp.path().join("elsewhere");
    for d in [&install, &elsewhere] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::copy(&cmd, d.join("rclone.exe")).unwrap();
    }
    std::fs::copy(&cmd, install.join("Synclone.exe")).unwrap();
    // `pause` waits on a pipe that is never written to.
    let waiting = |exe: PathBuf| {
        Command::new(exe)
            .args(["/d", "/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut ours = [
        waiting(install.join("rclone.exe")),
        waiting(install.join("Synclone.exe")),
    ];
    let mut other = waiting(elsewhere.join("rclone.exe"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        std::fs::remove_file(install.join("rclone.exe")).is_err(),
        "a running program's file cannot be deleted: what the trial ran into"
    );

    let stopped = synclone_provider_windows::uninstall::stop_programs_in(
        &install,
        &["Synclone.exe", "rclone.exe"],
        Duration::from_secs(20),
    );
    let mut pids: Vec<u32> = stopped.iter().map(|s| s.pid).collect();
    pids.sort();
    let mut want: Vec<u32> = ours.iter().map(|c| c.id()).collect();
    want.sort();
    assert_eq!(pids, want, "{stopped:?}");
    assert!(stopped.iter().all(|s| s.gone), "{stopped:?}");
    // At once, with no waiting: the folder can go.
    std::fs::remove_file(install.join("rclone.exe")).unwrap();
    std::fs::remove_file(install.join("Synclone.exe")).unwrap();
    std::fs::remove_dir(&install).unwrap();
    assert!(other.try_wait().unwrap().is_none(), "another rclone.exe was stopped");
    other.kill().unwrap();
    let _ = other.wait();
    for c in &mut ours {
        let _ = c.wait();
    }
}

// ------------------------------------------------------------------
// A rename Windows reports only as two changes (found by CI on PR #18)
// ------------------------------------------------------------------

/// `a_rename_or_delete_before_the_first_upload_is_not_an_error` failed in
/// CI with the old name still in the cloud and in Synclone's Trash: the
/// file had been renamed while its first upload ran, when it was not a
/// cloud file to Windows yet, so no rename was reported, only two changed
/// names. The engine tests (`a_rename_reported_only_as_two_changes_is_
/// still_a_rename`) cover the decision; this covers what Explorer shows.
///
/// The same thing made on purpose: an uploaded file is copied to a new
/// name with its modified time and the original is removed, which Windows
/// never reports as a rename. One file in the cloud under the new name,
/// nothing in the Trash, nothing uploaded again, and the new name shows
/// the tick: it is an ordinary file until Synclone makes it a cloud file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rename_seen_as_gone_and_new_is_one_cloud_file_with_a_tick() {
    require_cloud_files!();
    let h = harness().await;
    ps(&format!("Get-ChildItem -LiteralPath {} | Out-Null", q(&h.local(""))));
    std::fs::write(h.base.join("typed.txt"), b"typed at once").unwrap();
    ps(&format!(
        "Copy-Item -LiteralPath {} -Destination {}",
        q(&h.base.join("typed.txt")),
        q(&h.local("New Text Document.txt"))
    ));
    wait_for("uploaded", 20, || h.cloud_file("New Text Document.txt").is_some()).await;
    wait_icon("uploaded", &h.local("New Text Document.txt"), Icon::Tick, 15).await;
    wait_for("nothing left to do", 20, || {
        h.eng.db.ops_for(h.d.id).unwrap().is_empty()
    })
    .await;
    let uploads = |h: &H| activity(h).iter().filter(|(m, _)| m.starts_with("Uploaded")).count();
    assert_eq!(uploads(&h), 1);

    // .NET's File.Copy keeps the modified time; no rename is reported.
    ps(&format!(
        "[IO.File]::Copy({0}, {1}); [IO.File]::Delete({0})",
        q(&h.local("New Text Document.txt")),
        q(&h.local("renamed.txt"))
    ));
    wait_for("the new name in the cloud", 30, || {
        h.cloud_file("renamed.txt").is_some()
    })
    .await;
    wait_for("nothing left to do", 30, || {
        h.eng.db.ops_for(h.d.id).unwrap().is_empty()
    })
    .await;
    let trash: Vec<String> = h
        .eng
        .db
        .trash(None)
        .unwrap()
        .iter()
        .map(|t| t.path.to_string())
        .collect();
    assert!(
        h.cloud_file("New Text Document.txt").is_none(),
        "the old name is still in the cloud (Synclone's Trash: {trash:?}): {:?}",
        activity(&h)
    );
    assert!(trash.is_empty(), "{trash:?}: {:?}", activity(&h));
    assert_eq!(uploads(&h), 1, "nothing is uploaded again: {:?}", activity(&h));
    assert_eq!(h.cloud_file("renamed.txt").as_deref(), Some(&b"typed at once"[..]));
    assert_eq!(std::fs::read(h.local("renamed.txt")).unwrap(), b"typed at once");
    wait_icon("after the rename", &h.local("renamed.txt"), Icon::Tick, 15).await;
}
