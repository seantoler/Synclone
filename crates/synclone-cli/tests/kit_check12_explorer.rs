//! The retest kit's check 12 demands that File Explorer's copy dialog
//! moves while a cloud-only file is copied back: at least three readings
//! of its "Items remaining" line ("1 (8.00 GB)": one item, 8.00 GB left),
//! each smaller than the one before. One reading, or a figure that never
//! changes, fails the check (the owner's demand after the 11 Dec Drime
//! runs, whose report showed "1 (8.00 GB)" and nothing about movement).
//! And the readings must fall while the download is under way: at least
//! three before Synclone's own progress reaches 100 %, the first fall
//! before it reaches 50 % (the owner's demand after the 11 Dec round, whose
//! readings all came in the seconds after the download).
//!
//! Loads the two functions out of scripts/retest/retest.ps1 by parsing it
//! (the script itself runs a whole round when started) and runs them in
//! Windows PowerShell 5.1, as the kit does. No dialog and no cloud: the
//! texts are those UI Automation read in the 11 Dec runs.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

fn kit() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scripts")
        .join("retest")
        .join("retest.ps1")
}

/// Run `body` with the two functions defined; its output and whether it
/// threw (with the message).
fn ps(body: &str) -> (Vec<String>, Option<String>) {
    let script = format!(
        "$ErrorActionPreference = 'Stop'
$ast = [System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$null)
foreach ($n in 'ConvertFrom-ItemsRemaining', 'Assert-ExplorerMoved') {{
    $f = $ast.Find({{ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq $n }}, $true)
    if (-not $f) {{ throw \"no function $n in retest.ps1\" }}
    . ([scriptblock]::Create($f.Extent.Text))
}}
# '1 (3.74 GB) @ 40': read with Synclone at 40 %; '@ ended': after its
# download ended; '@ -': its percentage not shown yet.
function Get-Readings([string[]]$t) {{
    $ended = $false
    @($t | ForEach-Object {{
        $text, $at = $_ -split ' @ '
        $r = ConvertFrom-ItemsRemaining $text
        if ($at -eq 'ended') {{ $ended = $true }}
        $svc = if ($at -match '^[0-9]+$') {{ [int]$at }} elseif ($at -eq 'ended') {{ 100 }} else {{ $null }}
        if ($svc -eq 100) {{ $ended = $true }}
        $r | Add-Member Service $svc
        $r | Add-Member During (-not $ended)
        $r
    }})
}}
try {{ {} }} catch {{ 'THREW: ' + $_.Exception.Message }}",
        kit().display().to_string().replace('\'', "''"),
        body
    );
    let out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .output()
        .expect("powershell.exe");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "powershell failed: {}\n{}",
        text,
        String::from_utf8_lossy(&out.stderr)
    );
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    let threw = lines
        .iter()
        .position(|l| l.starts_with("THREW: "))
        .map(|i| lines.remove(i)["THREW: ".len()..].to_string());
    (lines, threw)
}

#[test]
fn the_items_remaining_line_is_read_as_a_count_and_a_size() {
    let (out, threw) = ps("foreach ($t in '1 (8.00 GB)', '1 (485 MB)', '2 (1,50 GB)', ' 1 ( 120 MB ) ', 'Items remaining:', '45% complete', 'Time remaining: About 1 minute') {
            $r = ConvertFrom-ItemsRemaining $t
            if ($r) { '{0}|{1}|{2}' -f $r.Items, $r.Bytes, $r.Text } else { 'none' }
        }");
    assert_eq!(threw, None);
    assert_eq!(
        out,
        vec![
            format!("1|{}|1 (8.00 GB)", 8u64 << 30),
            format!("1|{}|1 (485 MB)", 485u64 << 20),
            format!("2|{}|2 (1,50 GB)", 3u64 << 29),
            format!("1|{}|1 (120 MB)", 120u64 << 20),
            "none".into(),
            "none".into(),
            "none".into(),
        ]
    );
}

#[test]
fn readings_falling_during_the_download_pass() {
    let (out, threw) = ps(
        "Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ -', '1 (7.41 GB) @ 7', '1 (5.02 GB) @ 37', '1 (2.10 GB) @ 74', '1 (120 MB) @ 98') @(); 'passed'",
    );
    assert_eq!(threw, None);
    assert_eq!(out, vec!["passed".to_string()]);
}

#[test]
fn one_reading_fails() {
    let (_, threw) = ps("Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0') @('1 (8.00 GB)')");
    let m = threw.expect("one reading must fail");
    assert!(m.contains("only 1 time"), "{m}");
}

#[test]
fn two_readings_fail() {
    let (_, threw) = ps("Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0', '1 (2.19 GB) @ 20') @()");
    let m = threw.expect("two readings must fail");
    assert!(m.contains("only 2 time"), "{m}");
}

/// The 11 Dec round (Drime, whole cloud): every fall came after Synclone's
/// download had ended. Before progressive hydration this passed.
#[test]
fn falls_after_the_download_ended_fail() {
    let (_, threw) =
        ps("Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0', '1 (3.27 GB) @ ended', '1 (853 MB) @ ended') @()");
    let m = threw.expect("falls after the download must fail");
    assert!(m.contains("only 1 time(s) while the download was under way"), "{m}");
}

/// Falls during the download, but only in its last seconds.
#[test]
fn falls_only_at_the_end_of_the_download_fail() {
    let (_, threw) = ps(
        "Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0', '1 (8.00 GB) @ 60', '1 (900 MB) @ 96', '1 (300 MB) @ 99', '1 (10 MB) @ ended') @()",
    );
    let m = threw.expect("falls only at the end must fail");
    assert!(m.contains("did not fall"), "{m}");
    let (_, threw) = ps(
        "Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0', '1 (900 MB) @ 96', '1 (300 MB) @ 99', '1 (10 MB) @ ended') @()",
    );
    let m = threw.expect("a first fall at 96 % must fail");
    assert!(m.contains("first moved only late") && m.contains("Synclone 96%"), "{m}");
}

/// A first fall whose Synclone percentage was not read cannot show it
/// came early.
#[test]
fn a_first_fall_with_no_percentage_fails() {
    let (_, threw) = ps("Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ -', '1 (6.00 GB) @ -', '1 (3.00 GB) @ 60', '1 (1.00 GB) @ 90') @()");
    let m = threw.expect("no percentage must fail");
    assert!(m.contains("first moved only late") && m.contains("not shown"), "{m}");
}

#[test]
fn a_size_that_goes_up_fails() {
    let (_, threw) =
        ps("Assert-ExplorerMoved (Get-Readings '1 (8.00 GB) @ 0', '1 (3.00 GB) @ 30', '1 (4.00 GB) @ 40', '1 (1.00 GB) @ 80') @()");
    let m = threw.expect("a rise must fail");
    assert!(m.contains("did not fall"), "{m}");
}

#[test]
fn no_reading_at_all_fails_and_shows_what_the_dialog_said() {
    let (_, threw) = ps("Assert-ExplorerMoved @() @('45% complete', 'Copying 1 item')");
    let m = threw.expect("no reading must fail");
    assert!(m.contains("no remaining size") && m.contains("45% complete"), "{m}");
}
