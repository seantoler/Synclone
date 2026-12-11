//! The retest kit's guard before it deletes anything for good from a cloud
//! service's own trash (scripts/retest/test-accounts.ps1, D-064). The kit
//! may only do that in the throwaway test accounts: the signed-in account
//! must be the one recorded for that service, and the test machine must
//! have been restored from a snapshot recorded as holding only test
//! accounts. Real accounts have been signed in inside that machine before.
//!
//! Runs the guard's own functions in Windows PowerShell 5.1, as the kit
//! does. No cloud and no rclone: the answers are the services' answers as
//! JSON, and the account names are made up.

#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

fn guard() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scripts")
        .join("retest")
        .join("test-accounts.ps1")
}

/// Run `body` after dot-sourcing the guard; its output, one value per line.
fn ps(body: &str) -> Vec<String> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; . '{}'; {}",
        guard().display().to_string().replace('\'', "''"),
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
    text.lines().map(|l| l.trim_end().to_string()).collect()
}

const TEST: &str = "kit.tester@example.test";
const REAL: &str = "owner@example.test";
const SNAP: &str = "Agent - test accounts only (11 Dec)";
const REAL_SNAP: &str = "Build 60 - Drime and Google signed in";

/// A record of the test accounts, as the runner passes it: hashes only.
fn record() -> String {
    format!(
        "$rec = [pscustomobject]@{{ accounts = [pscustomobject]@{{ drive = @((Get-AccountHash '{TEST}')); onedrive = @((Get-AccountHash '{TEST}')); drime = @((Get-AccountHash '  Kit.Tester@Example.TEST ')) }}; snapshots = @('{SNAP}') }}; "
    )
}

/// `Get-TrashRefusal`'s answer: "ALLOWED", or the reason it refuses.
fn refusal(args: &str) -> String {
    let out = ps(&format!(
        "{}$r = Get-TrashRefusal {args}; if ($null -eq $r) {{ 'ALLOWED' }} else {{ \"REFUSED: $r\" }}",
        record()
    ));
    out.last().cloned().unwrap_or_default()
}

#[test]
fn the_test_account_on_a_recorded_snapshot_is_allowed() {
    for kind in ["drive", "onedrive", "drime"] {
        let r = refusal(&format!(
            "-Record $rec -Snapshot '{SNAP}' -Type {kind} -Email '{TEST}' -Marked $true -Local $false"
        ));
        assert_eq!(r, "ALLOWED", "{kind}");
    }
}

#[test]
fn another_signed_in_account_is_refused_even_with_the_mark() {
    // The mark file can be in any account (written by hand, or by the kit
    // once in an account that was not a test account): it is not enough.
    for kind in ["drive", "onedrive", "drime"] {
        let r = refusal(&format!(
            "-Record $rec -Snapshot '{SNAP}' -Type {kind} -Email '{REAL}' -Marked $true -Local $false"
        ));
        assert!(
            r.starts_with("REFUSED") && r.contains("not the test account"),
            "{kind}: {r}"
        );
    }
}

#[test]
fn a_snapshot_not_recorded_as_test_accounts_only_is_refused() {
    for snap in [REAL_SNAP, "Clean Windows 11", ""] {
        let r = refusal(&format!(
            "-Record $rec -Snapshot '{snap}' -Type drime -Email '{TEST}' -Marked $true -Local $false"
        ));
        assert!(r.starts_with("REFUSED") && r.contains("snapshot"), "'{snap}': {r}");
    }
}

#[test]
fn no_record_no_mark_no_email_or_an_unknown_service_is_refused() {
    let cases = [
        // No record at all: the kit run by hand, or a runner without one.
        format!("-Record $null -Snapshot '{SNAP}' -Type drive -Email '{TEST}' -Marked $true -Local $false"),
        format!("-Record $rec -Snapshot '{SNAP}' -Type drive -Email '{TEST}' -Marked $false -Local $false"),
        format!("-Record $rec -Snapshot '{SNAP}' -Type drive -Email '' -Marked $true -Local $false"),
        format!("-Record $rec -Snapshot '{SNAP}' -Type dropbox -Email '{TEST}' -Marked $true -Local $false"),
        format!("-Record $rec -Snapshot '{SNAP}' -Type drive -Email '{TEST}' -Marked $true -Local $true"),
    ];
    for c in &cases {
        let r = refusal(c);
        assert!(r.starts_with("REFUSED"), "{c}: {r}");
    }
}

#[test]
fn a_record_file_is_read_and_a_broken_one_counts_as_none() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.json");
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{ not json").unwrap();
    let out = ps(&format!(
        "$h = Get-AccountHash '{TEST}'; \
         [IO.File]::WriteAllText('{g}', (@{{ accounts = @{{ drime = @($h) }}; snapshots = @('{SNAP}') }} | ConvertTo-Json -Depth 4)); \
         $a = Read-TestAccountRecord '{g}'; \
         $r = Get-TrashRefusal -Record $a -Snapshot '{SNAP}' -Type drime -Email '{TEST}' -Marked $true -Local $false; \
         if ($null -eq $r) {{ 'ALLOWED' }} else {{ \"REFUSED: $r\" }}; \
         $b = Read-TestAccountRecord '{b}'; if ($null -eq $b) {{ 'NONE' }} else {{ 'READ' }}; \
         $m = Read-TestAccountRecord '{m}'; if ($null -eq $m) {{ 'NONE' }} else {{ 'READ' }}",
        g = good.display(),
        b = bad.display(),
        m = dir.path().join("missing.json").display(),
    ));
    assert_eq!(out[out.len() - 3..], ["ALLOWED", "NONE", "NONE"], "{out:?}");
    // The record holds no email address, only its hash.
    let text = std::fs::read_to_string(&good).unwrap();
    assert!(!text.contains('@'), "{text}");
}

#[test]
fn each_services_answer_gives_its_email_and_a_display_name_is_not_enough() {
    let out = ps(&format!(
        "Read-AccountEmail drive ('{{\"user\":{{\"displayName\":\"Kit\",\"emailAddress\":\"{TEST}\"}}}}' | ConvertFrom-Json); \
         Read-AccountEmail onedrive ('{{\"owner\":{{\"user\":{{\"displayName\":\"Kit\",\"email\":\"{TEST}\"}}}}}}' | ConvertFrom-Json); \
         Read-AccountEmail onedrive ('{{\"mail\":null,\"userPrincipalName\":\"{TEST}\"}}' | ConvertFrom-Json); \
         Read-AccountEmail drime ('{{\"user\":{{\"email\":\"{TEST}\",\"display_name\":\"Kit\"}}}}' | ConvertFrom-Json); \
         $n = Read-AccountEmail onedrive ('{{\"owner\":{{\"user\":{{\"displayName\":\"Kit Tester\"}}}}}}' | ConvertFrom-Json); if ($null -eq $n) {{ 'NO EMAIL' }} else {{ $n }}"
    ));
    assert_eq!(out[out.len() - 5..], [TEST, TEST, TEST, TEST, "NO EMAIL"], "{out:?}");
}

/// `vm-run.ps1 -RecordTestAccounts`: the first record is made from
/// nothing (it was refused once as "not the one already recorded", 11 Dec:
/// `@($null)` counts one element); a different account is refused.
#[test]
fn the_record_is_made_from_nothing_and_never_changed_to_another_account() {
    let out = ps(&format!(
        "$t = Get-AccountHash '{TEST}'; $o = Get-AccountHash '{REAL}'; \
         $lines = @(\"    ACCOUNT drive $t\", 'noise', \"ACCOUNT drime $t\", \"ACCOUNT onedrive $t\"); \
         $r = Add-TestAccountRecord -Old $null -Lines $lines -Snapshot '{SNAP}'; \
         $r = ($r | ConvertTo-Json -Depth 4 | ConvertFrom-Json); \
         \"$(@($r.accounts.drive).Count) $(@($r.accounts.drime).Count) $(@($r.accounts.onedrive).Count) $(@($r.snapshots).Count)\"; \
         $r2 = Add-TestAccountRecord -Old $r -Lines $lines -Snapshot '{SNAP}'; \
         $r2 = ($r2 | ConvertTo-Json -Depth 4 | ConvertFrom-Json); \
         \"$(@($r2.accounts.drive).Count) $(@($r2.snapshots).Count)\"; \
         $r3 = Add-TestAccountRecord -Old $r -Lines @(\"ACCOUNT drive $t\") -Snapshot 'Agent - another'; \
         \"$(@($r3.snapshots).Count)\"; \
         try {{ [void](Add-TestAccountRecord -Old $r -Lines @(\"ACCOUNT drime $o\") -Snapshot '{SNAP}'); 'CHANGED' }} catch {{ 'REFUSED' }}; \
         try {{ [void](Add-TestAccountRecord -Old $null -Lines @('nothing') -Snapshot '{SNAP}'); 'EMPTY KEPT' }} catch {{ 'REFUSED' }}; \
         try {{ [void](Add-TestAccountRecord -Old $null -Lines $lines -Snapshot ''); 'NO SNAPSHOT KEPT' }} catch {{ 'REFUSED' }}"
    ));
    assert_eq!(
        out[out.len() - 6..],
        ["1 1 1 1", "1 1", "2", "REFUSED", "REFUSED", "REFUSED"],
        "{out:?}"
    );
}
