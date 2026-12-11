<#
  The guard before the kit deletes anything for good from a cloud
  service's own trash (DECISIONS.md D-064). Dot-sourced by retest.ps1;
  tested by crates/synclone-cli/tests/kit_trash_guard.rs.

  Emptying a service's trash cannot be undone, and rclone's "cleanup"
  empties the whole account's trash, not only the kit's files. The mark
  file at the top of a cloud (synclone-throwaway-account.txt) is not
  enough for that: it is only a file, and real accounts have been signed
  in inside the test machine before. So all of these must hold, or
  nothing is emptied:

  - the account carries the mark;
  - the runner gave a record of the test accounts (vm-run.ps1 passes the
    one kept outside the repository, beside the tester's credential);
  - the machine was restored from a snapshot that record lists as holding
    only test accounts (any other snapshot, or none, is refused: so are
    the snapshots where real accounts were signed in);
  - the service, asked at that moment with the very sign-in the kit is
    about to use, names an email address whose SHA-256 is the one recorded
    for that service.

  The record holds hashes of the email addresses, never the addresses:

    { "accounts":  { "drive": ["<sha256>"], "onedrive": ["<sha256>"], "drime": ["<sha256>"] },
      "snapshots": ["<snapshot name>"] }

  A hash is of the address trimmed and in lower case (Get-AccountHash).
#>

function Get-AccountHash([string]$Name) {
    $bytes = [Text.Encoding]::UTF8.GetBytes("$Name".Trim().ToLowerInvariant())
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return (-join @($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('x2') })) } finally { $sha.Dispose() }
}

# The email address a service names for the signed-in account, read as
# Synclone reads it (crates/synclone-rclone/src/account.rs). Only an email
# address counts: a display name does not tell two accounts apart.
function Read-AccountEmail([string]$Type, $Answer) {
    if ($null -eq $Answer) { return $null }
    $email = { param($s) $t = "$s".Trim(); if ($t -match '^[^@\s]+@[^@\s]+$') { $t } }
    switch ($Type) {
        'drive' { if ($Answer.user) { return (& $email $Answer.user.emailAddress) } }
        'onedrive' {
            if ($Answer.owner -and $Answer.owner.user) { return (& $email $Answer.owner.user.email) }
            foreach ($f in @('mail', 'userPrincipalName')) { $e = & $email $Answer.$f; if ($e) { return $e } }
        }
        'drime' {
            $u = if ($Answer.user) { $Answer.user } else { $Answer }
            return (& $email $u.email)
        }
    }
    return $null
}

# Where each service is asked, read-only, as Synclone asks it.
function Get-AccountUrls([string]$Type, [string]$DriveId) {
    switch ($Type) {
        'drive' { return @('https://www.googleapis.com/drive/v3/about?fields=user(displayName,emailAddress)') }
        'onedrive' {
            $own = if ($DriveId) { "https://graph.microsoft.com/v1.0/drives/$DriveId`?`$select=owner" } else { 'https://graph.microsoft.com/v1.0/me/drive?$select=owner' }
            return @($own, 'https://graph.microsoft.com/v1.0/me?$select=mail,userPrincipalName,displayName')
        }
        'drime' { return @('https://app.drime.cloud/api/v1/cli/loggedUser') }
    }
    return @()
}

# The email address of the account a sign-in is for, asked of the service
# now, with that sign-in's own token: the one any emptying would use.
# $Rclone runs rclone: param([string[]]$A), returns @{ Code; Out }. The
# token is used for these requests only; it is never printed or kept.
# $null when the service does not name an email address.
function Get-SignInEmail([string]$Remote, [string]$Type, [scriptblock]$Rclone) {
    # Using the sign-in first renews an OAuth token near its end.
    [void](& $Rclone -A @('lsf', '--max-depth', '1', '--dirs-only', "${Remote}:"))
    $dump = & $Rclone -A @('config', 'dump')
    if ($dump.Code -ne 0) { return $null }
    $text = @($dump.Out) -join "`n"
    $a = $text.IndexOf('{'); $b = $text.LastIndexOf('}')
    if ($a -lt 0 -or $b -le $a) { return $null }
    try { $entry = ($text.Substring($a, $b - $a + 1) | ConvertFrom-Json).$Remote } catch { return $null } finally { $text = $null }
    if ($null -eq $entry -or "$($entry.type)" -ne $Type) { return $null }
    $tok = "$($entry.access_token)"
    if (-not $tok -and $entry.token) { try { $tok = "$(("$($entry.token)" | ConvertFrom-Json).access_token)" } catch { } }
    if (-not $tok) { return $null }
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    foreach ($u in @(Get-AccountUrls $Type "$($entry.drive_id)")) {
        try {
            $answer = Invoke-RestMethod -Headers @{ Authorization = "Bearer $tok"; Accept = 'application/json' } -Method Get -Uri $u -TimeoutSec 30
            $e = Read-AccountEmail $Type $answer
            if ($e) { return $e }
        } catch { }
    }
    return $null
}

# The record, or $null when there is none or it cannot be read: no record
# means nothing is emptied.
function Read-TestAccountRecord([string]$Path) {
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return $null }
    try {
        $r = [IO.File]::ReadAllText($Path) | ConvertFrom-Json
        if ($null -eq $r -or $null -eq $r.accounts) { return $null }
        return $r
    } catch { return $null }
}

# $null when the service's trash may be emptied for this drive; otherwise
# the reason it may not, for the report.
function Get-TrashRefusal {
    param($Record, [string]$Snapshot, [string]$Type, [string]$Email, [bool]$Marked, [bool]$Local)
    if ($Local) { return 'a run with -Local has no service trash' }
    if (-not $Marked) { return 'the account is not marked as made for testing' }
    if ($null -eq $Record) { return 'no record of the test accounts was given (vm-run.ps1 passes it)' }
    if (-not "$Snapshot".Trim()) { return 'the machine was not restored from a snapshot recorded as holding only test accounts' }
    $snaps = @(@($Record.snapshots) | ForEach-Object { "$_" })
    if ($snaps -notcontains "$Snapshot") { return "the snapshot '$Snapshot' is not recorded as holding only test accounts" }
    $want = @(@($Record.accounts.$Type) | Where-Object { "$_".Trim() } | ForEach-Object { "$_".Trim().ToLowerInvariant() })
    if (-not $want.Count) { return "no test account is recorded for the service '$Type'" }
    if (-not "$Email".Trim()) { return 'the service did not name the signed-in account by an email address' }
    if ($want -notcontains (Get-AccountHash $Email)) { return 'the signed-in account is not the test account recorded for this service' }
    return $null
}

# The record with the accounts the guest named (lines "ACCOUNT <service>
# <sha256>", from vm-guest.ps1 -Step accounts) and the snapshot added.
# Throws, and so nothing is written, when a service already has a different
# account recorded: a record is only ever added to, never changed.
function Add-TestAccountRecord($Old, [string[]]$Lines, [string]$Snapshot) {
    if (-not "$Snapshot".Trim()) { throw 'a snapshot is needed: the one that holds only the test accounts' }
    $rec = @{ accounts = @{}; snapshots = @() }
    if ($null -ne $Old) {
        foreach ($p in @($Old.accounts.PSObject.Properties)) { $rec.accounts[$p.Name] = @(@($p.Value) | Where-Object { "$_".Trim() }) }
        $rec.snapshots = @(@($Old.snapshots) | Where-Object { "$_".Trim() })
    }
    $seen = 0
    foreach ($l in @($Lines)) {
        if ("$l".Trim() -notmatch '^ACCOUNT (\S+) ([0-9a-f]{64})$') { continue }
        $kind = $Matches[1]; $hash = $Matches[2]; $seen++
        # Only real entries count: @($null) has one element.
        $have = @(@($rec.accounts[$kind]) | Where-Object { "$_".Trim() })
        if ($have.Count -and $have -notcontains $hash) { throw "the $kind account signed in here is not the one already recorded; nothing was recorded" }
        $rec.accounts[$kind] = @(@($have) + $hash | Select-Object -Unique)
    }
    if (-not $seen) { throw 'no service named an account by an email address; nothing was recorded' }
    if ($rec.snapshots -notcontains $Snapshot) { $rec.snapshots += $Snapshot }
    return $rec
}
