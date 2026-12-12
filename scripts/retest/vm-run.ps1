<#
.SYNOPSIS
  Runs a retest round in the Hyper-V test machine from this PC, with no
  clicks: restores a snapshot, installs a build, connects the test drives,
  runs the kit on tester's own desktop and brings the reports back
  (DECISIONS.md D-054).

.DESCRIPTION
  Run it on the PC that hosts the machine, in Windows PowerShell 5.1, as a
  member of Hyper-V Administrators (no administrator window is needed):

    powershell -ExecutionPolicy Bypass -File scripts\retest\vm-run.ps1 `
        -Snapshot "<name>" -Installer <path to a setup.exe>

  What it does:
  1. Restores the snapshot and waits until tester's desktop is there. The
     snapshots are taken with tester signed in, so the desktop comes back
     with the snapshot; no password is kept anywhere for that.
  2. Copies the installer and the kit (this folder) into the machine.
  3. On tester's desktop (a scheduled task that runs in the signed-in
     session, with a standard user's rights): installs, connects the test
     drives with the sign-ins the machine already has, runs
     installer-check.ps1, retest.ps1 and desktop-checks.ps1.
  4. Copies report.txt and the logs to target\vm-runs\<time> and prints a
     summary: per drive, how many checks passed, failed and showed
     nothing, and why each failure failed.

  The installer may be a signed one from a Windows release run or one
  built on this PC from a branch; which it is, is read from the file.

  It needs the tester account's credential at
  %USERPROFILE%\.synclone-vm-tester.xml (Export-Clixml). It never prints
  it. Nothing is copied out of the machine's own files (D:\VM).

.PARAMETER Snapshot
  The snapshot to restore first. Left out: the machine is used as it is
  (it must be running, with tester signed in).

.PARAMETER Installer
  The installer to test. Left out: what is installed in the machine is
  tested, and the installer check is skipped.

.PARAMETER Mode
  Folder (default): one-folder drives on _synclone-test for every
  signed-in cloud. WholeCloud: whole-cloud drives, for accounts that carry
  the mark of an account made for testing. Both: WholeCloud, then Folder.

.PARAMETER MarkThrowawayAccounts
  Only when every cloud account signed in inside the machine was made for
  testing: writes the mark (synclone-throwaway-account.txt) at the top of
  each, which is what lets retest.ps1 -WholeCloud run there. Once per
  account; the snapshot taken afterwards does not need it again.

.PARAMETER Only
  Passed to retest.ps1: run only these checks.

.PARAMETER Drives
  Passed to retest.ps1: run only on these drives (names as the kit lists
  them, for example Drime_synclone-test).

.PARAMETER LargeFile
  Passed to retest.ps1: also check 12, a large file there and back.

.PARAMETER SaveSnapshot
  After the run, take a snapshot with this name.

.PARAMETER TestAccountsPath
  The record of the test accounts, kept outside the repository beside the
  tester's credential: per service, the SHA-256 of the test account's
  email address, and the snapshots that hold only test accounts. Passed
  to retest.ps1 with -Snapshot; the kit empties a service's own trash
  only when the snapshot is listed there and the signed-in account is the
  one recorded (test-accounts.ps1, D-064).

.PARAMETER RecordTestAccounts
  Only on a snapshot known to hold nothing but the test accounts: adds the
  snapshot (-Snapshot is needed) and the signed-in accounts' hashes to the
  record. A service that already has a different account recorded is
  refused, and nothing is written.
#>
param(
    [string]$Snapshot,
    [string]$Installer,
    [ValidateSet('Folder', 'WholeCloud', 'Both')][string]$Mode = 'Folder',
    [switch]$MarkThrowawayAccounts,
    [string[]]$Only,
    [string[]]$Drives,
    [switch]$LargeFile,
    [switch]$AlsoUninstall,
    [switch]$SkipInstallerCheck,
    [switch]$SkipRetest,
    [switch]$SkipDesktopChecks,
    [double]$TimeoutScale = 1,
    [string]$SaveSnapshot,
    [string]$VmName = 'Synclone-Test',
    # Keep the machine running after the round (it is shut down by
    # default: the owner's rule of 10 Dec, D-057).
    [switch]$LeaveRunning,
    [string]$CredentialPath = (Join-Path $env:USERPROFILE '.synclone-vm-tester.xml'),
    [string]$TestAccountsPath = (Join-Path $env:USERPROFILE '.synclone-vm-test-accounts.json'),
    [switch]$RecordTestAccounts,
    [string]$OutRoot
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
if (-not $OutRoot) { $OutRoot = Join-Path $repo 'target\vm-runs' }
$stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
$outDir = Join-Path $OutRoot $stamp
[void](New-Item -ItemType Directory -Path $outDir -Force)
$guestDir = 'C:\Users\Public\synclone-agent'
$guestKit = 'C:\Users\Public\synclone-retest-kit'
$guestRun = "$guestDir\run-$stamp"
$script:Transcript = New-Object System.Collections.ArrayList
$script:Steps = New-Object System.Collections.ArrayList

function Say([string]$Text) {
    Write-Host $Text
    [void]$script:Transcript.Add("$((Get-Date).ToString('HH:mm:ss'))  $Text")
}

function Get-Credential-OfTester {
    if (-not (Test-Path -LiteralPath $CredentialPath)) { throw "the tester account's credential is not at $CredentialPath (see scripts/retest/README.md, 'The test machine')" }
    return Import-Clixml -LiteralPath $CredentialPath
}

function New-GuestSession([int]$Seconds = 300) {
    $cred = Get-Credential-OfTester
    $until = (Get-Date).AddSeconds($Seconds); $last = $null
    while ((Get-Date) -lt $until) {
        try { return New-PSSession -VMName $VmName -Credential $cred -ErrorAction Stop } catch { $last = $_; Start-Sleep -Seconds 4 }
    }
    throw "could not open a session in the machine in $Seconds s: $($last.Exception.Message)"
}

# Tester's desktop: an Explorer of tester's in a session that is not the
# services' own. That is what a scheduled task with an interactive sign-in
# runs in.
function Wait-Desktop($Session, [int]$Seconds = 300) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ($true) {
        $n = Invoke-Command -Session $Session -ScriptBlock {
            @(Get-Process explorer -IncludeUserName -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -ne 0 -and $_.UserName -like "*\$env:USERNAME" }).Count
        }
        if ($n -gt 0) { break }
        if ((Get-Date) -gt $until) {
            throw "tester is not signed in on the machine's desktop. The snapshot was probably taken with the machine off or tester signed out: sign in as tester in the machine's window once, take the snapshot again, and use that one (scripts/retest/README.md, 'Refreshing the snapshots')"
        }
        Start-Sleep -Seconds 4
    }
    # A snapshot taken through Hyper-V's enhanced session wakes with that
    # session cut off: its desktop is locked, is not drawn and takes no
    # keys, so Explorer's menus cannot be worked and no picture of the
    # screen can be taken. Windows' own tscon puts the session on the
    # machine's screen, unlocked. No password is involved; it needs the
    # administrator's rights tester has in a session opened from the host.
    # Looked at again for up to 90 s if it could not be put there.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($true) {
    $how = Invoke-Command -Session $Session -ScriptBlock {
        $line = @(quser 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -match "^\s*>?$([regex]::Escape($env:USERNAME))\s" }) | Select-Object -First 1
        if ("$line" -notmatch '\s(\d+)\s+(Active|Disc)') { return "could not read tester's session from: $line" }
        $id = $Matches[1]
        $state = $Matches[2]
        # (Read before the next -match, which replaces $Matches: until 10 Dec
        # this test never held, which went unseen while every snapshot woke
        # with the session cut off.)
        $onScreen = "$line" -match '\sconsole\s'
        if ($onScreen -and $state -eq 'Active' -and -not (Get-Process LogonUI -ErrorAction SilentlyContinue)) { return 'on the screen already' }
        # tscon refuses a session that is on the screen already (7045):
        # cut it off first, then put it back.
        if ($onScreen) { [void](& tsdiscon.exe $id 2>&1 | Out-String); Start-Sleep -Seconds 3 }
        $o = & tscon.exe $id /dest:console 2>&1 | Out-String
        if ($LASTEXITCODE -ne 0) { return "tscon failed ($LASTEXITCODE): $($o.Trim())" }
        Start-Sleep -Seconds 5
        return 'moved to the screen'
    }
    if ($how -like 'on the screen*' -or $how -like 'moved*') { break }
    if ($clock.Elapsed.TotalSeconds -gt 90) { throw "tester's desktop could not be put on the machine's screen: $how" }
    Start-Sleep -Seconds 5
    }
    return $how
}

# Runs a script on tester's desktop and waits for it. Lines it prints are
# shown as they come. Returns its exit code (as text; 'TIMEOUT' when it did
# not end) and all it printed.
function Invoke-OnDesktop {
    param($Session, [string]$Script, [int]$TimeoutSec = 600, [string]$Name = 'job', [switch]$Quiet)
    $id = "$Name-$([Guid]::NewGuid().ToString('N').Substring(0, 8))"
    $r = Invoke-Command -Session $Session -ArgumentList $guestDir, $id, $Script -ScriptBlock {
        param($dir, $id, $body)
        [void](New-Item -ItemType Directory -Force $dir)
        $job = Join-Path $dir "$id.ps1"; $out = Join-Path $dir "$id.out.txt"; $done = Join-Path $dir "$id.done"; $wrap = Join-Path $dir "$id.wrap.ps1"
        $utf8 = New-Object Text.UTF8Encoding $true
        [IO.File]::WriteAllText($job, $body, $utf8)
        [IO.File]::WriteAllText($wrap, "& { & '$job' } *> '$out'; `$c = `$LASTEXITCODE; if (`$null -eq `$c) { `$c = 0 }; [IO.File]::WriteAllText('$done', [string]`$c)", $utf8)
        $act = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File `"$wrap`""
        $who = New-ScheduledTaskPrincipal -UserId "$env:COMPUTERNAME\$env:USERNAME" -LogonType Interactive -RunLevel Limited
        $set = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Hours 8)
        [void](Register-ScheduledTask -TaskName "SyncloneAgent-$id" -Action $act -Principal $who -Settings $set -Force)
        Start-ScheduledTask -TaskName "SyncloneAgent-$id"
        @{ out = $out; done = $done; task = "SyncloneAgent-$id"; files = @($job, $wrap, $done) }
    }
    $until = (Get-Date).AddSeconds($TimeoutSec); $seen = 0; $code = $null; $all = New-Object System.Collections.ArrayList
    $booted = $null
    while ($true) {
        try {
            $p = Invoke-Command -Session $Session -ArgumentList $r.out, $r.done, $seen -ScriptBlock {
                param($o, $d, $seen)
                $code = if (Test-Path $d) { Get-Content $d -Raw } else { $null }
                $lines = @(); if (Test-Path $o) { try { $lines = @(Get-Content $o -ErrorAction Stop | Select-Object -Skip $seen) } catch { } }
                @{ code = $code; lines = $lines; boot = (Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToUniversalTime().ToString('o') }
            }
        } catch {
            # The session can drop while the machine is busy (an installer
            # restarting Explorer, for one); the job goes on regardless.
            Start-Sleep -Seconds 5
            try { Remove-PSSession $Session -ErrorAction SilentlyContinue } catch { }
            $Session = New-GuestSession 120; $script:Session = $Session
            continue
        }
        foreach ($l in @($p.lines)) { [void]$all.Add("$l"); if (-not $Quiet) { Say "    $l" } }
        $seen += @($p.lines).Count
        if ($null -ne $p.code) { $code = "$($p.code)".Trim(); break }
        # The machine restarted under the step (Windows Update did, in the
        # round of 12 Dec): the step and the desktop session are gone, and
        # waiting for its end would wait for hours.
        if ($null -eq $booted) { $booted = $p.boot }
        elseif ($p.boot -ne $booted) { $code = 'RESTARTED'; break }
        if ((Get-Date) -gt $until) { $code = 'TIMEOUT'; break }
        Start-Sleep -Seconds 5
    }
    Invoke-Command -Session $Session -ArgumentList $r.task, $r.files, ($code -eq 'TIMEOUT') -ScriptBlock {
        param($t, $files, $stop)
        if ($stop) { Stop-ScheduledTask -TaskName $t -ErrorAction SilentlyContinue }
        Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue
        foreach ($f in $files) { Remove-Item -LiteralPath $f -Force -ErrorAction SilentlyContinue }
    }
    return [pscustomobject]@{ Exit = $code; Lines = @($all) }
}

function Invoke-Step([string]$Title, [string]$Script, [int]$TimeoutSec, [string]$Name) {
    Say ''
    Say "== $Title"
    $t = Get-Date
    $r = Invoke-OnDesktop -Session $script:Session -Script $Script -TimeoutSec ([int]($TimeoutSec * $TimeoutScale)) -Name $Name
    $how = if ($r.Exit -eq '0') { 'done' } elseif ($r.Exit -eq 'TIMEOUT') { "DID NOT END in $([int]($TimeoutSec * $TimeoutScale)) s" } elseif ($r.Exit -eq 'RESTARTED') { 'STOPPED: the machine restarted during the step' } else { "ended with code $($r.Exit)" }
    Say "== ${Title}: $how ($([int]((Get-Date) - $t).TotalMinutes) min)"
    [void]$script:Steps.Add(@{ Title = $Title; Exit = $r.Exit; How = $how })
    if ($r.Exit -eq 'RESTARTED') {
        $why = Invoke-Command -Session $script:Session -ScriptBlock {
            $e = Get-WinEvent -FilterHashtable @{ LogName = 'System'; Id = 1074 } -MaxEvents 1 -ErrorAction SilentlyContinue
            if ($e) { "$($e.TimeCreated): " + ($e.Message -replace '\s+', ' ') } else { 'no restart reason logged' }
        }
        throw "the machine restarted during '$Title' ($why); nothing after it ran"
    }
    return $r
}

# One report.txt of the kit, as counts per drive and the failures' reasons.
function Read-Report([string]$Path) {
    $rows = @(); $last = $null
    foreach ($l in [IO.File]::ReadAllLines($Path)) {
        if ($l -match '^(PASS|FAIL|INCONCLUSIVE|SKIP|N/A)\s+(\S+)\s+(.*?)\s+(\d+\.\d)s\s+(.*)$') {
            $last = @{ Status = $Matches[1]; Id = $Matches[2]; Drive = $Matches[3].Trim(); Title = $Matches[5]; Reason = '' }
            $rows += $last
        } elseif ($l -match '^(PASS|FAIL)\s+(.*)$' -and $l -notmatch '^(PASS|FAIL)ED') {
            # installer-check.ps1 and desktop-checks.ps1: no drive, no time.
            $last = @{ Status = $Matches[1]; Id = ''; Drive = ''; Title = $Matches[2].Trim(); Reason = '' }
            $rows += $last
        } elseif ($last -and -not $last.Reason -and $l -match '^\s+(WHY: |DID NOT HAPPEN: )?(\S.*)$' -and $last.Status -ne 'PASS') {
            $last.Reason = $Matches[2]
        } elseif ($l -notmatch '^\s') { $last = $null }
    }
    return $rows
}

$failedRun = $false
try {
    Say "Test machine run $stamp (machine '$VmName')"
    $vm = Get-VM -Name $VmName
    if ($Snapshot) {
        $snap = Get-VMSnapshot -VMName $VmName -Name $Snapshot -ErrorAction SilentlyContinue
        if (-not $snap) { throw "the machine has no snapshot named '$Snapshot' (it has: $((Get-VMSnapshot -VMName $VmName | ForEach-Object { "'$($_.Name)'" }) -join ', '))" }
        Say "Restoring the snapshot '$Snapshot'"
        Restore-VMSnapshot -VMName $VmName -Name $Snapshot -Confirm:$false
    } else { Say 'No snapshot named: the machine is used as it is' }
    # Never a round while something is built or tested on this PC (D-057).
    $busy = @(Get-Process -Name cargo, rustc, link, clippy-driver -ErrorAction SilentlyContinue)
    if ($busy.Count) { throw "a build or test run is going on on this PC ($(@($busy | ForEach-Object Name | Select-Object -Unique) -join ', ')); start the round when it has ended" }
    if ((Get-VM -Name $VmName).State -ne 'Running') { Say 'Starting the machine'; Start-VM -Name $VmName }
    $script:Session = New-GuestSession
    $desk = Wait-Desktop $script:Session
    $clock = Invoke-Command -Session $script:Session -ScriptBlock { [DateTime]::UtcNow }
    $off = [int]($clock - [DateTime]::UtcNow).TotalSeconds
    Say "Tester's desktop is ready ($desk). The machine's clock is $([Math]::Abs($off)) s $(if ($off -lt 0) { 'behind' } else { 'ahead of' }) this PC's (time zones aside)."
    if ([Math]::Abs($off) -gt 120) {
        # A restored snapshot wakes with the clock of the day it was taken;
        # sign-ins and secure connections fail on a wrong clock.
        Say 'Waiting for the machine to take the time from this PC'
        $until = (Get-Date).AddSeconds(180)
        do { Start-Sleep -Seconds 5; $off = [int]((Invoke-Command -Session $script:Session -ScriptBlock { [DateTime]::UtcNow }) - [DateTime]::UtcNow).TotalSeconds } while ([Math]::Abs($off) -gt 120 -and (Get-Date) -lt $until)
        if ([Math]::Abs($off) -gt 120) { throw "the machine's clock stays $off s off this PC's; is Time Synchronization on for the machine (Hyper-V settings, Integration Services)?" }
    }
    # After a restore the machine's clock has jumped back to the snapshot's
    # time and forward again, every two minutes, for six minutes (round of
    # 10 Dec, D-063). Nothing starts until it has kept within 60 s of this
    # PC's for 150 s running (at most 10 minutes).
    $steadySince = Get-Date; $jumps = 0; $giveUp = (Get-Date).AddMinutes(10)
    while (((Get-Date) - $steadySince).TotalSeconds -lt 150 -and (Get-Date) -lt $giveUp) {
        Start-Sleep -Seconds 5
        $off = [int]((Invoke-Command -Session $script:Session -ScriptBlock { [DateTime]::UtcNow }) - [DateTime]::UtcNow).TotalSeconds
        if ([Math]::Abs($off) -gt 60) { $jumps++; $steadySince = Get-Date }
    }
    if ($jumps) { Say "The machine's clock was off by more than a minute $jumps time(s) after the restore; it has kept time for $([int]((Get-Date) - $steadySince).TotalSeconds) s now." }
    else { Say "The machine's clock kept time for 150 s." }

    # Windows Update restarted the machine in the middle of the round of
    # 12 Dec, 1.5 hours in (MoUsoCoreWorker, "Service pack (Planned)"),
    # taking the desktop session, Synclone and the kit with it. For the
    # round: updates paused for a day, no automatic restart while tester
    # is signed in, and active hours around now. The session is tester's
    # with administrator rights; the snapshot restored next undoes it.
    $wu = Invoke-Command -Session $script:Session -ScriptBlock {
        $ux = 'HKLM:\SOFTWARE\Microsoft\WindowsUpdate\UX\Settings'
        $au = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU'
        foreach ($k in @($ux, $au)) { if (-not (Test-Path $k)) { [void](New-Item -Path $k -Force) } }
        $from = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ'); $to = [DateTime]::UtcNow.AddDays(1).ToString('yyyy-MM-ddTHH:mm:ssZ')
        foreach ($n in 'PauseUpdatesStartTime', 'PauseFeatureUpdatesStartTime', 'PauseQualityUpdatesStartTime') { Set-ItemProperty -Path $ux -Name $n -Value $from -Type String }
        foreach ($n in 'PauseUpdatesExpiryTime', 'PauseFeatureUpdatesEndTime', 'PauseQualityUpdatesEndTime') { Set-ItemProperty -Path $ux -Name $n -Value $to -Type String }
        $h = (Get-Date).Hour
        Set-ItemProperty -Path $ux -Name ActiveHoursStart -Value (($h + 23) % 24) -Type DWord
        Set-ItemProperty -Path $ux -Name ActiveHoursEnd -Value (($h + 17) % 24) -Type DWord
        Set-ItemProperty -Path $au -Name NoAutoRebootWithLoggedOnUsers -Value 1 -Type DWord
        $pending = Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired'
        @{ to = $to; pending = $pending }
    }
    Say "Windows Update held for the round: paused until $($wu.to), no automatic restart while tester is signed in$(if ($wu.pending) { '; NOTE: a restart for updates was already pending in the snapshot' })."

    # The kit: this folder, as the release workflow packs it.
    $commit = ''
    try { $commit = (& git -C $repo rev-parse --short=12 HEAD 2>$null) } catch { }
    $dirty = ''
    try { if (& git -C $repo status --porcelain -- scripts docs/RETEST_MANUAL.md 2>$null) { $dirty = ', with changes not committed' } } catch { }
    $kitLocal = Join-Path $outDir 'kit'
    [void](New-Item -ItemType Directory -Path $kitLocal -Force)
    Copy-Item -Path (Join-Path $PSScriptRoot '*') -Destination $kitLocal -Recurse
    Copy-Item -LiteralPath (Join-Path $repo 'scripts\installer-gui.ps1') -Destination $kitLocal
    Copy-Item -LiteralPath (Join-Path $repo 'docs\RETEST_MANUAL.md') -Destination (Join-Path $kitLocal 'MANUAL-CHECKS.md')
    [IO.File]::WriteAllText((Join-Path $kitLocal 'VERSION.txt'), "$commit (from this PC's repository$dirty)`n")
    Invoke-Command -Session $script:Session -ArgumentList $guestKit, $guestDir, $guestRun -ScriptBlock {
        param($kit, $dir, $run)
        if (Test-Path -LiteralPath $kit) { Remove-Item -LiteralPath $kit -Recurse -Force }
        foreach ($d in @($kit, $dir, "$dir\in", $run)) { [void](New-Item -ItemType Directory -Force $d) }
    }
    Copy-Item -ToSession $script:Session -Path (Join-Path $kitLocal '*') -Destination $guestKit -Recurse -Force
    Say "Kit copied in: $commit$dirty"

    $guest = "$guestKit\vm-guest.ps1"
    $unsigned = $false
    $guestSetup = $null
    if ($Installer) {
        $Installer = (Resolve-Path -LiteralPath $Installer).Path
        $sig = Get-AuthenticodeSignature -LiteralPath $Installer
        $unsigned = $sig.Status -ne 'Valid'
        # The name the installer check looks for.
        $guestSetup = "$guestDir\in\Synclone-0.1.0-windows-x64-setup.exe"
        Copy-Item -ToSession $script:Session -Path $Installer -Destination $guestSetup -Force
        Say "Installer copied in: $Installer ($(if ($unsigned) { "not signed: $($sig.Status)" } else { "signed by $($sig.SignerCertificate.Subject)" }))"
        $r = Invoke-Step 'Install' "& '$guest' -Step install -Setup '$guestSetup'; exit `$LASTEXITCODE" 600 'install'
        if ($r.Exit -ne '0') { throw 'the install did not end well; nothing else was run' }
    }
    if ($RecordTestAccounts) {
        if (-not $Snapshot) { throw '-RecordTestAccounts needs -Snapshot: the snapshot that holds only the test accounts' }
        $r = Invoke-Step 'Record the test accounts (hashes of their email addresses)' "& '$guest' -Step accounts; exit `$LASTEXITCODE" 300 'accounts'
        if ($r.Exit -ne '0') { throw 'the accounts could not be read; nothing was recorded' }
        . (Join-Path $PSScriptRoot 'test-accounts.ps1')
        $rec = Add-TestAccountRecord -Old (Read-TestAccountRecord $TestAccountsPath) -Lines @($r.Lines) -Snapshot $Snapshot
        [IO.File]::WriteAllText($TestAccountsPath, ($rec | ConvertTo-Json -Depth 4))
        Say "Recorded: the snapshot '$Snapshot' and the accounts of $((@($rec.accounts.Keys)) -join ', ') in $TestAccountsPath"
    }
    $guestRecord = $null
    if (Test-Path -LiteralPath $TestAccountsPath) {
        $guestRecord = "$guestDir\test-accounts.json"
        Copy-Item -ToSession $script:Session -Path $TestAccountsPath -Destination $guestRecord -Force
    }
    if ($MarkThrowawayAccounts) {
        $r = Invoke-Step 'Mark the cloud accounts as made for testing' "& '$guest' -Step mark; exit `$LASTEXITCODE" 600 'mark'
        if ($r.Exit -ne '0') { throw 'the accounts could not be marked; nothing else was run' }
    }

    $modes = if ($Mode -eq 'Both') { @('WholeCloud', 'Folder') } else { @($Mode) }
    $first = $true
    foreach ($m in $modes) {
        $what = if ($m -eq 'WholeCloud') { 'whole-cloud drives' } else { 'one-folder drives on _synclone-test' }
        $r = Invoke-Step "Connect the test drives ($what)" "& '$guest' -Step connect -Mode $m; exit `$LASTEXITCODE" 900 'connect'
        if ($r.Exit -ne '0') { Say '   Not every drive could be connected; the kit runs on those that were.' }

        if ($first -and $guestSetup -and -not $SkipInstallerCheck) {
            $a = "-Setup '$guestSetup' -OutRoot '$guestRun'"
            if ($unsigned) { $a += ' -AllowUnsigned' }
            if ($AlsoUninstall) { $a += ' -AlsoUninstall' }
            [void](Invoke-Step 'Installer check' "& powershell.exe -NoProfile -ExecutionPolicy Bypass -File '$guestKit\installer-check.ps1' $a; exit `$LASTEXITCODE" 1800 'installer-check')
        }
        if (-not $SkipRetest) {
            # Run folders an earlier, interrupted round left in the clouds
            # (with their large files): removed first, through the kit's guards.
            $a = '-CleanUpEarlierRuns'
            if ($m -eq 'WholeCloud') { $a += ' -WholeCloud' }
            if ($guestRecord) { $a += " -TestAccounts '$guestRecord'" }
            if ($guestRecord -and $Snapshot) { $a += " -Snapshot '$($Snapshot -replace "'", "''")'" }
            if ($Drives) { $a += " -Drives $(($Drives | ForEach-Object { "'$($_ -replace "'", "''")'" }) -join ',')" }
            [void](Invoke-Step "Clean up what earlier runs left ($what)" "& powershell.exe -NoProfile -ExecutionPolicy Bypass -File '$guestKit\retest.ps1' $a; exit `$LASTEXITCODE" 3600 "cleanup-$m")
            $a = "-OutRoot '$guestRun' -TimeoutScale $TimeoutScale"
            if ($m -eq 'WholeCloud') { $a += ' -WholeCloud' }
            if ($guestRecord) { $a += " -TestAccounts '$guestRecord'" }
            if ($guestRecord -and $Snapshot) { $a += " -Snapshot '$($Snapshot -replace "'", "''")'" }
            if ($Drives) { $a += " -Drives $(($Drives | ForEach-Object { "'$($_ -replace "'", "''")'" }) -join ',')" }
            if ($Only) { $a += " -Only $(($Only | ForEach-Object { "'$_'" }) -join ',')" }
            if ($LargeFile) { $a += ' -LargeFile' }
            [void](Invoke-Step "Retest kit ($what)" "& powershell.exe -NoProfile -ExecutionPolicy Bypass -File '$guestKit\retest.ps1' $a; exit `$LASTEXITCODE" 14400 "retest-$m")
        }
        if (-not $SkipDesktopChecks -and (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'desktop-checks.ps1'))) {
            $a = "-OutRoot '$guestRun'"
            if ($m -eq 'WholeCloud') { $a += ' -WholeCloud' }
            [void](Invoke-Step "Desktop checks ($what)" "& powershell.exe -NoProfile -ExecutionPolicy Bypass -File '$guestKit\desktop-checks.ps1' $a; exit `$LASTEXITCODE" 3600 "desktop-$m")
        }
        $first = $false
    }
    [void](Invoke-Step 'State at the end' "& '$guest' -Step state" 200 'state')
} catch {
    $failedRun = $true
    Say ''
    Say "STOPPED: $($_.Exception.Message)"
} finally {
    # Whatever was written comes back, also after a stop.
    try {
        if (-not $script:Session -or $script:Session.State -ne 'Opened') { $script:Session = New-GuestSession 60 }
        $there = Invoke-Command -Session $script:Session -ArgumentList $guestRun -ScriptBlock { param($r) if (Test-Path $r) { @(Get-ChildItem -LiteralPath $r -Directory | ForEach-Object Name) } else { @() } }
        foreach ($d in @($there)) { Copy-Item -FromSession $script:Session -Path "$guestRun\$d" -Destination $outDir -Recurse -Force }
    } catch { Say "Could not copy the reports out of the machine: $($_.Exception.Message)" }
    if ($SaveSnapshot -and -not $failedRun) {
        try { Checkpoint-VM -Name $VmName -SnapshotName $SaveSnapshot; Say "Snapshot taken: '$SaveSnapshot'" } catch { Say "Could not take the snapshot: $($_.Exception.Message)" }
    }
    if ($script:Session) { Remove-PSSession $script:Session -ErrorAction SilentlyContinue }
    # The machine runs only for a round: its 8 GB are needed for builds
    # and test runs on this PC (D-057).
    if (-not $LeaveRunning) {
        try { Stop-VM -Name $VmName -Force -ErrorAction Stop; Say 'The machine is shut down.' } catch { Say "Could not shut the machine down: $($_.Exception.Message)" }
    }
}

# The summary: one screen.
$sum = New-Object System.Collections.ArrayList
$script:Counted = $false; $script:Throttled = @()
[void]$sum.Add('')
[void]$sum.Add("SUMMARY  run $stamp, machine '$VmName'$(if ($Snapshot) { ", snapshot '$Snapshot'" })")
$anyFail = $failedRun
$reports = @(Get-ChildItem -LiteralPath $outDir -Recurse -Filter report.txt | Where-Object { $_.FullName -notlike '*\kit\*' } | Sort-Object FullName)
foreach ($rep in $reports) {
    $rows = @(Read-Report $rep.FullName)
    $kind = $rep.Directory.Name -replace '-\d{8}-\d{6}$', '' -replace '^synclone-', ''
    $build = @([IO.File]::ReadAllLines($rep.FullName) | Where-Object { $_ -match '^Build: ' } | Select-Object -First 1)
    [void]$sum.Add('')
    [void]$sum.Add("$kind  ($($rep.Directory.Name))$(if ($build) { "  $($build[0])" })")
    foreach ($g in @($rows | Group-Object { $_.Drive } | Sort-Object Name)) {
        $c = @{ PASS = 0; FAIL = 0; INCONCLUSIVE = 0; SKIP = 0; 'N/A' = 0 }
        foreach ($x in $g.Group) { $c[$x.Status]++ }
        $name = if ($g.Name) { $g.Name } else { '(no drive)' }
        [void]$sum.Add(("  {0,-28} {1,3} passed  {2,3} failed  {3,3} inconclusive  {4,3} skipped  {5,3} not applicable" -f $name, $c.PASS, $c.FAIL, $c.INCONCLUSIVE, $c.SKIP, $c['N/A']))
        foreach ($x in @($g.Group | Where-Object { $_.Status -eq 'FAIL' })) {
            $anyFail = $true
            $t = "$($x.Id) $($x.Title)".Trim()
            [void]$sum.Add("      FAIL $t")
            if ($x.Reason) { [void]$sum.Add("           $(if ($x.Reason.Length -gt 230) { $x.Reason.Substring(0, 230) + '...' } else { $x.Reason })") }
        }
        foreach ($x in @($g.Group | Where-Object { $_.Status -eq 'INCONCLUSIVE' })) { [void]$sum.Add("      inconclusive: $("$($x.Id) $($x.Title)".Trim())") }
        foreach ($x in @($g.Group | Where-Object { $_.Status -eq 'N/A' })) { [void]$sum.Add("      not applicable: $("$($x.Id) $($x.Title)".Trim())$(if ($x.Reason) { ': ' + $(if ($x.Reason.Length -gt 200) { $x.Reason.Substring(0, 200) + '...' } else { $x.Reason }) })") }
    }
    # Requests to each cloud during that part of the round (D-055).
    foreach ($l in @([IO.File]::ReadAllLines($rep.FullName) | Where-Object { $_ -match '^CALLS  ' })) {
        [void]$sum.Add("  $($l -replace '^CALLS  ', 'requests to ')")
        if ($l -match 'told to slow down (\d+), refused (\d+)') {
            $script:Counted = $true
            $kitSlowed = if ($l -match 'the kit told to slow down (\d+)') { [int]$Matches[1] } else { 0 }
            $null = $l -match 'told to slow down (\d+), refused (\d+)'
            if ([int]$Matches[1] -gt 0 -or [int]$Matches[2] -gt 0 -or $kitSlowed -gt 0) { $script:Throttled += @("$($l -replace '^CALLS  ', '') [$($rep.Directory.Name)]") }
        }
    }
}
if ($script:Counted) {
    [void]$sum.Add('')
    if ($script:Throttled.Count) {
        [void]$sum.Add('A SERVICE ASKED FOR A SLOWER PACE OR REFUSED during this round:')
        foreach ($t in $script:Throttled) { [void]$sum.Add("  $t") }
    } else {
        [void]$sum.Add('No service asked Synclone or the kit for a slower pace, or refused, during this round (a pause rclone took by itself inside one request is not counted).')
    }
}
if (-not $reports.Count) { [void]$sum.Add('  No report came back.') }
$bad = @($script:Steps | Where-Object { $_.Exit -ne '0' })
if ($bad.Count) {
    [void]$sum.Add('')
    [void]$sum.Add('Steps that did not end with code 0 (a kit ends with 1 when a check failed):')
    foreach ($b in $bad) { [void]$sum.Add("  $($b.Title): $($b.How)"); if ($b.Exit -eq 'TIMEOUT') { $anyFail = $true } }
}
[void]$sum.Add('')
[void]$sum.Add("RESULT: $(if ($failedRun) { 'THE RUN STOPPED EARLY' } elseif ($anyFail) { 'FAILED' } elseif (-not $reports.Count) { 'NOTHING WAS CHECKED' } else { 'PASSED' }).  Everything is in $outDir")
foreach ($l in $sum) { Say $l }
[IO.File]::WriteAllLines((Join-Path $outDir 'summary.txt'), [string[]]@($sum), (New-Object Text.UTF8Encoding $true))
[IO.File]::WriteAllLines((Join-Path $outDir 'run.txt'), [string[]]@($script:Transcript), (New-Object Text.UTF8Encoding $true))
exit $(if ($anyFail) { 1 } else { 0 })
