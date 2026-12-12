<#
.SYNOPSIS
  Synclone's retest kit: does the file work of a retest round in the test
  drives, checks the results itself and writes one report (DECISIONS.md
  D-049).

.DESCRIPTION
  Run it in the test account, as a standard user, in Windows PowerShell 5.1,
  with Synclone installed and running and the test drives connected by hand
  (each on a cloud folder named _synclone-test):

    powershell -ExecutionPolicy Bypass -File retest.ps1

  What it does, and only this:
  - ordinary file operations inside a per-run subfolder (_retest-<time>) of
    each test drive's folder, and the attributes Explorer's "Always keep on
    this device" and "Free up space" set;
  - reads Synclone's state through the service's own interface (the one the
    tray and the windows use), and takes only actions a person can take
    from the tray: Refresh, Pause, Resume, Disconnect, connect again, the
    Trash's Restore selected and Delete selected, marking a conflict done,
    and renaming a test drive's folder in the Synclone folder (and back);
  - lists and changes the cloud side with the rclone that Synclone ships,
    using the account's existing sign-ins, only inside that subfolder. It
    never reads, prints or copies the sign-ins themselves.

  It never empties the whole Trash and needs no administrator rights. A
  failed check does not stop the run. Output: a folder
  C:\Users\Public\synclone-retest-<time>\ with report.txt (paste it into a
  chat) and logs.zip (logs and database copies, taken before any cleanup).
  Exit code 0 only if no check failed. A check that ran without a fault
  while the thing it is about did not happen (an upload that was over
  before the file could be renamed, Drime not moving a file's time) is
  reported INCONCLUSIVE and counted on its own, never as passed.

.PARAMETER Drives
  Names of the drives to test. Default: every connected drive whose cloud
  folder is _synclone-test.

.PARAMETER WholeCloud
  Run on drives that hold a whole cloud, for accounts made only for
  testing. A drive is accepted only when the top folder of its cloud holds
  a file named synclone-throwaway-account.txt: the mark that everything in
  that account may be created, changed and deleted. The kit still works
  inside its own _retest-<time> folder (at the top of the cloud), but
  disconnecting, connecting and renaming the drive are about the whole
  cloud. Without this switch, and for every drive without the mark, only
  drives on a folder named _synclone-test are accepted, as before.

.PARAMETER LargeFile
  Also check 12: a large file there and back (sizes per service: Drime and
  Google Drive 4097 MB, OneDrive 1024 MB, -Local 64 MB), with free space
  looked at first, progress, File Explorer's copy dialog, and the hash.

.PARAMETER LargeFileMB
  Check 12 with this size for every drive instead.

.PARAMETER KeepRunFolder
  Leave the run's subfolders (here and in the cloud) for inspection.

.PARAMETER Local
  Prove the kit itself: start a developer build of Synclone's service on
  two drives backed by rclone's local backend, in a folder of its own, and
  run the same checks there. No cloud account, no real Synclone folder and
  no real rclone settings are used. Needs -ServiceExe.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File retest.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File retest.ps1 -Drives Drime_synclone-test -LargeFile
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\retest\retest.ps1 -Local -ServiceExe target\debug\synclonectl.exe
#>
[CmdletBinding()]
param(
    [string[]]$Drives,
    [int]$LargeFileMB = 0,
    [switch]$LargeFile,
    [switch]$KeepRunFolder,
    # Make (or remove) the folder _retest-manual in each test drive, with the
    # files the manual checks start from, each showing the icon its step needs.
    [switch]$PrepareManual,
    [switch]$RemoveManual,
    # Remove the run folders an earlier run left behind (it was stopped
    # before its cleanup: the machine restarted under it), as that run's
    # own cleanup would have, through the same guards. No checks are run.
    [switch]$CleanUpEarlierRuns,
    # How long the Drime check waits after its rename before it looks.
    [int]$DrimeWaitMinutes = 4,
    # Where the report folder is made.
    [string]$OutRoot,
    # Every timeout is multiplied by this (a slow connection: 2).
    [double]$TimeoutScale = 1,
    [switch]$Local,
    # -Local: a developer build of the service (synclonectl.exe or Synclone.exe).
    [string]$ServiceExe,
    # -Local: the rclone to use (default: the repository's pinned copy).
    [string]$Rclone,
    # -Local: where the test drives live (default: target\tmp of the repository).
    [string]$LocalBase,
    # -Local, CI only: -ServiceExe is an installed Synclone.exe (a build
    # for users). Its own data folder and Explorer entry are used.
    [switch]$InstalledCopy,
    # Run only these checks (1 to 8), for working on the kit; the cleanup
    # and the final status check always run.
    [string[]]$Only,
    # Whole-cloud drives of accounts marked as made for testing.
    [switch]$WholeCloud,
    # A pause before each check, and the least time between two of the
    # kit's own questions to one cloud: a round should not look like an
    # attack to the service (D-055). Not used with -Local.
    [int]$PauseBetweenChecksSec = 3,
    [int]$CloudQuestionEveryMs = 2000,
    # The record of the test accounts and the snapshot the test machine
    # was restored from (vm-run.ps1 passes both). Without them, or when
    # they do not match the signed-in account, no service's own trash is
    # ever emptied (test-accounts.ps1, D-064).
    [string]$TestAccounts,
    [string]$Snapshot
)

$ErrorActionPreference = 'Stop'
# Time for deadlines and durations: a start time plus a stopwatch, which a
# change of the machine's clock cannot move (after a snapshot was restored
# the test machine's clock jumped between two times 21 hours apart, and a
# wait computed from Get-Date slept for the difference; round of 10 Dec,
# D-063). Times written for people stay on the clock.
if (-not (Get-Command Get-Now -ErrorAction SilentlyContinue)) {
    $script:NowBase = [DateTime]::Now
    $script:NowClock = [Diagnostics.Stopwatch]::StartNew()
    function Get-Now { return $script:NowBase + $script:NowClock.Elapsed }
}
# Which kit this is: the commit it was packed from, when it came from a
# build (VERSION.txt beside it); otherwise it is run from the repository.
$script:KitVersion = 'from the repository'
$versionFile = Join-Path $PSScriptRoot 'VERSION.txt'
if (Test-Path -LiteralPath $versionFile) { $script:KitVersion = (Get-Content -LiteralPath $versionFile -TotalCount 1).Trim() }
# At the top of a cloud, this file says the account was made for testing.
$script:ThrowawayMark = 'synclone-throwaway-account.txt'
$script:Stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
$script:RunName = if ($PrepareManual -or $RemoveManual) { '_retest-manual' } else { "_retest-$($script:Stamp)" }
# The name of a run's folder: what -CleanUpEarlierRuns may remove, and only that.
$script:RunNamePattern = '^_retest-\d{8}-\d{6}$'
$script:Started = Get-Now
$script:Results = New-Object System.Collections.ArrayList
$script:StatusLog = New-Object System.Collections.ArrayList
$script:LastStatusAt = [datetime]::MinValue
$script:Paused = @{}
$script:Disconnected = @{}
$script:Renamed = @{}
$script:Notes = New-Object System.Collections.ArrayList
# Drives check 12 wrote its large file on, passed or failed: the cleanup
# empties their service's trash of it (through the guard).
$script:LargeWritten = New-Object System.Collections.ArrayList
$script:Scale = [Math]::Max(0.2, $TimeoutScale)
# Split here too: through powershell -File (the runner, Bash) the list
# arrives as one text, '11,12,9', and nothing matched it (10 Dec).
$script:Only = @(@($Only) | ForEach-Object { "$_" -split '[,\s]+' } | Where-Object { $_ })
if (-not $script:Only.Count) { $script:Only = $null }
$script:LocalMode = [bool]$Local
$script:RcloneConfigArgs = @()
$script:LocalService = $null
. (Join-Path $PSScriptRoot 'test-accounts.ps1')
$script:TestAccountRecord = Read-TestAccountRecord $TestAccounts

# The service's calls this kit makes: reading, and what the tray and its
# windows let a person do. Nothing else is ever sent.
$script:AllowedMethods = @(
    'status', 'drive.list', 'settings.get', 'activity', 'ops', 'attention', 'trash.list', 'conflicts.list',
    'sync', 'drive.pause', 'drive.resume', 'drive.remove', 'drive.connect', 'trash.restore', 'trash.empty',
    'conflicts.resolve', 'cloud.calls', 'drive.remove_preview', 'drive.remove_for_good', 'drive.emptied_ok', 'transfers'
)

function Say([string]$text) {
    Write-Host ("[{0}] {1}" -f (Get-Date).ToString('HH:mm:ss'), $text)
}

# ---------------------------------------------------------------------
# The service's interface: JSON-RPC, one object per line, on its pipe.

function Invoke-Rpc {
    param([string]$Method, $Params = @{}, [int]$TimeoutSec = 180, [switch]$Setup)
    if (-not $Setup) {
        if ($script:AllowedMethods -notcontains $Method) { throw "the kit does not call '$Method'" }
        if ($Method -eq 'trash.empty') {
            # Never the whole Trash: only entries of this run, by ID.
            $ids = @($Params['ids'])
            if ($ids.Count -eq 0) { throw 'the kit never empties the whole Trash' }
            $own = @(Get-OwnTrash | ForEach-Object { [int64]$_.id })
            foreach ($i in $ids) { if ($own -notcontains [int64]$i) { throw "Trash entry $i is not this run's" } }
        }
        if ($Method -eq 'drive.connect' -and -not $Params.ContainsKey('drive_id')) {
            # Or adds back a drive check 11 removed, exactly as it was.
            $back = @($script:Removed | Where-Object { $_.Remote -eq $Params['remote'] -and $_.Root -eq $Params['root_path'] -and $_.Name -eq $Params['name'] })
            if (-not $back.Count) { throw 'the kit only connects a drive again' }
        }
        if ($Method -eq 'drive.remove_for_good') {
            # Only a drive of this run on a folder named _synclone-test, and
            # never one with files not uploaded.
            $d = @($script:AllDrives | Where-Object { $_.Id -eq $Params['drive_id'] })
            if (-not $d.Count) { throw 'the kit removes only a drive of this run' }
            if (-not $script:LocalMode -and -not (@($d[0].CloudFolder -split '/') -contains '_synclone-test')) { throw 'the kit removes only a drive on a folder named _synclone-test' }
            if ($Params['keep_unsynced']) { throw 'the kit never removes a drive with files not uploaded' }
        }
        if ($Method -eq 'drive.remove' -and ($Params['forget'] -or $Params['sign_out'])) { throw 'the kit never forgets a drive or signs out' }
    }
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', $script:PipeName, [System.IO.Pipes.PipeDirection]::InOut)
    try {
        try { $pipe.Connect(5000) } catch { throw "Synclone's service does not answer (is Synclone running?)" }
        $req = @{ jsonrpc = '2.0'; id = 1; method = $Method; params = $Params } | ConvertTo-Json -Compress -Depth 8
        $bytes = [Text.Encoding]::UTF8.GetBytes($req + "`n")
        $pipe.Write($bytes, 0, $bytes.Length)
        $pipe.Flush()
        $reader = New-Object System.IO.StreamReader($pipe, (New-Object System.Text.UTF8Encoding($false)))
        $until = (Get-Now).AddSeconds($TimeoutSec * $script:Scale)
        while ($true) {
            $task = $reader.ReadLineAsync()
            $left = [int][Math]::Max(1, ($until - (Get-Now)).TotalMilliseconds)
            if (-not $task.Wait($left)) { throw "Synclone's service did not answer '$Method' in $([int]($TimeoutSec * $script:Scale)) s" }
            $line = $task.Result
            if ($null -eq $line) { throw "Synclone's service closed the connection during '$Method'" }
            $msg = $line | ConvertFrom-Json
            if ($msg.method -eq 'event') { continue }
            if ($msg.error) { throw "${Method}: $($msg.error.message)" }
            return $msg.result
        }
    } finally {
        $pipe.Dispose()
    }
}

function Get-Status { Invoke-Rpc 'status' }

# The tray's headline, sampled while the kit waits: a check can ask later
# whether it ever said "Attention needed".
function Watch-Status {
    if (((Get-Now) - $script:LastStatusAt).TotalSeconds -lt 2) { return }
    $script:LastStatusAt = Get-Now
    try {
        $s = Get-Status
        $key = "$($s.state)|$($s.failed)|$($s.conflicts)|$($s.unsyncable)|$($s.drives_needing_attention)"
        $last = if ($script:StatusLog.Count) { $script:StatusLog[$script:StatusLog.Count - 1] } else { $null }
        if (-not $last -or $last.Key -ne $key) {
            [void]$script:StatusLog.Add(@{ At = Get-Now; Key = $key; State = "$($s.state)"; Failed = [int]$s.failed; Conflicts = [int]$s.conflicts; Unsyncable = [int]$s.unsyncable; Held = [int]$s.drives_needing_attention })
        }
    } catch { }
}

# Poll until the condition holds; never a fixed sleep.
function Wait-Until {
    param([scriptblock]$__Cond, [int]$TimeoutSec = 90, [string]$What = 'a condition', [scriptblock]$Detail, [int]$EveryMs = 500)
    $__secs = [int]($TimeoutSec * $script:Scale)
    $__deadline = (Get-Now).AddSeconds($__secs)
    while ($true) {
        $__v = & $__Cond
        if ($__v) { return }
        if ((Get-Now) -gt $__deadline) {
            $__more = ''
            if ($Detail) { try { $__more = ' (' + ((& $Detail) -join '; ') + ')' } catch { } }
            throw "timed out after $__secs s waiting for: $What$__more"
        }
        Watch-Status
        Start-Sleep -Milliseconds $EveryMs
    }
}

# "Nothing happens" can only be shown by letting time pass: wait until
# $Seconds have gone by since $Since (less if they already have).
function Wait-Quiet([datetime]$Since, [int]$Seconds) {
    while (((Get-Now) - $Since).TotalSeconds -lt $Seconds) {
        Watch-Status
        Start-Sleep -Milliseconds 500
    }
}

function Assert([bool]$Ok, [string]$Message) { if (-not $Ok) { throw $Message } }

# A check's own "throw" is its reason as written; anything else is a fault
# in the kit or the system, and says where.
function Get-ErrorText($Err) {
    $m = "$($Err.Exception.Message)"
    $own = ($Err.Exception -is [System.Management.Automation.RuntimeException]) -and $Err.Exception.WasThrownFromThrowStatement
    if (-not $own -and $Err.InvocationInfo) { $m += " (kit line $($Err.InvocationInfo.ScriptLineNumber))" }
    return $m
}

# ---------------------------------------------------------------------
# Paths. Everything the kit touches is addressed relative to the run's own
# subfolder, here and in the cloud; nothing outside it can be named.

function Test-RunRel([string]$Rel) {
    if ($null -eq $Rel) { throw 'no path' }
    $parts = @($Rel -split '[\\/]' | Where-Object { $_ -ne '' })
    if ($Rel -match '^[\\/]' -or $Rel -match ':' -or ($parts -contains '..') -or ($parts -contains '.')) {
        throw "the kit refuses the path '$Rel': it must stay inside the run's own folder"
    }
    return ($parts -join '/')
}

# A local path inside the drive's run folder.
function Get-LocalPath($D, [string]$Rel) {
    $r = Test-RunRel $Rel
    if ($r -eq '') { return $D.RunLocal }
    return (Join-Path $D.RunLocal ($r -replace '/', '\'))
}

# The same file as Synclone names it: relative to the drive.
function Get-DrivePath([string]$Rel) {
    $r = Test-RunRel $Rel
    if ($r -eq '') { return $script:RunName }
    return "$($script:RunName)/$r"
}

# The same file for rclone: inside the run folder of the drive's cloud folder.
function Get-CloudPath($D, [string]$Rel) {
    $r = Test-RunRel $Rel
    $base = "$($D.Remote):"
    if ($D.CloudFolder) { $base += "$($D.CloudFolder)/" }
    $p = $base + $script:RunName
    if ($r -ne '') { $p += "/$r" }
    return $p
}

function Test-InRunLocal([string]$Path) {
    foreach ($d in $script:AllDrives) {
        $root = $d.RunLocal.TrimEnd('\') + '\'
        if (($Path.TrimEnd('\') + '\').StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { return $true }
    }
    return $false
}

# ---------------------------------------------------------------------
# Programs (rclone, attrib): started without a shell, output captured.

function Join-Arguments([string[]]$List) {
    $out = foreach ($a in $List) {
        if ($a -match '^[A-Za-z0-9_\-\.:/\\=,+@]+$') { $a }
        else { '"' + (($a -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"' }
    }
    return ($out -join ' ')
}

function Start-Tool([string]$Exe, [string[]]$Arguments, [int]$TimeoutSec = 300) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = Join-Arguments $Arguments
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [Text.Encoding]::UTF8
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo = $psi
    [void]$p.Start()
    $out = $p.StandardOutput.ReadToEndAsync()
    $err = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit([int]($TimeoutSec * 1000 * $script:Scale))) {
        try { $p.Kill() } catch { }
        throw "$(Split-Path $Exe -Leaf) did not finish in $([int]($TimeoutSec * $script:Scale)) s"
    }
    $p.WaitForExit()
    return @{ Code = $p.ExitCode; Out = $out.Result; Err = (Protect-Text $err.Result) }
}

# Whatever a tool printed goes through this before it is kept: nothing that
# looks like a sign-in is ever written down.
function Protect-Text([string]$Text) {
    if (-not $Text) { return '' }
    $t = $Text -replace '(?i)("?(access_token|refresh_token|token|password|pass|client_secret|bearer)"?\s*[:=]\s*)("[^"]*"|\{[^}]*\}|\S+)', '$1<hidden>'
    $t = $t -replace '(?i)(Authorization:\s*)(\S+\s+)?\S+', '$1<hidden>'
    return $t.Trim()
}

function Invoke-Rclone([string[]]$Arguments, [int]$TimeoutSec = 300) {
    $all = @($script:RcloneConfigArgs) + $Arguments + @('--retries', '2', '--low-level-retries', '3', '--contimeout', '20s')
    # The cloud sign-ins this command names ("name:" or "name:folder"):
    # counted for the report, and spaced, so that a wait which asks the
    # cloud again and again does not ask it twice a second.
    $names = @($Arguments | ForEach-Object { if ("$_" -match '^([A-Za-z0-9][A-Za-z0-9 _\-]+):') { $Matches[1] } } | Select-Object -Unique)
    if (-not $script:KitCalls) { $script:KitCalls = @{}; $script:KitLast = @{} }
    foreach ($n in $names) {
        if (-not $script:LocalMode -and $script:KitLast[$n]) {
            $wait = $CloudQuestionEveryMs - ((Get-Now) - $script:KitLast[$n]).TotalMilliseconds
            # Never longer than the spacing itself, whatever the clock did.
            if ($wait -gt 0) { Start-Sleep -Milliseconds ([int][Math]::Min($wait, $CloudQuestionEveryMs)) }
        }
    }
    if (-not $script:KitSlowed) { $script:KitSlowed = @{} }
    # Told to slow down ("429 Too Many Requests", Drime in round
    # 20261209-232213): counted, and asked again after a pause, three
    # times at most. The cloud's answer is not a fault of what is checked.
    $waits = @(15, 30, 60)
    for ($try = 0; ; $try++) {
        foreach ($n in $names) { $script:KitCalls[$n] = 1 + [int]$script:KitCalls[$n]; $script:KitLast[$n] = Get-Now }
        $r = Start-Tool $script:RcloneExe $all $TimeoutSec
        $slowed = $r.Code -ne 0 -and "$($r.Err)" -match '429|Too Many Requests|rateLimitExceeded|userRateLimitExceeded|activityLimitReached'
        if (-not $slowed) { return $r }
        foreach ($n in $names) { $script:KitSlowed[$n] = 1 + [int]$script:KitSlowed[$n] }
        if ($try -ge $waits.Count -or $script:LocalMode) { return $r }
        Say "  $($names -join ', ') asked the kit to slow down; asking again in $($waits[$try]) s"
        Start-Sleep -Seconds $waits[$try]
    }
}

# Requests to each cloud sign-in: Synclone's own (asked of the service,
# which counts them since it started) and the kit's rclone commands.
function Get-ServiceCalls {
    try { return (Invoke-Rpc 'cloud.calls' @{} 30) } catch { return $null }
}

function Get-CallLines {
    $out = @()
    $now = Get-ServiceCalls
    $names = @($script:AllDrives | ForEach-Object { $_.Remote } | Select-Object -Unique)
    foreach ($n in $names) {
        $kit = [int]$script:KitCalls[$n]
        $kind = "$((@($script:AllDrives | Where-Object { $_.Remote -eq $n }) | Select-Object -First 1).Type)"
        if ($now -and $now.$n) {
            $b = if ($script:CallsBefore -and $script:CallsBefore.$n) { $script:CallsBefore.$n } else { @{ calls = 0; told_to_slow_down = 0; refused = 0 } }
            # The service started again during the run: its count began anew.
            $again = [int64]$now.$n.calls -lt [int64]$b.calls
            if ($again) { $b = @{ calls = 0; told_to_slow_down = 0; refused = 0 } }
            $out += "CALLS  $n ($kind): Synclone $([int64]$now.$n.calls - [int64]$b.calls), the kit $kit, told to slow down $([int64]$now.$n.told_to_slow_down - [int64]$b.told_to_slow_down), refused $([int64]$now.$n.refused - [int64]$b.refused), the kit told to slow down $([int]$script:KitSlowed[$n])$(if ($again) { ' (the service started again during the run; counted from then)' })"
        } else {
            $out += "CALLS  $n ($kind): Synclone not counted (a build before the count), the kit $kit, the kit told to slow down $([int]$script:KitSlowed[$n])"
        }
    }
    return $out
}

function Get-LastLine([string]$Text) {
    $l = @($Text -split "`r?`n" | Where-Object { $_.Trim() })
    if ($l.Count) { return $l[$l.Count - 1].Trim() }
    return ''
}

# Files in the cloud under a folder of the run: name (with / inside) to size.
function Get-CloudFiles($D, [string]$Rel = '') {
    $r = Invoke-Rclone @('lsjson', '-R', '--files-only', '--no-mimetype', (Get-CloudPath $D $Rel))
    $map = @{}
    if ($r.Code -eq 3) { return $map }     # no such folder
    if ($r.Code -ne 0) { throw "could not list the cloud folder of $($D.Name): $(Get-LastLine $r.Err)" }
    # Windows PowerShell 5.1 hands a JSON list on as one object when it is
    # piped on; a variable in between makes it a list again.
    $list = $r.Out | ConvertFrom-Json
    foreach ($f in @($list)) {
        if ($f -and $f.Path) { $map["$($f.Path)"] = [int64]$f.Size }
    }
    return $map
}

function Show-Cloud($D, [string]$Rel = '') {
    $m = Get-CloudFiles $D $Rel
    if ($m.Count -eq 0) { return 'the cloud folder is empty' }
    return 'in the cloud: ' + ((@($m.Keys | Sort-Object) | ForEach-Object { "$_ ($($m[$_]))" }) -join ', ')
}

function Get-TempFile {
    $dir = Join-Path $script:OutDir 'tmp'
    if (-not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Path $dir) }
    return (Join-Path $dir ([Guid]::NewGuid().ToString('N')))
}

# Put content at a path in the cloud, as an edit on the service's side.
function Set-CloudFile($D, [string]$Rel, [byte[]]$Bytes) {
    $tmp = Get-TempFile
    [IO.File]::WriteAllBytes($tmp, $Bytes)
    try {
        # --ignore-times: a service without times or hashes would otherwise
        # take a same-size file for unchanged and send nothing.
        $r = Invoke-Rclone @('copyto', '--ignore-times', $tmp, (Get-CloudPath $D $Rel))
        if ($r.Code -ne 0) { throw "could not change $Rel in the cloud of $($D.Name): $(Get-LastLine $r.Err)" }
    } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}

function Get-CloudSha($D, [string]$Rel) {
    $tmp = Get-TempFile
    try {
        $r = Invoke-Rclone @('copyto', '--ignore-times', (Get-CloudPath $D $Rel), $tmp)
        if ($r.Code -ne 0) { throw "could not read $Rel from the cloud of $($D.Name): $(Get-LastLine $r.Err)" }
        if (-not (Test-Path -LiteralPath $tmp)) { return (Get-Sha (New-Object byte[] 0)) }
        return (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash
    } finally { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
}

function Remove-CloudFile($D, [string]$Rel) {
    if ((Test-RunRel $Rel) -eq '') { throw 'not a file' }
    $r = Invoke-Rclone @('deletefile', (Get-CloudPath $D $Rel))
    if ($r.Code -ne 0) { throw "could not delete $Rel in the cloud of $($D.Name): $(Get-LastLine $r.Err)" }
}

# ---------------------------------------------------------------------
# Files, as a person's programs make them.

function Get-Sha([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { return (([BitConverter]::ToString($sha.ComputeHash($Bytes))) -replace '-', '') } finally { $sha.Dispose() }
}

function New-Bytes([int]$Count, [int]$Seed) {
    $b = New-Object byte[] $Count
    (New-Object System.Random($Seed)).NextBytes($b)
    return , $b
}

function Text([string]$s) { return , [Text.Encoding]::UTF8.GetBytes($s) }

function New-RunFolder($D, [string]$Rel) {
    $p = Get-LocalPath $D $Rel
    if (-not (Test-Path -LiteralPath $p)) { [void](New-Item -ItemType Directory -Path $p -Force) }
}

function Write-RunFile($D, [string]$Rel, [byte[]]$Bytes) {
    $p = Get-LocalPath $D $Rel
    $dir = Split-Path $p -Parent
    if (-not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Path $dir -Force) }
    [IO.File]::WriteAllBytes($p, $Bytes)
}

# New > Text Document: the file exists empty first.
function New-EmptyRunFile($D, [string]$Rel) {
    $p = Get-LocalPath $D $Rel
    $dir = Split-Path $p -Parent
    if (-not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Path $dir -Force) }
    [IO.File]::Create($p).Dispose()
}

function Rename-RunFile($D, [string]$From, [string]$To) { [IO.File]::Move((Get-LocalPath $D $From), (Get-LocalPath $D $To)) }
function Remove-RunFile($D, [string]$Rel) {
    if ((Test-RunRel $Rel) -eq '') { throw 'not a file' }
    [IO.File]::Delete((Get-LocalPath $D $Rel))
}
function Test-RunFile($D, [string]$Rel) { return [IO.File]::Exists((Get-LocalPath $D $Rel)) }
function Read-RunFile($D, [string]$Rel) { return , [IO.File]::ReadAllBytes((Get-LocalPath $D $Rel)) }
function Get-LocalNames($D, [string]$Rel) {
    $p = Get-LocalPath $D $Rel
    if (-not (Test-Path -LiteralPath $p)) { return @() }
    return @(Get-ChildItem -LiteralPath $p -Force | ForEach-Object { $_.Name } | Sort-Object)
}

# What Explorer's "Free up space" sets, and "Always keep on this device".
function Set-FreeUpSpace($D, [string]$Rel) {
    $r = Start-Tool (Join-Path $env:SystemRoot 'System32\attrib.exe') @('+U', '-P', (Get-LocalPath $D $Rel)) 60
    if ($r.Code -ne 0 -or $r.Out.Trim()) { throw "Free up space on $Rel was refused: $($r.Out.Trim())" }
}

# FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: the content is in the cloud only.
function Test-CloudOnly($D, [string]$Rel) {
    $a = [int][IO.File]::GetAttributes((Get-LocalPath $D $Rel))
    return (($a -band 0x400000) -ne 0)
}

# The status icon Explorer draws (System.StorageProviderState): 1 cloud,
# 2 available on this device, 3 always kept, 4 to 6 sync arrows, 7 error.
function Get-Icon($D, [string]$Rel) {
    $p = Get-LocalPath $D $Rel
    try {
        $sh = New-Object -ComObject Shell.Application
        $item = $sh.NameSpace((Split-Path $p -Parent)).ParseName((Split-Path $p -Leaf))
        $v = $item.ExtendedProperty('System.StorageProviderState')
        if ($null -eq $v -or "$v" -eq '') { return 0 }
        return [int]$v
    } catch { return -1 }
}

function Get-IconName([int]$i) {
    switch ($i) {
        0 { 'no icon' } 1 { 'cloud' } 2 { 'outlined check' } 3 { 'solid check' }
        { $_ -in 4, 5, 6 } { 'sync arrows' } 7 { 'error' } default { "state $i" }
    }
}

function Wait-Icon($D, [string]$Rel, [int[]]$Want, [string]$When) {
    Wait-Until { $Want -contains (Get-Icon $D $Rel) } -TimeoutSec 45 -What "$Rel to show $((@($Want) | ForEach-Object { Get-IconName $_ }) -join ' or ') $When" -Detail { "it shows $(Get-IconName (Get-Icon $D $Rel))" }
}

# ---------------------------------------------------------------------
# Synclone's own account of what it did.

function Get-ActivityMark {
    $a = @(Invoke-Rpc 'activity' @{ limit = 1 })
    if ($a.Count -and $a[0]) { return [int64]$a[0].id }
    return [int64]0
}

# Recent activity of a drive since a mark; $Rel: one file of the run, or
# with -Under everything below a folder of it.
function Get-Act {
    param($D, [string]$Rel, [string[]]$Kind, [int64]$Mark = 0, [switch]$Under, [switch]$WholeDrive)
    $all = @(Invoke-Rpc 'activity' @{ limit = 1000 })
    $want = if ($WholeDrive) { '' } else { Get-DrivePath $Rel }
    $out = foreach ($a in $all) {
        if (-not $a -or [int64]$a.id -le $Mark -or $a.drive_id -ne $D.Id) { continue }
        if ($Kind -and ($Kind -notcontains "$($a.kind)")) { continue }
        if (-not $WholeDrive) {
            $p = "$($a.path)"
            if ($Under) { if (-not ($p -eq $want -or $p.StartsWith("$want/"))) { continue } }
            elseif ($p -ne $want) { continue }
        }
        $a
    }
    return @($out | Sort-Object { [int64]$_.id })
}

function Get-RunOps($D, [string]$Rel = '', [string[]]$State = @('pending', 'running')) {
    $want = Get-DrivePath $Rel
    return @(@(Invoke-Rpc 'ops') | Where-Object {
            $_ -and $_.drive_id -eq $D.Id -and ($State -contains "$($_.state)") -and ("$($_.path)" -eq $want -or "$($_.path)".StartsWith("$want/"))
        })
}

function Get-OwnTrash($D = $null, [string]$Rel = '') {
    $want = Get-DrivePath $Rel
    $ids = @($script:AllDrives | ForEach-Object { $_.Id })
    return @(@(Invoke-Rpc 'trash.list') | Where-Object {
            $_ -and ($ids -contains $_.drive_id) -and (-not $D -or $_.drive_id -eq $D.Id) -and ("$($_.path)" -eq $want -or "$($_.path)".StartsWith("$want/"))
        })
}

function Get-OwnConflicts($D = $null, [string]$Rel = '') {
    $want = Get-DrivePath $Rel
    $ids = @($script:AllDrives | ForEach-Object { $_.Id })
    return @(@(Invoke-Rpc 'conflicts.list') | Where-Object {
            $_ -and ($ids -contains $_.drive_id) -and (-not $D -or $_.drive_id -eq $D.Id) -and ("$($_.path)" -eq $want -or "$($_.path)".StartsWith("$want/"))
        })
}

function Get-DriveNow($D) {
    return @(@(Invoke-Rpc 'drive.list') | Where-Object { $_.id -eq $D.Id })[0]
}

# Refresh in the drive's tray menu.
function Invoke-Refresh($D) { [void](Invoke-Rpc 'sync' @{ drive_id = $D.Id } 300) }

function Suspend-Drive($D) {
    $script:Paused[$D.Id] = $true
    [void](Invoke-Rpc 'drive.pause' @{ drive_id = $D.Id })
    Assert ([bool](Get-DriveNow $D).paused) "$($D.Name) did not pause"
}

function Resume-Drive($D) {
    [void](Invoke-Rpc 'drive.resume' @{ drive_id = $D.Id })
    $script:Paused.Remove($D.Id)
}

# Wait for an "Uploaded" entry and for the cloud to hold the file.
function Wait-Uploaded {
    param($D, [string]$Rel, [int64]$Size, [int64]$Mark, [int]$TimeoutSec = 120)
    Wait-Until { @(Get-Act $D $Rel 'upload' $Mark).Count -ge 1 } -TimeoutSec $TimeoutSec -What "an ""Uploaded"" entry for $Rel" -Detail { Show-Stuck $D $Rel }
    $folder = Split-Path $Rel -Parent
    $leaf = Split-Path $Rel -Leaf
    Wait-Until { $c = Get-CloudFiles $D $folder; $c.ContainsKey($leaf) -and $c[$leaf] -eq $Size } -TimeoutSec 60 -What "$Rel in the cloud with $Size bytes" -Detail { Show-Cloud $D $folder } -EveryMs 1000
}

# What Synclone says about a file that is not getting anywhere.
function Show-Stuck($D, [string]$Rel) {
    $out = @()
    foreach ($o in @(Get-RunOps $D $Rel @('pending', 'running', 'failed'))) {
        $out += "step '$($o.kind)' is $($o.state), tried $($o.attempts) time(s)" + $(if ($o.last_error) { ": $($o.last_error)" } else { '' })
    }
    $d = Get-DriveNow $D
    if ($d.paused) { $out += 'the drive is paused' }
    if ($d.attention) { $out += "the drive needs attention: $($d.attention)" }
    if (-not $out.Count) { $out += 'Synclone has no step waiting for it' }
    return $out
}

# ---------------------------------------------------------------------
# The service's log, for the lines a failure quotes.

function Get-LogPath { return (Join-Path $script:StateDir 'logs\daemon.log') }

function Get-LogLength {
    $p = Get-LogPath
    if (Test-Path -LiteralPath $p) { return (Get-Item -LiteralPath $p).Length }
    return [int64]0
}

function Get-LogLines([int64]$From, [string[]]$Needles, [int]$Max = 12) {
    $p = Get-LogPath
    if (-not (Test-Path -LiteralPath $p)) { return @() }
    $fs = New-Object System.IO.FileStream($p, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try {
        if ($From -gt 0 -and $From -le $fs.Length) { [void]$fs.Seek($From, [IO.SeekOrigin]::Begin) }
        $sr = New-Object System.IO.StreamReader($fs, [Text.Encoding]::UTF8)
        $hits = New-Object System.Collections.ArrayList
        while ($null -ne ($line = $sr.ReadLine())) {
            foreach ($n in $Needles) {
                if ($n -and $line.IndexOf($n, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    [void]$hits.Add((Protect-Text ($line -replace ([string][char]27 + '\[[0-9;]*m'), '')))
                    break
                }
            }
        }
    } finally { $fs.Dispose() }
    if ($Max -gt 0 -and $hits.Count -gt $Max) { return @($hits[($hits.Count - $Max)..($hits.Count - 1)]) }
    return @($hits)
}

# ---------------------------------------------------------------------
# Results.

function Add-Result {
    param([string]$Id, [string]$Drive, [string]$Status, [double]$Seconds, [string]$Title, [string]$Reason, [string[]]$Context)
    [void]$script:Results.Add(@{ Id = $Id; Drive = $Drive; Status = $Status; Seconds = $Seconds; Title = $Title; Reason = $Reason; Context = @($Context) })
    $line = "{0,-4}  {1,-4} {2,-26} {3,6:0.0}s  {4}" -f $Status, $Id, $Drive, $Seconds, $Title
    Say $line
    if ($Status -ne 'PASS' -and $Reason) { Write-Host "             $Reason" }
}

function Test-Wanted([string]$Id) {
    if (-not $script:Only) { return $true }
    return ($script:Only -contains $Id) -or ($script:Only -contains ($Id -replace '[a-z]+$', ''))
}

# Lines for a failed check: what Synclone's Recent activity and log say
# about the files it used.
function Get-FailureContext($D, [int64]$Mark, [int64]$LogFrom, [string]$Folder) {
    $out = @()
    try {
        foreach ($a in @(Get-Act $D $Folder -Mark $Mark -Under) | Select-Object -Last 12) {
            $out += "activity: $($a.line)" + $(if ($a.details) { " [$(($a.details -split "`n")[0])]" } else { '' })
        }
        foreach ($l in @(Get-LogLines $LogFrom @((Get-DrivePath $Folder)) 10)) { $out += "log: $l" }
    } catch { $out += "(could not read Synclone's activity or log: $($_.Exception.Message))" }
    return $out
}

# One check: every stage runs for every drive (and variant) before the next
# stage starts, so the waits of one drive pass while the other works.
# A service that holds an account, or keeps telling Synclone or the kit to
# slow down, is not pushed through (owner, 10 Dec): its drives are left
# out of the checks still to come, with the reason, and the other services
# go on. Looked at before every check. Limits, counted since the run began:
# Synclone held by the service (the drive says "waiting for ..."), refused
# 3 times, told to slow down 30 times, or the kit told to slow down 3 times
# (each of those already waited 15, 30 and 60 s).
function Test-ServiceHolds {
    if ($script:LocalMode) { return }
    $now = Get-ServiceCalls
    $waiting = @{}
    try { foreach ($x in @(Invoke-Rpc 'drive.list')) { if ($x -and $x.waiting) { $waiting[[int64]$x.id] = $true } } } catch { }
    foreach ($d in $script:AllDrives) {
        if ($d.Broken) { continue }
        $n = $d.Remote
        $why = $null
        if ($waiting[[int64]$d.Id]) { $why = 'the service is holding the account (Synclone says it is waiting for it)' }
        elseif ($now -and $now.$n) {
            $b = if ($script:CallsBefore -and $script:CallsBefore.$n) { $script:CallsBefore.$n } else { @{ told_to_slow_down = 0; refused = 0 } }
            if ([int64]$now.$n.calls -ge [int64]$b.calls) {
                $refused = [int64]$now.$n.refused - [int64]$b.refused
                $slowed = [int64]$now.$n.told_to_slow_down - [int64]$b.told_to_slow_down
                if ($refused -ge 3) { $why = "the service refused Synclone $refused times" }
                elseif ($slowed -ge 30) { $why = "the service told Synclone to slow down $slowed times" }
            }
        }
        if (-not $why -and [int]$script:KitSlowed[$n] -ge 3) { $why = "the service told the kit to slow down $([int]$script:KitSlowed[$n]) times" }
        if ($why) {
            $d.Broken = "stopped for this service: $why"
            Say "  $($d.Name): $($d.Broken); the other services go on"
            [void]$script:Notes.Add("$($d.Name): the checks after this point were not run, $why.")
        }
    }
}

function Invoke-Check {
    param(
        [string]$Id, [string]$Title, [object[]]$Variants, [scriptblock[]]$Stages,
        [string]$OnlyType, [string]$SkipLocal, [object[]]$On
    )
    if (-not (Test-Wanted $Id)) { return }
    if (-not $script:LocalMode -and $PauseBetweenChecksSec -gt 0) { Start-Sleep -Seconds $PauseBetweenChecksSec }
    Test-ServiceHolds
    if (-not $Variants) { $Variants = @(@{ Key = ''; Name = $Title }) }
    $units = New-Object System.Collections.ArrayList
    $drives = if ($On) { $On } else { $script:AllDrives }
    $logFrom = Get-LogLength
    foreach ($d in $drives) {
        foreach ($v in $Variants) {
            $u = @{ D = $d; V = $v; S = @{ Folder = "c$Id"; Note = '' }; Fail = $null; Skip = $null; T0 = Get-Now; T1 = Get-Now; Mark = [int64]0 }
            if ($script:LocalMode -and $SkipLocal) { $u.Skip = $SkipLocal }
            elseif ($OnlyType -and $d.Type -ne $OnlyType) { $u.Skip = "only for $OnlyType drives" }
            elseif ($d.Broken) { $u.Skip = "not run: $($d.Broken)" }
            [void]$units.Add($u)
        }
    }
    $mark = Get-ActivityMark
    foreach ($u in $units) { $u.Mark = $mark; $u.S.Mark = $mark }
    foreach ($stage in $Stages) {
        foreach ($u in $units) {
            if ($u.Fail -or $u.Skip) { continue }
            try { & $stage $u.D $u.S $u.V }
            catch { $u.Fail = Get-ErrorText $_ }
            $u.T1 = Get-Now
        }
    }
    foreach ($u in $units) {
        $name = if ($u.V.Name) { $u.V.Name } else { $Title }
        $rid = "$Id$($u.V.Key)"
        $secs = ($u.T1 - $u.T0).TotalSeconds
        if ($u.Skip) { Add-Result $rid $u.D.Name 'SKIP' 0 $name $u.Skip }
        elseif ($u.Fail) { Add-Result $rid $u.D.Name 'FAIL' $secs $name $u.Fail (Get-FailureContext $u.D $u.Mark $logFrom $(if ($u.S.Rel) { $u.S.Rel } else { $u.S.Folder })) }
        # The check ran and nothing went wrong, but what it is about did
        # not happen in this run: that proves nothing, and is not a PASS.
        # Cannot be done on this drive, for a reason of its own (N/A).
        elseif ($u.S.NotApplicable) { Add-Result $rid $u.D.Name 'N/A' $secs $name $u.S.NotApplicable }
        elseif ($u.S.Inconclusive) { Add-Result $rid $u.D.Name 'INCONCLUSIVE' $secs $name $u.S.Inconclusive }
        else { Add-Result $rid $u.D.Name 'PASS' $secs $name $u.S.Note }
    }
}

# ---------------------------------------------------------------------
# -Local: a service of its own on two drives backed by rclone's local
# backend. Its folder, settings, pipe and Explorer entry are its own.

function Start-LocalService {
    if (-not $ServiceExe) { throw '-Local needs -ServiceExe (a developer build: target\debug\synclonectl.exe or Synclone.exe)' }
    $exe = (Resolve-Path -LiteralPath $ServiceExe).Path
    $repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
    if ($InstalledCopy -and -not $env:GITHUB_ACTIONS) {
        throw '-InstalledCopy runs only in CI: an installed copy keeps its settings and its Explorer entry in the account''s own places, which a test run on a person''s account must never use.'
    }
    $rc = $Rclone
    if (-not $rc -and $InstalledCopy) { $rc = Join-Path (Split-Path $exe -Parent) 'rclone.exe' }
    if (-not $rc) { $rc = Join-Path $repo 'vendor\rclone\windows-amd64\rclone.exe' }
    if (-not (Test-Path -LiteralPath $rc)) { throw "rclone was not found at $rc (run scripts/fetch-rclone, or give -Rclone)" }
    $script:RcloneExe = (Resolve-Path -LiteralPath $rc).Path
    $baseRoot = $LocalBase
    if (-not $baseRoot) {
        # Windows refuses a Synclone folder under %TEMP%; the repository's
        # own temp folder is the place.
        if (-not (Test-Path -LiteralPath (Join-Path $repo 'Cargo.toml'))) { throw '-Local outside the repository needs -LocalBase (a folder for the test drives, not under %TEMP%)' }
        $baseRoot = Join-Path $repo 'target\tmp'
    }
    if (-not (Test-Path -LiteralPath $baseRoot)) { [void](New-Item -ItemType Directory -Path $baseRoot -Force) }
    $base = Join-Path (Resolve-Path -LiteralPath $baseRoot).Path "retest-local-$PID"
    if (Test-Path -LiteralPath $base) { throw "$base exists already" }
    $account = "test-$PID-retest"
    $conf = Join-Path $base 'rclone.conf'
    $root = Join-Path $base 'Synclone'
    $state = if ($InstalledCopy) { Join-Path $env:LOCALAPPDATA 'Synclone' } else { Join-Path $base 'state' }
    foreach ($p in $base, $state, (Join-Path $state 'logs')) { [void](New-Item -ItemType Directory -Path $p -Force) }
    if (-not $InstalledCopy) { [void](New-Item -ItemType Directory -Path $root -Force) }
    # Each "cloud" is a folder, reached through an rclone alias. The alias
    # points below a folder named _synclone-test, which Synclone never
    # takes over by itself as a drive (the live-test rule, D-034); the
    # drives are connected below, each on its own _synclone-test folder,
    # as a person does in the wizard.
    $text = ''
    foreach ($n in 'a', 'b') {
        $cloud = Join-Path $base "_synclone-test\cloud-$n"
        [void](New-Item -ItemType Directory -Path (Join-Path $cloud '_synclone-test') -Force)
        $text += "[retest-$n]`ntype = alias`nremote = $cloud`n`n"
    }
    [IO.File]::WriteAllText($conf, $text, (New-Object System.Text.UTF8Encoding($false)))
    $script:RcloneConfigArgs = @('--config', $conf)
    if ($InstalledCopy) {
        # A distribution build ignores every developer setting; rclone's
        # own RCLONE_CONFIG is the one thing it honours.
        $script:PipeName = Get-PipeName
        $vars = @{ RCLONE_CONFIG = $conf }
    } else {
        $script:PipeName = "synclone-retest-$PID"
        $vars = @{
            SYNCLONE_STATE_DIR = $state; SYNCLONE_ROOT = $root; SYNCLONE_SOCKET = "\\.\pipe\$($script:PipeName)"
            SYNCLONE_RCLONE_CONFIG = $conf; SYNCLONE_RCLONE = $script:RcloneExe; SYNCLONE_SYNC_ROOT_ACCOUNT = $account
            RCLONE_CONFIG = $conf
            # A folder on this disk is copied in no time; a limit makes an
            # upload last long enough to be renamed while it runs.
            SYNCLONE_RCLONE_ARGS = '--bwlimit 3M'
        }
    }
    $arg = if ((Split-Path $exe -Leaf) -like 'synclonectl*') { 'daemon' } else { '--service' }
    $script:LocalService = @{ Base = $base; BaseRoot = (Resolve-Path -LiteralPath $baseRoot).Path; Account = $account; Exe = $exe; Process = $null; Installed = [bool]$InstalledCopy }
    # Through cmd only so that the service's log goes to a file; no window.
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $env:ComSpec
    $psi.Arguments = '/d /s /c ""' + $exe + '" ' + $arg + ' 2>>"' + (Join-Path $state 'logs\daemon.log') + '""'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    foreach ($k in $vars.Keys) { $psi.EnvironmentVariables[$k] = "$($vars[$k])" }
    $proc = [System.Diagnostics.Process]::Start($psi)
    $script:LocalService.Process = $proc
    $script:StateDir = $state
    Say "Local mode: started $(Split-Path $exe -Leaf) (process $($proc.Id)) on $base"
    # The first registration of a Synclone folder can be refused for a
    # while on some machines ("do not attach the filter"); the service
    # retries, and so does this wait.
    $answers = {
        if ($proc.HasExited) { throw "the service stopped while starting (exit code $($proc.ExitCode)): $((Get-LogLines 0 @('error', 'Error') 4) -join ' | ')" }
        try { [void](Invoke-Rpc 'status'); $true } catch { $false }
    }
    Wait-Until $answers -TimeoutSec 120 -What 'the local service to answer'
    if ($InstalledCopy) {
        # A new install asks first where its folder goes (the wizard's
        # first step); the service then starts again on that folder.
        if ((Invoke-Rpc 'settings.get').first_run) {
            $r = Invoke-Rpc 'location.set' @{ path = $root } 60 -Setup
            if (-not $r.ok) { throw "the Synclone folder $root was refused: $($r.reason)" }
            $moved = {
                if ($proc.HasExited) { throw "the service stopped while moving to its folder (exit code $($proc.ExitCode))" }
                try { $st = Invoke-Rpc 'settings.get'; (-not $st.first_run) -and ("$($st.sync_root)".TrimEnd('\') -eq $root) } catch { $false }
            }
            Wait-Until $moved -TimeoutSec 120 -What "the service to start again on $root" -Detail { try { "$((Invoke-Rpc 'settings.get').location_error)" } catch { 'it does not answer' } }
        }
        $script:StateDir = "$((Invoke-Rpc 'settings.get').state_dir)"
    }
    foreach ($n in 'a', 'b') {
        # What a person does once in the wizard: one folder of a cloud.
        [void](Invoke-Rpc 'drive.connect' @{ remote = "retest-${n}:_synclone-test"; name = "Local-${n}_synclone-test" } -Setup)
    }
}

function Stop-LocalService {
    $s = $script:LocalService
    if (-not $s) { return }
    try { [void](Invoke-Rpc 'shutdown' @{} 20 -Setup) } catch { }
    if ($s.Process -and -not $s.Process.WaitForExit(30000)) {
        try { [void](Start-Tool (Join-Path $env:SystemRoot 'System32\taskkill.exe') @('/PID', "$($s.Process.Id)", '/T', '/F') 30) } catch { }
    }
    if ($s.Installed) {
        # The installed copy's folder is released by its own uninstaller.
        Say "Left for the uninstaller: $($s.Base)"
        return
    }
    # Its Explorer entry goes before its folder does: a folder deleted
    # while registered leaves a record only an administrator can remove.
    try {
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        $mgr = [Windows.Storage.Provider.StorageProviderSyncRootManager, Windows.Storage.Provider, ContentType = WindowsRuntime]
        $mgr::Unregister("Synclone!$sid!$($s.Account)")
    } catch { Say "The local run's Explorer entry could not be removed: $($_.Exception.Message)" }
    if ($KeepRunFolder) { Say "Kept: $($s.Base)"; return }
    # Only the folder this run made, inside the base it was given.
    if ((Split-Path $s.Base -Leaf) -eq "retest-local-$PID" -and (Split-Path $s.Base -Parent) -eq $s.BaseRoot) {
        for ($i = 0; $i -lt 10 -and (Test-Path -LiteralPath $s.Base); $i++) {
            Remove-Item -LiteralPath $s.Base -Recurse -Force -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $s.Base) { Start-Sleep -Milliseconds 500 }
        }
        if (Test-Path -LiteralPath $s.Base) { Say "Could not delete $($s.Base)" }
    }
}

# ---------------------------------------------------------------------
# Start: where Synclone is, which drives, where the report goes.

function Get-PipeName {
    $user = ($env:USERNAME -replace '[^A-Za-z0-9_\-]', '')
    if (-not $user) { $user = 'user' }
    return "synclone-$user"
}

function Initialize-Run {
    if ($script:LocalMode) {
        if (-not $OutRoot) {
            $repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
            $script:OutRootUsed = Join-Path $repo 'target\retest-reports'
        } else { $script:OutRootUsed = $OutRoot }
    } else {
        $script:OutRootUsed = if ($OutRoot) { $OutRoot } else { Join-Path $env:PUBLIC '' }
    }
    $script:OutRootUsed = $script:OutRootUsed.TrimEnd('\')
    $script:OutDir = Join-Path $script:OutRootUsed "synclone-retest-$($script:Stamp)"
    [void](New-Item -ItemType Directory -Path $script:OutDir -Force)

    if ($script:LocalMode) {
        Start-LocalService
        $script:SyncloneExe = $script:LocalService.Exe
    } else {
        $script:PipeName = Get-PipeName
        try { [void](Get-Status) } catch { throw "Synclone is not running in this account (its service does not answer). Start Synclone, wait for its icon next to the clock, and run this again." }
        $proc = @(Get-Process -Name Synclone -ErrorAction SilentlyContinue | Where-Object { $_.Path }) | Select-Object -First 1
        if (-not $proc) { throw 'Synclone.exe is not running in this account.' }
        $script:SyncloneExe = $proc.Path
        $script:RcloneExe = Join-Path (Split-Path $proc.Path -Parent) 'rclone.exe'
        if (-not (Test-Path -LiteralPath $script:RcloneExe)) { throw "the rclone that Synclone ships was not found next to $($proc.Path)" }
        $script:StateDir = "$((Invoke-Rpc 'settings.get').state_dir)"
    }

    $all = @(Invoke-Rpc 'drive.list')
    $script:AllDrives = New-Object System.Collections.ArrayList
    $chosen = @()
    if ($Drives) {
        $names = @($Drives | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        foreach ($n in $names) {
            $d = @($all | Where-Object { $_.name -eq $n })
            if (-not $d.Count) { throw "there is no drive named '$n' (drives: $((@($all | ForEach-Object { $_.name })) -join ', '))" }
            $chosen += $d[0]
        }
    } elseif ($WholeCloud) {
        $chosen = @($all | Where-Object { $_.state -eq 'connected' -and "$($_.cloud_folder)".Trim('/') -eq '' })
    } else {
        $chosen = @($all | Where-Object { $_.state -eq 'connected' -and (@("$($_.cloud_folder)" -split '/') -contains '_synclone-test') })
    }
    if (-not $chosen.Count) {
        $have = (@($all | ForEach-Object { "$($_.name) [$($_.cloud_folder)]" })) -join ', '
        if ($WholeCloud) { throw "no whole-cloud drive found (drives: $have)" }
        throw "no test drive found: connect a drive on a cloud folder named _synclone-test first (drives: $have)"
    }
    foreach ($d in $chosen) {
        # The safety this kit rests on: it works only in drives made on a
        # folder named _synclone-test, never in a whole cloud; unless the
        # whole cloud is an account made for testing and says so itself
        # (-WholeCloud and the mark at the top of the cloud).
        $onTestFolder = @("$($d.cloud_folder)" -split '/') -contains '_synclone-test'
        if (-not $onTestFolder) {
            if (-not $WholeCloud) { throw "'$($d.name)' is not on a cloud folder named _synclone-test (it shows '$($d.cloud_folder)'); the kit does not run there" }
            if ("$($d.cloud_folder)".Trim('/') -ne '') { throw "'$($d.name)' is on the cloud folder '$($d.cloud_folder)': neither a whole cloud nor a folder named _synclone-test; the kit does not run there" }
            $mark = Invoke-Rclone @('lsf', '--files-only', '--max-depth', '1', '--include', "/$($script:ThrowawayMark)", "$($d.remote):") 120
            if ($mark.Code -ne 0) {
                # Not looked at, so not worked in: the drive is left out,
                # with a failure of its own, and the others go on (a cloud
                # that withdrew its sign-in stopped a whole round, 10 Dec).
                Add-Result '-' "$($d.name)" 'FAIL' 0 'This cloud could not be read, so the drive is left out of the run' "could not look for the mark of a test account: $(Get-LastLine $mark.Err)"
                continue
            }
            if (@($mark.Out -split "`r?`n" | Where-Object { $_.Trim() -eq $script:ThrowawayMark }).Count -ne 1) {
                throw "'$($d.name)' is a whole cloud without the file '$($script:ThrowawayMark)' at its top: it is not marked as an account made for testing, and the kit does not run there"
            }
        }
        if ($d.state -ne 'connected') { throw "'$($d.name)' is disconnected; connect it again first" }
        if ($d.paused) { throw "'$($d.name)' is paused; resume it first" }
        [void]$script:AllDrives.Add(@{
                Id = [int64]$d.id; Name = "$($d.name)"; Type = "$($d.type)"; Remote = "$($d.remote)"; CloudFolder = "$($d.cloud_folder)".Trim('/')
                Folder = "$($d.folder)"; RunLocal = (Join-Path "$($d.folder)" $script:RunName); Broken = $null; Store = @{}
            })
    }
    if (-not $script:AllDrives.Count) { throw 'none of the drives could be used (see the lines above)' }
}

function Get-BuildLines {
    $out = @()
    $s = Get-Status
    $commit = if ($s.commit) { ", commit $($s.commit)" } else { '' }
    $out += "Build: $($s.app) $($s.version)$commit"
    try {
        $exe = $script:SyncloneExe
        $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower()
        $sig = Get-AuthenticodeSignature -LiteralPath $exe
        $signed = if ($sig.Status -eq 'Valid') { "signed by $($sig.SignerCertificate.Subject)" } else { "not signed ($($sig.Status))" }
        $out += "  $exe"
        $out += "  SHA-256 $hash, built $((Get-Item -LiteralPath $exe).LastWriteTime.ToString('yyyy-MM-dd HH:mm')), $signed"
    } catch { $out += "  (could not read the program file: $($_.Exception.Message))" }
    try {
        $v = Start-Tool $script:RcloneExe @('version') 30
        $out += "  rclone: $((@($v.Out -split "`r?`n"))[0])"
    } catch { }
    $os = [Environment]::OSVersion.Version
    $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    $out += "Windows $os, PowerShell $($PSVersionTable.PSVersion), account $env:USERNAME ($(if ($admin) { 'running as administrator' } else { 'standard rights' }))"
    $out += "Synclone folder: $($s.sync_root)"
    foreach ($d in $script:AllDrives) { $out += "Drive: $($d.Name) ($($d.Type), $(if ($d.CloudFolder) { "cloud folder $($d.CloudFolder)" } else { 'the whole cloud of an account marked as made for testing' }))" }
    return $out
}

# ---------------------------------------------------------------------
# The checks. Numbers follow the retest list.

function Invoke-Preflight {
    $t = Get-Now
    foreach ($d in $script:AllDrives) {
        try {
            $r = Invoke-Rclone @('lsjson', '--max-depth', '1', "$($d.Remote):$($d.CloudFolder)") 120
            if ($r.Code -ne 0) { throw "rclone cannot list its cloud folder with this account's sign-in: $(Get-LastLine $r.Err)" }
            if (-not (Test-Path -LiteralPath $d.Folder)) { throw "its folder $($d.Folder) is not there" }
            [void](New-Item -ItemType Directory -Path $d.RunLocal -Force)
            Add-Result '0' $d.Name 'PASS' ((Get-Now) - $t).TotalSeconds 'Ready: the drive answers here and in the cloud' ''
        } catch {
            $d.Broken = "$($_.Exception.Message)"
            Add-Result '0' $d.Name 'FAIL' ((Get-Now) - $t).TotalSeconds 'Ready: the drive answers here and in the cloud' $d.Broken
        }
    }
    $s = Get-Status
    if ($s.state -eq 'Attention needed') {
        [void]$script:Notes.Add("Before the run Synclone already said ""Attention needed"" (failed: $($s.failed), conflicts: $($s.conflicts), not synced: $($s.unsyncable)); checks that look at the status are affected.")
    }
    $script:TrashBefore = @(@(Invoke-Rpc 'trash.list') | ForEach-Object { [int64]$_.id })
}

# 1. New > Text Document, sync, free, read back.
function Invoke-Check1 {
    $big = New-Bytes (3 * 1024 * 1024 + 517) 11
    $variants = @(
        @{ Key = 'a'; Name = 'New file left empty: synced, freed, read back'; File = 'empty.txt'; Bytes = (New-Object byte[] 0); Late = $false }
        @{ Key = 'b'; Name = 'New text file, empty then written: freed and read back, bytes identical'; File = 'New Text Document.txt'; Bytes = (Text "A small file made the way New > Text Document does.`r`n"); Late = $false }
        @{ Key = 'c'; Name = 'New file of 3 MB, empty then written: freed and read back, bytes identical'; File = 'three-megabytes.bin'; Bytes = $big; Late = $false }
        @{ Key = 'd'; Name = 'File first synced while empty, then written: freed and read back, bytes identical'; File = 'synced-empty-first.txt'; Bytes = (Text "Written after the empty file had already been synced.`r`n"); Late = $true }
    )
    Invoke-Check -Id '1' -Title 'New files' -Variants $variants -Stages @(
        {
            param($D, $S, $V)
            $S.Rel = "c1/$($V.File)"
            New-EmptyRunFile $D $S.Rel
            if (-not $V.Late -and $V.Bytes.Length) {
                Start-Sleep -Milliseconds 400
                Write-RunFile $D $S.Rel $V.Bytes
            }
        },
        {
            param($D, $S, $V)
            $size = if ($V.Late) { 0 } else { $V.Bytes.Length }
            Wait-Uploaded $D $S.Rel $size $S.Mark 180
            if ($V.Late) {
                $S.Mark2 = Get-ActivityMark
                Write-RunFile $D $S.Rel $V.Bytes
            }
        },
        {
            param($D, $S, $V)
            if ($V.Late) { Wait-Uploaded $D $S.Rel $V.Bytes.Length $S.Mark2 120 }
            Wait-Icon $D $S.Rel @(2, 3) 'after its upload'
            $S.Uploads = @(Get-Act $D $S.Rel 'upload' $S.Mark).Count
            Set-FreeUpSpace $D $S.Rel
        },
        {
            param($D, $S, $V)
            if ($V.Bytes.Length) {
                Wait-Until { Test-CloudOnly $D $S.Rel } -TimeoutSec 60 -What "$($S.Rel) to be cloud-only after Free up space" -Detail { "it shows $(Get-IconName (Get-Icon $D $S.Rel))" }
                Wait-Icon $D $S.Rel @(1) 'after Free up space'
            }
            $S.Mark3 = Get-ActivityMark
            $got = Read-RunFile $D $S.Rel
            $S.ReadAt = Get-Now
            Assert ($got.Length -eq $V.Bytes.Length) "read back $($got.Length) bytes, expected $($V.Bytes.Length)"
            Assert ((Get-Sha $got) -eq (Get-Sha $V.Bytes)) "the bytes read back are not the bytes written ($($got.Length) bytes; zeros: $(@($got | Where-Object { $_ -ne 0 }).Count -eq 0))"
        },
        {
            param($D, $S, $V)
            if ($V.Bytes.Length) {
                Wait-Until { @(Get-Act $D $S.Rel 'download' $S.Mark3).Count -ge 1 } -TimeoutSec 30 -What "a ""Downloaded"" entry for $($S.Rel) after reading it"
            }
            Wait-Quiet $S.ReadAt 12
            $up = @(Get-Act $D $S.Rel 'upload' $S.Mark3)
            Assert ($up.Count -eq 0) "uploaded again after being read back: $(($up | ForEach-Object { $_.line }) -join ' / ')"
            $c = Get-CloudFiles $D 'c1'
            Assert ($c[$V.File] -eq $V.Bytes.Length) "the cloud copy has $($c[$V.File]) bytes, expected $($V.Bytes.Length)"
            $dl = @(Get-Act $D $S.Rel 'download' $S.Mark3).Count
            $S.Note = "$($V.Bytes.Length) bytes; uploads before freeing: $($S.Uploads); after reading back: $dl download, no upload"
        }
    )
}

# 2. Renames and deletes around the first upload.
function Invoke-Check2 {
    $t0 = Get-Now
    # Big enough that its upload takes a while to watch: against a folder
    # on this PC (-Local) a copy is over in a moment, so it is bigger there.
    $bigMB = if ($script:LocalMode) { 96 } else { 16 }
    $big = New-Bytes ($bigMB * 1024 * 1024 + 33) 12
    $variants = @(
        @{ Key = 'a'; Name = 'Renamed before the first upload: one copy, final name only'; Body = (Text 'renamed before its first upload'); FinalName = 'report final.txt' }
        @{ Key = 'b'; Name = 'Deleted before the first upload: nothing in the cloud, nothing in the Trash'; Body = (Text 'deleted before its first upload'); FinalName = $null }
        @{ Key = 'c'; Name = 'Six quick renames of a new file: one copy, final name only'; Body = (Text 'renamed six times quickly'); FinalName = 'quick 6.txt' }
        @{ Key = 'd'; Name = 'Three quick renames of a synced file: one copy, final name only'; Body = (Text 'renamed three times, synced'); FinalName = 'synced 3.txt' }
        @{ Key = 'e'; Name = "Renamed while its upload runs ($bigMB MB): one copy, final name only"; Body = $big; FinalName = 'movie final.bin' }
        @{ Key = 'f'; Name = 'Copied, then the original deleted: one copy under the new name'; Body = (Text 'copied, the original deleted.'); FinalName = 'copy of notes.txt' }
    )
    foreach ($v in $variants) { $v.Final = @{}; if ($v.FinalName) { $v.Final[$v.FinalName] = [int64]$v.Body.Length } }
    Invoke-Check -Id '2' -Title 'Renames and deletes' -Variants $variants -Stages @(
        {
            param($D, $S, $V)
            $S.Folder = "c2/$($V.Key)"
            $f = $S.Folder
            New-RunFolder $D $f
            switch ($V.Key) {
                'a' { Write-RunFile $D "$f/report draft.txt" $V.Body; Start-Sleep -Milliseconds 250; Rename-RunFile $D "$f/report draft.txt" "$f/report final.txt" }
                'b' { Write-RunFile $D "$f/not wanted.txt" $V.Body; Start-Sleep -Milliseconds 250; Remove-RunFile $D "$f/not wanted.txt" }
                'c' {
                    Write-RunFile $D "$f/quick 0.txt" $V.Body
                    for ($i = 1; $i -le 6; $i++) { Start-Sleep -Milliseconds 250; Rename-RunFile $D "$f/quick $($i - 1).txt" "$f/quick $i.txt" }
                }
                'd' { Write-RunFile $D "$f/synced 0.txt" $V.Body }
                'e' { }
                'f' { Write-RunFile $D "$f/notes.txt" $V.Body }
            }
        },
        {
            param($D, $S, $V)
            $f = $S.Folder
            switch ($V.Key) {
                'd' {
                    Wait-Uploaded $D "$f/synced 0.txt" $V.Body.Length $S.Mark
                    Wait-Icon $D "$f/synced 0.txt" @(2, 3) 'after its upload'
                    for ($i = 1; $i -le 3; $i++) { Rename-RunFile $D "$f/synced $($i - 1).txt" "$f/synced $i.txt"; Start-Sleep -Milliseconds 250 }
                }
                'e' {
                    # Written here, not with the other files: in the 8 Dec
                    # run its upload was long over when this stage came
                    # round, and the check passed having shown nothing.
                    # Renamed once Synclone has been sending it for a
                    # moment (its step runs, past the first look at the
                    # cloud, and no "Uploaded" yet).
                    Write-RunFile $D "$f/movie.bin" $V.Body
                    $S.Wrote = Get-Now
                    $S.SawUpload = $false
                    $need = if ($script:LocalMode) { 120 } else { 400 }
                    $runningSince = $null
                    $until = $S.Wrote.AddSeconds(60 * $script:Scale)
                    while ((Get-Now) -lt $until) {
                        if (@(Get-Act $D "$f/movie.bin" 'upload' $S.Mark).Count) { break }
                        if (@(Get-RunOps $D "$f/movie.bin" @('running')).Count) {
                            if (-not $runningSince) { $runningSince = Get-Now }
                            if (((Get-Now) - $runningSince).TotalMilliseconds -ge $need) { $S.SawUpload = $true; break }
                        } else { $runningSince = $null }
                        Start-Sleep -Milliseconds 20
                    }
                    Rename-RunFile $D "$f/movie.bin" "$f/movie final.bin"
                    # Still not uploaded right after the rename: it was renamed mid-upload.
                    if ($S.SawUpload -and @(Get-Act $D "$f/movie.bin" 'upload' $S.Mark).Count) { $S.SawUpload = $false }
                }
                'f' {
                    Wait-Uploaded $D "$f/notes.txt" $V.Body.Length $S.Mark
                    Copy-Item -LiteralPath (Get-LocalPath $D "$f/notes.txt") -Destination (Get-LocalPath $D "$f/copy of notes.txt")
                    Remove-RunFile $D "$f/notes.txt"
                }
            }
            $S.ActedAt = Get-Now
        },
        {
            param($D, $S, $V)
            $f = $S.Folder
            $want = $V.Final
            $same = {
                $c = Get-CloudFiles $D $f
                if ($c.Count -ne $want.Count) { return $false }
                foreach ($k in $want.Keys) { if (-not $c.ContainsKey($k) -or $c[$k] -ne $want[$k]) { return $false } }
                return $true
            }
            Wait-Until { (& $same) -and (@(Get-RunOps $D $f).Count -eq 0) } -TimeoutSec 240 -What "the cloud to hold exactly: $(if ($want.Count) { (@($want.Keys) -join ', ') } else { 'nothing' })" -Detail { @(Show-Cloud $D $f) + @(Show-Stuck $D $f) } -EveryMs 1000
            $S.SettledAt = Get-Now
        },
        {
            param($D, $S, $V)
            $f = $S.Folder
            # Still so a while later: a second copy under an old name has
            # arrived late before.
            Wait-Quiet $S.SettledAt 15
            $c = Get-CloudFiles $D $f
            $names = @($c.Keys | Sort-Object)
            Assert ($names.Count -eq $V.Final.Count -and -not (@($names | Where-Object { -not $V.Final.ContainsKey($_) }).Count)) "the cloud holds: $(if ($names.Count) { $names -join ', ' } else { 'nothing' }); expected only: $((@($V.Final.Keys)) -join ', ')"
            $here = @(Get-LocalNames $D $f)
            Assert (($here -join '|') -eq ((@($V.Final.Keys | Sort-Object)) -join '|')) "this PC holds: $($here -join ', '); expected only: $((@($V.Final.Keys)) -join ', ')"
            $tr = @(Get-OwnTrash $D $f)
            Assert ($tr.Count -eq 0) "Synclone's Trash holds: $((@($tr | ForEach-Object { $_.path })) -join ', ')"
            $failed = @(Get-RunOps $D $f @('failed'))
            Assert ($failed.Count -eq 0) "a ""Could not sync"" item: $((@($failed | ForEach-Object { "$($_.kind) $($_.path): $($_.last_error)" })) -join ' / ')"
            $errs = @(Get-Act $D $f -Mark $S.Mark -Under | Where-Object { $_.is_error })
            Assert ($errs.Count -eq 0) "Recent activity has an error: $((@($errs | ForEach-Object { $_.line })) -join ' / ')"
            foreach ($k in $V.Final.Keys) { Wait-Icon $D "$f/$k" @(2, 3) 'at the end' }
            $up = @(Get-Act $D $f 'upload' $S.Mark -Under).Count
            $S.Note = "uploads: $up"
            if ($V.Key -eq 'e') {
                if ($S.SawUpload) { $S.Note += '; renamed while its upload was running: yes' }
                else { $S.Inconclusive = "renamed while its upload was running: NO. The upload was over, or had not started, when the file was renamed, so this run does not show what a rename during an upload does. (The rest held: one copy under the final name, uploads: $up.)" }
            }
        }
    )
    if (-not (Test-Wanted '2')) { return }
    # The tray's headline during all of the above.
    $bad = @($script:StatusLog | Where-Object { $_.At -ge $t0 -and $_.State -eq 'Attention needed' })
    $secs = ((Get-Now) - $t0).TotalSeconds
    if ($bad.Count) {
        $b = $bad[0]
        Add-Result '2g' '(all drives)' 'FAIL' $secs 'The status never said "Attention needed" during the renames' "at $($b.At.ToString('HH:mm:ss')): failed $($b.Failed), conflicts $($b.Conflicts), not synced $($b.Unsyncable), drives on hold $($b.Held)"
    } else {
        Add-Result '2g' '(all drives)' 'PASS' $secs 'The status never said "Attention needed" during the renames' ''
    }
}

# 3. A same-size edit; one save, one upload.
function Invoke-Check3 {
    $variants = @(
        @{ Key = 'a'; Name = 'Same-size edit saved in place: reaches the cloud, one upload'; File = 'same-size.txt'; V1 = (Text "version AAAA of this file`r`n"); V2 = (Text "version BBBB of this file`r`n"); Replace = $false }
        @{ Key = 'b'; Name = 'Edit saved by replacing the file (as Office does): reaches the cloud, one upload'; File = 'replaced-on-save.txt'; V1 = (Text "first version`r`n"); V2 = (Text "second version, saved through a temporary file`r`n"); Replace = $true }
    )
    Invoke-Check -Id '3' -Title 'Edits' -Variants $variants -Stages @(
        { param($D, $S, $V) $S.Rel = "c3/$($V.File)"; Write-RunFile $D $S.Rel $V.V1 },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $V.V1.Length $S.Mark
            Wait-Icon $D $S.Rel @(2, 3) 'after its upload'
            $S.Mark2 = Get-ActivityMark
            if ($V.Replace) {
                $tmp = "c3/~$($V.File).tmp"
                Write-RunFile $D $tmp $V.V2
                [IO.File]::Replace((Get-LocalPath $D $tmp), (Get-LocalPath $D $S.Rel), [NullString]::Value)
            } else {
                Write-RunFile $D $S.Rel $V.V2
            }
        },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $V.V2.Length $S.Mark2
            $S.UploadedAt = Get-Now
            Assert ((Get-CloudSha $D $S.Rel) -eq (Get-Sha $V.V2)) 'the cloud copy does not have the edited content'
        },
        {
            param($D, $S, $V)
            Wait-Quiet $S.UploadedAt 12
            $up = @(Get-Act $D $S.Rel 'upload' $S.Mark2)
            Assert ($up.Count -eq 1) "one save gave $($up.Count) uploads"
            $extra = @((Get-CloudFiles $D 'c3').Keys | Where-Object { $_ -like '*.tmp' })
            Assert ($extra.Count -eq 0) "a temporary file reached the cloud: $($extra -join ', ')"
            Wait-Icon $D $S.Rel @(2, 3) 'at the end'
            $S.Note = "$($V.V1.Length) to $($V.V2.Length) bytes; 1 upload"
        }
    )
}

# 4. A conflict: edited here while paused, changed in the cloud, resumed.
function Invoke-Check4 {
    $v1 = Text "the version both sides start from`r`n"
    $here = Text "edited on this PC while the drive was paused, and longer than before`r`n"
    $there = Text "changed in the cloud`r`n"
    Invoke-Check -Id '4' -Title 'Conflict: the cloud keeps the name, this PC''s edit is in a conflict copy; a deleted copy stays gone' -Stages @(
        { param($D, $S, $V) $S.Folder = 'c4'; $S.Rel = 'c4/both changed.txt'; Write-RunFile $D $S.Rel $v1 },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $v1.Length $S.Mark
            Suspend-Drive $D
            Write-RunFile $D $S.Rel $here
            Set-CloudFile $D $S.Rel $there
            $S.Mark2 = Get-ActivityMark
            Resume-Drive $D
            Invoke-Refresh $D
        },
        {
            param($D, $S, $V)
            $copies = { @(Get-LocalNames $D 'c4' | Where-Object { $_ -like 'both changed (conflict - *).txt' }) }
            Wait-Until { @(& $copies).Count -ge 1 -and @(Get-OwnConflicts $D 'c4').Count -ge 1 } -TimeoutSec 120 -What 'a conflict copy and an entry in Conflicts' -Detail { @("here: $((Get-LocalNames $D 'c4') -join ', ')") + @(Show-Stuck $D $S.Rel) }
            $list = @(& $copies)
            Assert ($list.Count -eq 1) "expected one conflict copy, found: $($list -join ', ')"
            $S.Copy = "c4/$($list[0])"
            Wait-Until { $c = Get-CloudFiles $D 'c4'; $c['both changed.txt'] -eq $there.Length -and $c[$list[0]] -eq $here.Length } -TimeoutSec 120 -What "the cloud to hold its own version under the name and this PC's edit as the copy" -Detail { Show-Cloud $D 'c4' } -EveryMs 1000
            Assert ((Get-CloudSha $D $S.Rel) -eq (Get-Sha $there)) "the cloud's version was overwritten"
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq (Get-Sha $there)) "the file here does not have the cloud's content"
            Assert ((Get-Sha (Read-RunFile $D $S.Copy)) -eq (Get-Sha $here)) "the conflict copy does not have this PC's edit"
            $n = @(Get-OwnConflicts $D 'c4').Count
            Assert ($n -eq 1) "Conflicts shows $n for this file, expected 1"
            Remove-RunFile $D $S.Copy
            $S.DeletedAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Quiet $S.DeletedAt 12
            Invoke-Refresh $D
            Wait-Quiet $S.DeletedAt 20
            Assert (-not (Test-RunFile $D $S.Copy)) 'the deleted conflict copy came back'
            $n = @(Get-OwnConflicts $D 'c4').Count
            Assert ($n -eq 0) "Conflicts still shows $n after its copy was deleted"
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq (Get-Sha $there)) "the file no longer has the cloud's content"
            $S.Note = "copy: $(Split-Path $S.Copy -Leaf); Conflicts 1, then 0 after the copy was deleted"
        }
    )
}

# 5. Replaced in the cloud, same size, other content.
function Invoke-Check5 {
    $v1 = Text "same size, content ONE`r`n"
    $v2 = Text "same size, content TWO`r`n"
    Invoke-Check -Id '5' -Title 'Replaced in the cloud with the same size and other content: noticed and downloaded' -Stages @(
        { param($D, $S, $V) $S.Rel = 'c5/replaced there.txt'; Write-RunFile $D $S.Rel $v1 },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $v1.Length $S.Mark
            Wait-Icon $D $S.Rel @(2, 3) 'after its upload'
            $S.Mark2 = Get-ActivityMark
            Set-CloudFile $D $S.Rel $v2
            Invoke-Refresh $D
        },
        {
            param($D, $S, $V)
            # First that Synclone noticed by itself; only then is it read.
            Wait-Until { @(Get-Act $D $S.Rel 'download' $S.Mark2).Count -ge 1 } -TimeoutSec 120 -What "a ""Downloaded"" entry for $($S.Rel)" -Detail { Show-Stuck $D $S.Rel }
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq (Get-Sha $v2)) 'the file here still has the old content'
            $up = @(Get-Act $D $S.Rel 'upload' $S.Mark2)
            Assert ($up.Count -eq 0) 'the old content was uploaded over the replacement'
            $S.Note = "$($v2.Length) bytes both times"
        }
    )
}

# 6. Drime: nothing is read back after an upload or a rename. Started
# early and looked at last, so the minutes in between are not spent waiting.
function Start-Check6 {
    if (-not (Test-Wanted '6')) { return }
    foreach ($d in $script:AllDrives) {
        $d.Store.C6 = @{ Fail = $null; T0 = Get-Now }
        $c = $d.Store.C6
        if ($d.Broken) { continue }
        try {
            $c.LogFrom = Get-LogLength
            $c.Mark = Get-ActivityMark
            if ($d.Type -eq 'drime' -and -not $script:LocalMode) {
                $c.Bytes = New-Bytes (5 * 1024 * 1024 + 91) 16
                Write-RunFile $d 'c6/picture.bin' $c.Bytes
            }
        } catch { $c.Fail = "$($_.Exception.Message)" }
    }
    foreach ($d in $script:AllDrives) {
        $c = $d.Store.C6
        if ($d.Broken -or $c.Fail -or -not $c.Bytes) { continue }
        try {
            Wait-Uploaded $d 'c6/picture.bin' $c.Bytes.Length $c.Mark 300
            Wait-Icon $d 'c6/picture.bin' @(2, 3) 'after its upload'
            $c.Modified = [IO.File]::GetLastWriteTimeUtc((Get-LocalPath $d 'c6/picture.bin'))
            Rename-RunFile $d 'c6/picture.bin' 'c6/picture renamed.bin'
            $c.RenamedAt = Get-Now
        } catch { $c.Fail = "$($_.Exception.Message)" }
    }
}

function Complete-Check6 {
    if (-not (Test-Wanted '6')) { return }
    $title = 'Drime: an uploaded and renamed file is not downloaded or compared, its time unchanged'
    # 6b is the part that needs Drime to move the file's time by itself
    # (it did on 6 Dec, D-046; not in any round since). When Drime does not,
    # there is nothing for Synclone to answer: not applicable, with the
    # reason, rather than a permanent INCONCLUSIVE on 6a (owner, 10 Dec).
    $titleB = 'Drime: when Drime moves a renamed file''s time by itself, Synclone asks Drime for its content''s name and downloads nothing'
    foreach ($d in $script:AllDrives) {
        $c = $d.Store.C6
        if ($script:LocalMode) { foreach ($i in '6a', '6b') { Add-Result $i $d.Name 'SKIP' 0 $(if ($i -eq '6a') { $title } else { $titleB }) 'the local backend does not move a file''s time by itself as Drime does' }; continue }
        if ($d.Type -ne 'drime') { foreach ($i in '6a', '6b') { Add-Result $i $d.Name 'SKIP' 0 $(if ($i -eq '6a') { $title } else { $titleB }) 'only for drime drives' }; continue }
        if ($d.Broken) { foreach ($i in '6a', '6b') { Add-Result $i $d.Name 'SKIP' 0 $(if ($i -eq '6a') { $title } else { $titleB }) "not run: $($d.Broken)" }; continue }
        try {
            if ($c.Fail) { throw $c.Fail }
            $left = [int]($DrimeWaitMinutes * 60 - ((Get-Now) - $c.RenamedAt).TotalSeconds)
            if ($left -gt 0) { Say "Drime: waiting $left s more, so that $DrimeWaitMinutes minutes have passed since the rename" }
            Wait-Quiet $c.RenamedAt ($DrimeWaitMinutes * 60)
            Invoke-Refresh $d
            Wait-Until { @(Get-RunOps $d 'c6').Count -eq 0 } -TimeoutSec 120 -What 'Synclone to finish with the renamed file' -Detail { Show-Stuck $d 'c6' }
            $cl = Get-CloudFiles $d 'c6'
            Assert ($cl['picture renamed.bin'] -eq $c.Bytes.Length -and -not $cl.ContainsKey('picture.bin')) "the rename did not arrive: $(Show-Cloud $d 'c6')"
            $dl = @(Get-Act $d 'c6' 'download' $c.Mark -Under | Where-Object { "$($_.path)" -like '*picture*' })
            Assert ($dl.Count -eq 0) "downloaded again: $((@($dl | ForEach-Object { $_.line })) -join ' / ')"
            $lines = @(Get-LogLines $c.LogFrom @("$(Get-DrivePath 'c6')/picture") 0)
            $compared = @($lines | Where-Object { $_ -like '*its content was compared with what was synced*' })
            Assert ($compared.Count -eq 0) "its content was read back and compared: $($compared[0])"
            $asked = @($lines | Where-Object { $_ -like '*the service says its content is*' }).Count
            $now = [IO.File]::GetLastWriteTimeUtc((Get-LocalPath $d 'c6/picture renamed.bin'))
            Assert ($now -eq $c.Modified) "its Modified time changed from $($c.Modified.ToString('o')) to $($now.ToString('o'))"
            Wait-Icon $d 'c6/picture renamed.bin' @(2, 3) 'at the end'
            $after = [int]((Get-Now) - $c.RenamedAt).TotalSeconds
            $secs = ((Get-Now) - $c.T0).TotalSeconds
            Add-Result '6a' $d.Name 'PASS' $secs $title "$after s after the rename: no download, nothing read back, Modified unchanged"
            if ($asked -gt 0) {
                Add-Result '6b' $d.Name 'PASS' $secs $titleB "Drime moved the file's time by itself $asked time(s) in the $after s after the rename; Synclone asked Drime for its content's name, downloaded nothing and read nothing back"
            } else {
                Add-Result '6b' $d.Name 'N/A' $secs $titleB "Drime did not move the file's time in the $after s after the rename (it did on 6 Dec, not in any round since), so there was nothing for Synclone to answer. The engine's answer to it is covered by the tests of D-046 and D-048 against a stand-in that does move it."
            }
        } catch {
            Add-Result '6a' $d.Name 'FAIL' ((Get-Now) - $c.T0).TotalSeconds $title "$($_.Exception.Message)" (Get-FailureContext $d $c.Mark $c.LogFrom 'c6')
            Add-Result '6b' $d.Name 'SKIP' 0 $titleB 'not looked at: 6a failed'
        }
    }
}

# 12. A large file there and back (D-062): free space looked at first;
# written here with its SHA-256; uploaded (timed, with the percentages
# Synclone's service reports); freed up; copied back by File Explorer's
# own copy (the copy dialog's remaining-size figure read through UI
# Automation; not in -Local, which never opens windows); the hash
# compared. Sizes per service, and why: Drime and Google Drive 4097 MB,
# past 4 GiB, where 32-bit byte counts wrap (the owner's 3.9 GB audiobook
# is just under it; both accounts have 10 GB or more free); OneDrive
# 1024 MB, as the account has 5 GB in all, both modes run, and deleted
# files count against it until its recycle bin is emptied; -Local 64 MB.
# -LargeFileMB sets one size for all. Off unless -LargeFile is given.
function Get-LargeFileMB($D) {
    if ($LargeFileMB -gt 0) { return $LargeFileMB }
    if ($script:LocalMode) { return 64 }
    switch ($D.Type) { 'onedrive' { return 1024 } default { return 4097 } }
}

# Free bytes in the drive's cloud, or $null where the service does not say.
function Get-CloudFree($D) {
    $r = Invoke-Rclone @('about', '--json', "$($D.Remote):") 120
    if ($r.Code -ne 0) { return $null }
    try { $j = $r.Out | ConvertFrom-Json; if ($null -ne $j.free) { return [int64]$j.free } } catch { }
    return $null
}

# The figures in File Explorer's copy dialog: every text of its window.
function Get-CopyDialogTexts {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $root = [Windows.Automation.AutomationElement]::RootElement
    $cond = New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ClassNameProperty, 'OperationStatusWindow')
    $out = @()
    foreach ($w in @($root.FindAll([Windows.Automation.TreeScope]::Children, $cond))) {
        # The dialog opens in its short view, which shows only a percentage
        # (the 10 Dec round): "More details" shows the remaining size.
        foreach ($e in @($w.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition))) {
            if ("$($e.Current.Name)".Trim() -ne 'More details') { continue }
            try {
                $pat = $null
                if ($e.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$pat)) { $pat.Expand() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pat)) { $pat.Invoke() }
            } catch { }
        }
        foreach ($e in @($w.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition))) {
            $n = "$($e.Current.Name)".Trim()
            if ($n) { $out += $n }
        }
    }
    return $out
}

# Explorer's "Items remaining" line ("1 (8.00 GB)", in the dialog's
# More details): the count, the size left in bytes, and the text; $null for
# any other text.
function ConvertFrom-ItemsRemaining([string]$Text) {
    if ($Text -notmatch '^\s*(\d+)\s*\(\s*([\d.,]+)\s*([KMGT]?B)\s*\)\s*$') { return $null }
    $n = [double]::Parse(($Matches[2] -replace ',', '.'), [Globalization.CultureInfo]::InvariantCulture)
    $unit = @{ 'B' = 1; 'KB' = 1KB; 'MB' = 1MB; 'GB' = 1GB; 'TB' = 1TB }[$Matches[3].ToUpper()]
    return [pscustomobject]@{ Items = [int]$Matches[1]; Bytes = [int64]($n * $unit); Text = "$($Matches[1]) ($($Matches[2]) $($Matches[3]))" }
}

# Check 12's demand on Explorer's dialog: its progress moved while the
# file was downloading. At least three readings of the size left, each
# smaller than the one before (one reading, or a figure that never
# changes, is a dialog that did not move, or a kit that did not look); at
# least three of them read while Synclone's own download was under way
# (During: Synclone had not reached 100 %), and the first fall read before
# Synclone's progress reached 50 %, so readings in the last seconds of the
# download, or after it, cannot pass by luck (the owner's demand of 11
# Dec, after the dialog was found at 0 % for the whole download).
function Assert-ExplorerMoved($Readings, $Texts) {
    $r = @($Readings)
    $shown = ($r | ForEach-Object {
            $svc = if ($null -ne $_.Service) { "$($_.Service)%" } else { 'not shown' }
            '{0} (Synclone {1}{2})' -f $_.Text, $svc, $(if ($_.During) { '' } else { ', download ended' })
        }) -join ', '
    if ($r.Count -eq 0) { throw "Explorer's dialog: no remaining size read during the copy (texts: $((@($Texts | Select-Object -First 6)) -join ' | '))" }
    if ($r.Count -lt 3) { throw "Explorer's dialog showed its remaining size only $($r.Count) time(s) during the copy ($shown); at least 3 readings, falling, are needed" }
    for ($i = 1; $i -lt $r.Count; $i++) {
        if ($r[$i].Bytes -ge $r[$i - 1].Bytes) { throw "Explorer's remaining size did not fall: $shown" }
    }
    $during = @($r | Where-Object { $_.During })
    if ($during.Count -lt 3) { throw "Explorer's dialog was read only $($during.Count) time(s) while the download was under way, before Synclone reached 100% ($shown); at least 3 falling readings during the download are needed" }
    $firstFall = $r | Select-Object -Skip 1 | Select-Object -First 1
    if (-not $firstFall.During -or $null -eq $firstFall.Service -or $firstFall.Service -ge 50) {
        throw "Explorer's dialog first moved only late in the download, at $($firstFall.Text) (Synclone $(if ($null -ne $firstFall.Service) { "$($firstFall.Service)%" } else { 'not shown' })$(if ($firstFall.During) { '' } else { ', download ended' })); it must move before Synclone reaches 50% ($shown)"
    }
}

# The percentages Synclone's service reports for a file now.
function Get-TransferPercent($D, [string]$Name, [string]$Direction) {
    try {
        foreach ($t in @(Invoke-Rpc 'transfers')) {
            if ($t -and "$($t.name)" -eq $Name -and "$($t.direction)" -eq $Direction -and [int64]$t.drive_id -eq $D.Id) { return [int]$t.percent }
        }
    } catch { }
    return $null
}

function Invoke-Check12 {
    if (-not $LargeFile -and $LargeFileMB -le 0) { return }
    if (-not (Test-Wanted '12')) { return }
    foreach ($d in $script:AllDrives) {
        $mb = Get-LargeFileMB $d
        $size = [int64]$mb * 1024 * 1024
        $title = "A file of $mb MB there and back: upload, free up space, copy back; progress and hash"
        if ($d.Broken) { Add-Result '12' $d.Name 'SKIP' 0 $title "not run: $($d.Broken)"; continue }
        $t0 = Get-Now
        $mark = Get-ActivityMark
        $logFrom = Get-LogLength
        $rel = 'c12/large.bin'
        $back = Join-Path $script:OutDir "large copied back $($d.Id).bin"
        # This drive's own: never the readings of the drive before.
        $readings = $null
        try {
            # Free space first: here, the file, its copy back and room to spare.
            $vol = New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($d.Folder))
            $needHere = 2 * $size + 2GB
            if ($vol.AvailableFreeSpace -lt $needHere) {
                Add-Result '12' $d.Name 'N/A' 0 $title ("this PC has {0:0.0} GB free; the check needs {1:0.0} GB" -f ($vol.AvailableFreeSpace / 1GB), ($needHere / 1GB)); continue
            }
            $free = if ($script:LocalMode) { $null } else { Get-CloudFree $d }
            if ($null -ne $free -and $free -lt ($size + 512MB)) {
                Add-Result '12' $d.Name 'N/A' 0 $title ("the cloud has {0:0.0} GB free; the check needs {1:0.0} GB" -f ($free / 1GB), (($size + 512MB) / 1GB)); continue
            }
            $freeText = if ($null -eq $free) { 'the service does not say its free space' } else { "{0:0.0} GB free in the cloud" -f ($free / 1GB) }
            # Written here, hashed as it is written.
            New-RunFolder $d 'c12'
            $p = Get-LocalPath $d $rel
            $sha = [Security.Cryptography.IncrementalHash]::CreateHash([Security.Cryptography.HashAlgorithmName]::SHA256)
            $fs = [IO.File]::Create($p)
            try {
                $rng = New-Object System.Random(12)
                $block = New-Object byte[] (1024 * 1024)
                for ($i = 0; $i -lt $mb; $i++) { $rng.NextBytes($block); $fs.Write($block, 0, $block.Length); $sha.AppendData($block) }
            } finally { $fs.Dispose() }
            $want = ([BitConverter]::ToString($sha.GetHashAndReset())).Replace('-', '')
            # From here the large file exists: whatever happens next, the
            # cleanup also empties the service's trash of it (through the
            # guard), so a failed run leaves no gigabytes behind.
            if (-not $script:LargeWritten.Contains($d)) { [void]$script:LargeWritten.Add($d) }
            $savedAt = Get-Now
            # Uploaded: timed, with what the service says on the way.
            $upSeen = New-Object System.Collections.ArrayList
            $until = (Get-Now).AddSeconds([Math]::Max(900, $mb * 3) * $script:Scale)
            while (@(Get-Act $d $rel 'upload' $mark).Count -lt 1) {
                if ((Get-Now) -gt $until) { throw "no ""Uploaded"" entry for $rel after $([int]((Get-Now) - $savedAt).TotalSeconds) s" }
                $pc = Get-TransferPercent $d 'large.bin' 'upload'
                if ($null -ne $pc -and ($upSeen.Count -eq 0 -or $upSeen[$upSeen.Count - 1] -ne $pc)) { [void]$upSeen.Add($pc) }
                Start-Sleep -Seconds 2
            }
            $up = @(Get-Act $d $rel 'upload' $mark)[0]
            $upSecs = [Math]::Max(0.1, ([DateTimeOffset]::FromUnixTimeMilliseconds([int64]$up.at).LocalDateTime - $savedAt).TotalSeconds)
            Wait-Until { (Get-CloudFiles $d 'c12')['large.bin'] -eq $size } -TimeoutSec 120 -What "$rel in the cloud with $size bytes" -Detail { Show-Cloud $d 'c12' } -EveryMs 2000
            for ($i = 1; $i -lt $upSeen.Count; $i++) { Assert ($upSeen[$i] -ge $upSeen[$i - 1]) "the upload's progress went backwards: $($upSeen -join ', ')" }
            Assert (@($upSeen | Where-Object { $_ -gt 100 }).Count -eq 0) "the upload's progress passed 100: $($upSeen -join ', ')"
            # Freed up, then copied back.
            Wait-Icon $d $rel @(2, 3) 'after its upload'
            Set-FreeUpSpace $d $rel
            Wait-Until { Test-CloudOnly $d $rel } -TimeoutSec 120 -What 'the file to be cloud-only after Free up space'
            Remove-Item -LiteralPath $back -Force -ErrorAction SilentlyContinue
            $downSeen = New-Object System.Collections.ArrayList
            $dialog = New-Object System.Collections.ArrayList
            # Explorer's "Items remaining" line, e.g. "1 (8.00 GB)": the
            # number of items, then the size still to copy. Each reading
            # that differs from the one before, with the seconds since
            # the copy began.
            $readings = New-Object System.Collections.ArrayList
            # Whether Synclone's own download has ended (reached 100 %, or
            # gone from its list after showing): readings after that are not
            # "during the download".
            $ended = $false
            $copyAt = Get-Now
            if ($script:LocalMode) {
                # No windows in -Local: the same download, by a plain read.
                $job = Start-Job -ScriptBlock { param($a, $b) [IO.File]::Copy($a, $b) } -ArgumentList $p, $back
            } else {
                # File Explorer's own copy, with its dialog.
                $back = Join-Path (Join-Path $script:OutDir 'c12 copy') 'large.bin'
                [void](New-Item -ItemType Directory -Path (Split-Path $back -Parent) -Force)
                Remove-Item -LiteralPath $back -Force -ErrorAction SilentlyContinue
                $job = Start-Job -ScriptBlock {
                    param($a, $dir)
                    $sh = New-Object -ComObject Shell.Application
                    $sh.NameSpace($dir).CopyHere($a, 0)
                    $leaf = Split-Path $a -Leaf
                    # A job has none of the kit's functions: its own stopwatch.
                    $clock = [Diagnostics.Stopwatch]::StartNew()
                    while ($clock.Elapsed.TotalHours -lt 3) {
                        Start-Sleep -Seconds 1
                        $f = Join-Path $dir $leaf
                        if ((Test-Path -LiteralPath $f) -and (Get-Item -LiteralPath $f).Length -eq (Get-Item -LiteralPath $a).Length) {
                            try { $s = [IO.File]::Open($f, 'Open', 'Read', 'None'); $s.Dispose(); break } catch { }
                        }
                    }
                } -ArgumentList $p, (Split-Path $back -Parent)
            }
            $until = (Get-Now).AddSeconds([Math]::Max(900, $mb * 3) * $script:Scale)
            while ($job.State -eq 'Running') {
                if ((Get-Now) -gt $until) { Stop-Job $job; throw "the copy back did not finish in $([int]((Get-Now) - $copyAt).TotalSeconds) s" }
                $pc = Get-TransferPercent $d 'large.bin' 'download'
                if ($null -ne $pc -and ($downSeen.Count -eq 0 -or $downSeen[$downSeen.Count - 1] -ne $pc)) { [void]$downSeen.Add($pc) }
                if ($pc -eq 100 -or ($null -eq $pc -and $downSeen.Count -gt 0)) { $ended = $true }
                if (-not $script:LocalMode) {
                    $texts = @(Get-CopyDialogTexts)
                    # Asked again after the dialog was read: a reading counts
                    # as during the download only if the download had not
                    # ended on either side of it.
                    $pc2 = Get-TransferPercent $d 'large.bin' 'download'
                    if ($pc2 -eq 100 -or ($null -eq $pc2 -and $downSeen.Count -gt 0)) { $ended = $true }
                    foreach ($x in $texts) {
                        if ($x -match '\d' -and -not $dialog.Contains($x)) { [void]$dialog.Add($x) }
                        $r = ConvertFrom-ItemsRemaining $x
                        if ($r -and ($readings.Count -eq 0 -or $readings[$readings.Count - 1].Text -ne $r.Text)) {
                            $r | Add-Member At ((Get-Now) - $copyAt).TotalSeconds
                            $r | Add-Member Service $(if ($null -ne $pc2) { $pc2 } else { $pc })
                            $r | Add-Member During (-not $ended)
                            [void]$readings.Add($r)
                        }
                    }
                }
                Start-Sleep -Milliseconds 1500
            }
            Receive-Job $job -ErrorAction Stop | Out-Null
            Remove-Job $job
            $downSecs = [Math]::Max(0.1, ((Get-Now) - $copyAt).TotalSeconds)
            for ($i = 1; $i -lt $downSeen.Count; $i++) { Assert ($downSeen[$i] -ge $downSeen[$i - 1]) "the download's progress went backwards: $($downSeen -join ', ')" }
            $got = (Get-FileHash -LiteralPath $back -Algorithm SHA256).Hash
            Assert ($got -eq $want) "the copy back differs: SHA-256 $got, written $want"
            if ($script:LocalMode) {
                $explorer = 'Explorer''s dialog not looked at in -Local'
            } else {
                # Explorer's progress must move during the copy: at least
                # three different remaining sizes read before the end, each
                # smaller than the one before (Assert-ExplorerMoved).
                $shown = ($readings | ForEach-Object {
                        '{0} at {1:0} s (Synclone {2}{3})' -f $_.Text, $_.At, $(if ($null -ne $_.Service) { "$($_.Service)%" } else { 'not shown' }), $(if ($_.During) { '' } else { ', download ended' })
                    }) -join ', '
                Assert-ExplorerMoved $readings $dialog
                $explorer = "Explorer's dialog, items remaining (size left): $shown"
            }
            $note = ("{0}; up {1:0} s, {2:0.0} MB/s, service said {3}%; back {4:0} s, {5:0.0} MB/s, service said {6}%; {7}; SHA-256 matches" -f $freeText, $upSecs, ($mb / $upSecs), ($(if ($upSeen.Count) { $upSeen -join ', ' } else { 'nothing (too quick)' })), $downSecs, ($mb / $downSecs), ($(if ($downSeen.Count) { $downSeen -join ', ' } else { 'nothing (too quick)' })), $explorer)
            Add-Result '12' $d.Name 'PASS' ((Get-Now) - $t0).TotalSeconds $title $note
        } catch {
            # Every Explorer reading is kept in the report, failed or not.
            $seenText = if ($readings -and $readings.Count) {
                '; Explorer read: ' + (($readings | ForEach-Object {
                            '{0} at {1:0} s (Synclone {2}{3})' -f $_.Text, $_.At, $(if ($null -ne $_.Service) { "$($_.Service)%" } else { 'not shown' }), $(if ($_.During) { '' } else { ', download ended' })
                        }) -join ', ')
            } else { '' }
            Add-Result '12' $d.Name 'FAIL' ((Get-Now) - $t0).TotalSeconds $title "$($_.Exception.Message)$seenText" (Get-FailureContext $d $mark $logFrom 'c12')
        } finally {
            Remove-Item -LiteralPath $back -Force -ErrorAction SilentlyContinue
        }
    }
}

# After the cleanup: the large files also leave each service's own trash,
# only where the guard allows it (Get-ServiceTrashRefusal: the mark, a
# snapshot recorded as holding only test accounts, and the signed-in
# account recorded for that service; D-064). Elsewhere it is left, and said.
# rclone cannot empty Drime's trash ("doesn't support cleanup"; the 10 Dec
# rounds left 16 GB there). Drime's own API can: only the entries named as
# this run's folder are deleted for good, with the token of the drive's
# sign-in, which is never printed.
function Clear-DrimeTrash($D) {
    try {
        $cfg = Invoke-Rclone @('config', 'dump') 60
        $tok = (($cfg.Out | Out-String) | ConvertFrom-Json).($D.Remote).access_token
        if (-not $tok) { [void]$script:Notes.Add("$($D.Name): no Drime token found; the large file is still in Drime's trash"); return }
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        $h = @{ Authorization = "Bearer $tok"; Accept = 'application/json' }
        $api = 'https://app.drime.cloud/api/v1'
        $list = Invoke-RestMethod -Headers $h -Method Get -Uri "$api/drive/file-entries?deletedOnly=true&perPage=200" -TimeoutSec 60
        $ids = @(@($list.data) | Where-Object { "$($_.name)" -eq $script:RunName } | ForEach-Object { [int64]$_.id })
        if (-not $ids.Count) { [void]$script:Notes.Add("$($D.Name): nothing of this run in Drime's trash"); return }
        $body = @{ entryIds = $ids; deleteForever = $true } | ConvertTo-Json
        $x = Invoke-RestMethod -Headers $h -Method Post -Uri "$api/file-entries/delete" -ContentType 'application/json' -Body $body -TimeoutSec 120
        [void]$script:Notes.Add("$($D.Name): this run's folder deleted for good from Drime's trash ($($x.status); a test account)")
    } catch { [void]$script:Notes.Add("$($D.Name): could not empty this run's folder from Drime's trash: $($_.Exception.Message)") }
}

function Clear-LargeFromServiceTrash {
    foreach ($d in @($script:LargeWritten)) {
        if ($script:LocalMode) { continue }
        # The hard guard (test-accounts.ps1, D-064), asked just before:
        # the mark, the recorded snapshot, and the signed-in account.
        $why = Get-ServiceTrashRefusal $d
        if ($why) { [void]$script:Notes.Add("$($d.Name): the large file is in the service's own trash; the kit did not empty it: $why"); continue }
        if ($d.Type -eq 'drime') { Clear-DrimeTrash $d; continue }
        $r = Invoke-Rclone @('cleanup', "$($d.Remote):") 600
        if ($r.Code -eq 0) { [void]$script:Notes.Add("$($d.Name): the service's own trash emptied after the large file (a test account)") }
        else { [void]$script:Notes.Add("$($d.Name): could not empty the service's own trash: $(Get-LastLine $r.Err)") }
    }
}

# Whether this drive's service trash may be emptied for good: $null, or
# the reason not (test-accounts.ps1, D-064). Every call to empty a
# service's trash asks this first, just before it.
function Get-ServiceTrashRefusal($D) {
    if ($script:LocalMode) { return 'a run with -Local has no service trash' }
    try {
        $m = Invoke-Rclone @('lsf', '--files-only', '--max-depth', '1', '--include', "/$($script:ThrowawayMark)", "$($D.Remote):") 120
        $marked = $m.Code -eq 0 -and @($m.Out -split "`r?`n" | Where-Object { $_.Trim() -eq $script:ThrowawayMark }).Count -eq 1
        $email = $null
        if ($marked -and $script:TestAccountRecord) { $email = Get-SignInEmail $D.Remote $D.Type { param([string[]]$A) Invoke-Rclone $A 120 } }
        return (Get-TrashRefusal -Record $script:TestAccountRecord -Snapshot $Snapshot -Type $D.Type -Email $email -Marked $marked -Local $false)
    } catch { return "the account could not be checked: $($_.Exception.Message)" }
}

# 7. Deletes, there and here, and the Trash's two "selected" buttons.
function Invoke-Check7 {
    $body = Text "a file to delete`r`n"
    Invoke-Check -Id '7a' -Title 'Deleted in the cloud: the copy here goes too' -Stages @(
        { param($D, $S, $V) $S.Folder = 'c7'; $S.Rel = 'c7/deleted there.txt'; Write-RunFile $D $S.Rel $body },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $body.Length $S.Mark
            Wait-Icon $D $S.Rel @(2, 3) 'after its upload'
            Remove-CloudFile $D $S.Rel
            Invoke-Refresh $D
        },
        {
            param($D, $S, $V)
            Wait-Until { -not (Test-RunFile $D $S.Rel) } -TimeoutSec 120 -What 'the file to go from this PC' -Detail { Show-Stuck $D $S.Rel }
            Assert (@(Get-OwnTrash $D $S.Rel).Count -eq 0) "it went into Synclone's Trash, though it was deleted in the cloud"
            $S.Note = "its copy here went to the Windows Recycle Bin"
        }
    )
    Invoke-Check -Id '7b' -Title 'Deleted here: into Synclone''s Trash and still in the cloud; Restore selected; Delete selected removes only that one' -Stages @(
        {
            param($D, $S, $V)
            $S.Folder = 'c7t'
            foreach ($n in 'restore me.txt', 'delete me.txt', 'leave me.txt') { Write-RunFile $D "c7t/$n" $body }
        },
        {
            param($D, $S, $V)
            foreach ($n in 'restore me.txt', 'delete me.txt', 'leave me.txt') { Wait-Uploaded $D "c7t/$n" $body.Length $S.Mark }
            foreach ($n in 'restore me.txt', 'delete me.txt', 'leave me.txt') { Remove-RunFile $D "c7t/$n" }
            $S.DeletedAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Until { @(Get-OwnTrash $D 'c7t').Count -eq 3 } -TimeoutSec 60 -What "three entries in Synclone's Trash" -Detail { "it holds: $((@(Get-OwnTrash $D 'c7t' | ForEach-Object { $_.path })) -join ', ')" }
            Wait-Quiet $S.DeletedAt 10
            $c = Get-CloudFiles $D 'c7t'
            Assert ($c.Count -eq 3) "a local delete changed the cloud: $(Show-Cloud $D 'c7t')"
            $id = { param($n) [int64](@(Get-OwnTrash $D "c7t/$n")[0].id) }
            [void](Invoke-Rpc 'trash.restore' @{ id = (& $id 'restore me.txt') })
            Wait-Until { Test-RunFile $D 'c7t/restore me.txt' } -TimeoutSec 60 -What 'the restored file to be back here'
            $r = Invoke-Rpc 'trash.empty' @{ confirm = $true; ids = @((& $id 'delete me.txt')) } 300
            Assert ([int]$r.deleted -eq 1) "Delete selected reported $($r.deleted) deleted, expected 1"
        },
        {
            param($D, $S, $V)
            Wait-Until { $c = Get-CloudFiles $D 'c7t'; -not $c.ContainsKey('delete me.txt') } -TimeoutSec 90 -What 'the selected file to go from the cloud' -Detail { Show-Cloud $D 'c7t' } -EveryMs 1000
            $c = Get-CloudFiles $D 'c7t'
            Assert ($c.ContainsKey('restore me.txt') -and $c.ContainsKey('leave me.txt')) "more than the selected file went from the cloud: $(Show-Cloud $D 'c7t')"
            $left = @(Get-OwnTrash $D 'c7t' | ForEach-Object { Split-Path "$($_.path)" -Leaf })
            Assert (($left -join '|') -eq 'leave me.txt') "Synclone's Trash should hold only 'leave me.txt' of these; it holds: $($left -join ', ')"
            Assert ((Get-Sha (Read-RunFile $D 'c7t/restore me.txt')) -eq (Get-Sha $body)) 'the restored file does not have its content'
            $S.Note = 'restored 1, deleted 1 from the cloud, 1 left in the Trash'
        }
    )
}

# 10. Issue #31: a file renamed onto the name of a file just deleted, then
# renamed on, all within a second, as a person does it in Explorer.
function Invoke-Check10 {
    $variants = @(
        @{ Key = 'a'; Name = 'Two new files, one deleted, the other renamed onto its name and on: uploaded at its last name' }
        @{ Key = 'b'; Name = 'Two synced files, the same steps, then Empty Trash: one rename in the cloud, the deleted file kept until Empty Trash' }
    )
    Invoke-Check -Id '10' -Title 'A rename onto a name just deleted (#31)' -Variants $variants -Stages @(
        {
            param($D, $S, $V)
            $S.Folder = "c10/$($V.Key)"
            $f = $S.Folder
            $S.Deleted = Text "deleted here ($($V.Key))`r`n"
            $S.Kept = Text "renamed twice ($($V.Key))`r`n"
            New-RunFolder $D "$f/sub"
            # 'a' writes its files in the next stage, right before the
            # renames: written here, they were uploaded while the other
            # drives took their turn, and were no longer new.
            if ($V.Key -eq 'b') {
                Write-RunFile $D "$f/c.txt" $S.Deleted
                Write-RunFile $D "$f/sub/f.txt" $S.Kept
            }
        },
        {
            param($D, $S, $V)
            $f = $S.Folder
            if ($V.Key -eq 'a') {
                Write-RunFile $D "$f/c.txt" $S.Deleted
                Write-RunFile $D "$f/sub/f.txt" $S.Kept
            } else {
                Wait-Uploaded $D "$f/c.txt" $S.Deleted.Length $S.Mark
                Wait-Uploaded $D "$f/sub/f.txt" $S.Kept.Length $S.Mark
                Wait-Icon $D "$f/sub/f.txt" @(2, 3) 'after its upload'
            }
            Remove-RunFile $D "$f/c.txt"
            Rename-RunFile $D "$f/sub/f.txt" "$f/c.txt"
            Rename-RunFile $D "$f/c.txt" "$f/a.txt"
            $S.ActedAt = Get-Now
        },
        {
            param($D, $S, $V)
            $f = $S.Folder
            $kept = Get-Sha $S.Kept
            Wait-Until { $c = Get-CloudFiles $D $f; $c.ContainsKey('a.txt') -and $c['a.txt'] -eq $S.Kept.Length } -TimeoutSec 120 -What "a.txt in the cloud" -Detail { @(Show-Cloud $D $f) + @(Show-Stuck $D "$f/a.txt") } -EveryMs 1000
            Wait-Until { @(Get-RunOps $D $f).Count -eq 0 } -TimeoutSec 60 -What 'no step waiting in the folder' -Detail { Show-Stuck $D $f }
            Wait-Quiet $S.ActedAt 10
            Assert ((Get-CloudSha $D "$f/a.txt") -eq $kept) 'a.txt in the cloud does not hold the renamed file'
            $sub = Get-CloudFiles $D "$f/sub"
            Assert (-not $sub.ContainsKey('f.txt')) "the first name stayed in the cloud: $(Show-Cloud $D "$f/sub")"
            Assert ((Get-Sha (Read-RunFile $D "$f/a.txt")) -eq $kept) 'a.txt here does not hold the renamed file'
            $c = Get-CloudFiles $D $f
            if ($V.Key -eq 'a') {
                Assert (-not $c.ContainsKey('c.txt')) "the deleted new file reached the cloud: $(Show-Cloud $D $f)"
                Assert (@(Get-OwnTrash $D $f).Count -eq 0) "Synclone's Trash holds an entry for a file never uploaded"
                $S.Note = 'a.txt uploaded, nothing else'
                return
            }
            Assert ($c.ContainsKey('c.txt')) "the deleted file left the cloud before Empty Trash: $(Show-Cloud $D $f)"
            $own = @(Get-OwnTrash $D "$f/c.txt")
            Assert ($own.Count -eq 1) "Synclone's Trash should hold c.txt; it holds: $((@(Get-OwnTrash $D $f | ForEach-Object { $_.path })) -join ', ')"
            $r = Invoke-Rpc 'trash.empty' @{ confirm = $true; ids = @([int64]$own[0].id) } 300
            Assert ([int]$r.deleted -eq 1) "Delete selected reported $($r.deleted) deleted, expected 1"
            Wait-Until { -not (Get-CloudFiles $D $f).ContainsKey('c.txt') } -TimeoutSec 90 -What 'c.txt to go from the cloud' -Detail { Show-Cloud $D $f } -EveryMs 1000
            Assert ((Get-CloudSha $D "$f/a.txt") -eq $kept) 'after Empty Trash, a.txt in the cloud does not hold the renamed file'
            $S.Note = 'renamed once in the cloud; c.txt kept until Empty Trash, then only it went'
        }
    )
}

# 8. Between drives; pause; disconnect and connect again.
# 11. Remove a drive and add it again with the same name (D-061). Last,
# as the drive comes back with a new number. Nothing in the cloud may
# change; its folder goes; the same name comes back, with the same account.
$script:Removed = New-Object System.Collections.ArrayList
function Invoke-Check11 {
    Invoke-Check -Id '11' -Title 'Remove the drive and add it again: nothing in the cloud changes, the same name and account come back' -Stages @(
        {
            param($D, $S, $V)
            $S.Rel = 'c11/kept in the cloud.txt'
            $S.Body = Text "kept in the cloud when the drive is removed`r`n"
            Write-RunFile $D $S.Rel $S.Body
        },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $S.Body.Length $S.Mark
            Wait-Until { @(Get-RunOps $D '').Count -eq 0 } -TimeoutSec 180 -What 'the drive to be idle before removing it' -Detail { Show-Stuck $D '' }
            $now = Get-DriveNow $D
            $S.Account = "$($now.account)"
            if (-not $script:LocalMode) { Assert ($S.Account -ne '') "no account is shown for $($D.Name)" }
            # The kit removes only a drive on a folder named _synclone-test
            # (Invoke-Rpc's guard): a whole-cloud drive is checked in the
            # one-folder round.
            if (-not $script:LocalMode -and -not (@($D.CloudFolder -split '/') -contains '_synclone-test')) { $S.NotApplicable = 'a whole-cloud drive: the kit removes only a drive on a folder named _synclone-test (checked in the one-folder round)'; return }
            $p = Invoke-Rpc 'drive.remove_preview' @{ drive_id = $D.Id }
            if ($p.deletes_sign_in) { $S.NotApplicable = 'Remove would delete the sign-in Synclone made, and the kit cannot sign in again (covered by remove_drive.rs against a stand-in)'; return }
            Assert (@($p.unsynced).Count -eq 0) "files not uploaded: $(@($p.unsynced) -join ', ')"
            $S.Cloud = Get-CloudFiles $D ''
            [void]$script:Removed.Add(@{ Remote = $D.Remote; Root = $D.CloudFolder; Name = $D.Name })
            $r = Invoke-Rpc 'drive.remove_for_good' @{ drive_id = $D.Id; keep_unsynced = $false } 600
            $S.Recycled = [int]$r.recycled
            Assert (-not [IO.Directory]::Exists($D.Folder)) "the drive's folder is still there: $($D.Folder)"
            Assert (@(@(Invoke-Rpc 'drive.list') | Where-Object { $_.id -eq $D.Id -or $_.name -eq $D.Name }).Count -eq 0) 'the drive is still in the list'
            $after = Get-CloudFiles $D ''
            $diff = @(Compare-Object @($S.Cloud.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) @($after.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }))
            Assert ($diff.Count -eq 0) "the cloud changed: $(@($diff | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" }) -join '; ')"
            $back = Invoke-Rpc 'drive.connect' @{ remote = $D.Remote; root_path = $D.CloudFolder; name = $D.Name } 300
            Assert ("$($back.name)" -eq $D.Name) "added again as '$($back.name)', not '$($D.Name)'"
            $D.Id = [int64]$back.id
        },
        {
            param($D, $S, $V)
            if ($S.NotApplicable) { return }
            Invoke-Refresh $D
            Wait-Until { Test-RunFile $D $S.Rel } -TimeoutSec 180 -What 'the file to show again after adding the drive back' -Detail { Show-Stuck $D '' }
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq (Get-Sha $S.Body)) 'the file does not have its content after adding the drive back'
            # Kept in $S: a variable set inside Wait-Until's block is gone
            # after it (the 10 Dec round read '' here, the account was shown).
            $S.AccountAfter = ''
            Wait-Until { $S.AccountAfter = "$((Get-DriveNow $D).account)"; $script:LocalMode -or $S.AccountAfter -ne '' } -TimeoutSec 60 -What 'the account to be shown again'
            Assert ($S.AccountAfter -eq $S.Account) "the account shown changed: '$($S.Account)' before, '$($S.AccountAfter)' after"
            $shown = if ($S.Account) { "signed in as $($S.Account)" } else { 'no account (rclone''s own disk)' }
            $S.Note = "$($S.Recycled) downloaded file(s) to the Recycle Bin; cloud unchanged; back as '$($D.Name)', $shown"
        }
    )
}

function Invoke-Check8 {
    if ((Test-Wanted '8a')) {
        $ok = @($script:AllDrives | Where-Object { -not $_.Broken })
        $title = 'Moved to the other drive: arrives there, and stays in the first cloud'
        if ($ok.Count -lt 2) {
            foreach ($d in $script:AllDrives) { Add-Result '8a' $d.Name 'SKIP' 0 $title 'needs two drives' }
        } else {
            $pairs = @(@{ From = $ok[0]; To = $ok[1] }, @{ From = $ok[1]; To = $ok[0] })
            $body = Text "moved from one cloud drive to the other`r`n"
            foreach ($p in $pairs) { $p.T0 = Get-Now; $p.Fail = $null; $p.Mark = Get-ActivityMark; $p.LogFrom = Get-LogLength; $p.Name = "from $($p.From.Name).txt" }
            foreach ($p in $pairs) { try { New-RunFolder $p.To 'c8'; Write-RunFile $p.From "c8/$($p.Name)" $body } catch { $p.Fail = "$($_.Exception.Message)" } }
            foreach ($p in $pairs) {
                if ($p.Fail) { continue }
                try {
                    Wait-Uploaded $p.From "c8/$($p.Name)" $body.Length $p.Mark
                    Wait-Icon $p.From "c8/$($p.Name)" @(2, 3) 'after its upload'
                    [IO.File]::Move((Get-LocalPath $p.From "c8/$($p.Name)"), (Get-LocalPath $p.To "c8/$($p.Name)"))
                    $p.MovedAt = Get-Now
                } catch { $p.Fail = "$($_.Exception.Message)" }
            }
            foreach ($p in $pairs) {
                if (-not $p.Fail) {
                    try {
                        $n = $p.Name
                        Wait-Until { (Get-CloudFiles $p.To 'c8')[$n] -eq $body.Length } -TimeoutSec 120 -What "the file in the cloud of $($p.To.Name)" -Detail { @(Show-Cloud $p.To 'c8') + @(Show-Stuck $p.To "c8/$n") } -EveryMs 1000
                        Wait-Quiet $p.MovedAt 10
                        Assert ((Get-CloudFiles $p.From 'c8')[$n] -eq $body.Length) "it is gone from the cloud of $($p.From.Name)"
                        Assert (@(Get-OwnTrash $p.From "c8/$n").Count -eq 0) "it went into Synclone's Trash on $($p.From.Name)"
                        Wait-Until { Test-RunFile $p.From "c8/$n" } -TimeoutSec 60 -What "the file to show again in $($p.From.Name), as a cloud-only file"
                        Assert ((Get-Sha (Read-RunFile $p.To "c8/$n")) -eq (Get-Sha $body)) 'the moved file does not have its content'
                    } catch { $p.Fail = "$($_.Exception.Message)" }
                }
                $secs = ((Get-Now) - $p.T0).TotalSeconds
                if ($p.Fail) { Add-Result '8a' "$($p.From.Name) >" 'FAIL' $secs $title $p.Fail (@(Get-FailureContext $p.From $p.Mark $p.LogFrom 'c8') + @(Get-FailureContext $p.To $p.Mark $p.LogFrom 'c8')) }
                else { Add-Result '8a' "$($p.From.Name) >" 'PASS' $secs $title "to $($p.To.Name); in both clouds afterwards" }
            }
        }
    }
    $v1 = Text "before the pause`r`n"
    $v2 = Text "edited while the drive was paused`r`n"
    Invoke-Check -Id '8b' -Title 'Pause holds an edit back; Resume sends it' -Stages @(
        { param($D, $S, $V) $S.Folder = 'c8p'; $S.Rel = 'c8p/held back.txt'; Write-RunFile $D $S.Rel $v1 },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $v1.Length $S.Mark
            Suspend-Drive $D
            $S.Mark2 = Get-ActivityMark
            Write-RunFile $D $S.Rel $v2
            $S.EditedAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Quiet $S.EditedAt 20
            $up = @(Get-Act $D $S.Rel 'upload' $S.Mark2)
            Assert ($up.Count -eq 0) 'the edit was uploaded while the drive was paused'
            Assert ((Get-CloudFiles $D 'c8p')['held back.txt'] -eq $v1.Length) "the cloud copy changed while the drive was paused: $(Show-Cloud $D 'c8p')"
            Resume-Drive $D
        },
        {
            param($D, $S, $V)
            Wait-Uploaded $D $S.Rel $v2.Length $S.Mark2
            Assert ((Get-CloudSha $D $S.Rel) -eq (Get-Sha $v2)) 'the cloud copy does not have the edit'
            $S.Note = 'held for 20 s while paused; uploaded after Resume'
        }
    )
    Invoke-Check -Id '8c' -Title 'Disconnect and connect again: resumes with no uploads, downloads or conflicts' -Stages @(
        {
            param($D, $S, $V)
            $S.Folder = 'c8p'
            $S.Rel = 'c8p/held back.txt'
            Assert (Test-RunFile $D $S.Rel) "the file this check uses ($($S.Rel)) is not there"
            Wait-Until { @(Get-RunOps $D '').Count -eq 0 } -TimeoutSec 120 -What 'the drive to be idle before disconnecting' -Detail { Show-Stuck $D '' }
            $S.Before = Get-Sha (Read-RunFile $D $S.Rel)
            $S.Mark2 = Get-ActivityMark
            $script:Disconnected[$D.Id] = $true
            [void](Invoke-Rpc 'drive.remove' @{ drive_id = $D.Id } 300)
            Wait-Until { "$((Get-DriveNow $D).state)" -eq 'disconnected' } -TimeoutSec 60 -What 'the drive to be disconnected'
            Assert (Test-RunFile $D $S.Rel) 'a downloaded file did not stay in the folder after Disconnect'
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq $S.Before) 'a downloaded file changed at Disconnect'
            [void](Invoke-Rpc 'drive.connect' @{ drive_id = $D.Id } 300)
            $script:Disconnected.Remove($D.Id)
        },
        {
            param($D, $S, $V)
            Wait-Until { "$((Get-DriveNow $D).state)" -eq 'connected' } -TimeoutSec 60 -What 'the drive to be connected again'
            Invoke-Refresh $D
            Wait-Until { @(Get-RunOps $D '').Count -eq 0 } -TimeoutSec 180 -What 'the drive to be idle after connecting again' -Detail { Show-Stuck $D '' }
            $S.BackAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Quiet $S.BackAt 15
            $moved = @(Get-Act $D '' @('upload', 'download', 'conflict') $S.Mark2 -WholeDrive)
            Assert ($moved.Count -eq 0) "after connecting again: $((@($moved | Select-Object -First 4 | ForEach-Object { $_.line })) -join ' / ')"
            Assert (@(Get-OwnConflicts $D '').Count -eq 0) 'a conflict appeared after connecting again'
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq $S.Before) 'the file changed over the disconnect'
            $c = Get-CloudFiles $D 'c8p'
            Assert ($c.ContainsKey('held back.txt')) "the cloud copy is gone: $(Show-Cloud $D 'c8p')"
            Wait-Icon $D $S.Rel @(2, 3) 'after connecting again'
            $S.Note = 'no uploads, downloads or conflicts on the whole drive'
        }
    )
    # Renaming a drive: its folder in the Synclone folder is renamed, as in
    # Explorer. The drive takes the folder's name (D-022); the cloud is not
    # touched. Renamed back before the check ends.
    Invoke-Check -Id '8d' -Title 'The drive''s folder renamed: the drive takes the new name, nothing uploaded, downloaded or lost; and back' -Stages @(
        {
            param($D, $S, $V)
            $S.Folder = 'c8p'
            $S.Rel = 'c8p/held back.txt'
            Assert (Test-RunFile $D $S.Rel) "the file this check uses ($($S.Rel)) is not there"
            Wait-Until { @(Get-RunOps $D '').Count -eq 0 } -TimeoutSec 120 -What 'the drive to be idle before its folder is renamed' -Detail { Show-Stuck $D '' }
            $S.Before = Get-Sha (Read-RunFile $D $S.Rel)
            $S.Mark2 = Get-ActivityMark
            # What earlier checks left in the Trash is not this check's.
            $S.TrashBefore = @(Get-OwnTrash $D '' | ForEach-Object { [int64]$_.id })
            $S.OldName = $D.Name
            $S.NewName = "$($D.Name) renamed"
            $S.NewFolder = Join-Path (Split-Path $D.Folder -Parent) $S.NewName
            Assert (-not (Test-Path -LiteralPath $S.NewFolder)) "$($S.NewFolder) exists already"
            $script:Renamed[$D.Id] = @{ From = $S.NewFolder; Back = (Split-Path $D.Folder -Leaf) }
            Rename-Item -LiteralPath $D.Folder -NewName $S.NewName
        },
        {
            param($D, $S, $V)
            Wait-Until { $n = Get-DriveNow $D; "$($n.name)" -eq $S.NewName -and "$($n.folder)".TrimEnd('\') -eq $S.NewFolder } -TimeoutSec 60 -What "the drive to be named '$($S.NewName)' with the folder $($S.NewFolder)" -Detail { $n = Get-DriveNow $D; "now: name '$($n.name)', folder $($n.folder), $($n.state)" }
            $n = Get-DriveNow $D
            Assert ("$($n.state)" -eq 'connected') "the drive is $($n.state) after its folder was renamed"
            Assert ("$($n.cloud_folder)".Trim('/') -eq $D.CloudFolder) "its cloud folder changed from '$($D.CloudFolder)' to '$($n.cloud_folder)'"
            $moved = Join-Path (Join-Path $S.NewFolder $script:RunName) 'c8p\held back.txt'
            Assert (Test-Path -LiteralPath $moved) "the file is not in the renamed folder ($moved)"
            Assert ((Get-Sha ([IO.File]::ReadAllBytes($moved))) -eq $S.Before) 'the file changed when the drive folder was renamed'
            Assert ((Get-CloudFiles $D 'c8p').ContainsKey('held back.txt')) "the cloud copy is gone: $(Show-Cloud $D 'c8p')"
            $S.RenamedAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Quiet $S.RenamedAt 10
            Rename-Item -LiteralPath $S.NewFolder -NewName $script:Renamed[$D.Id].Back
            Wait-Until { $n = Get-DriveNow $D; "$($n.name)" -eq $S.OldName -and "$($n.folder)".TrimEnd('\') -eq $D.Folder.TrimEnd('\') } -TimeoutSec 60 -What "the drive to be named '$($S.OldName)' again" -Detail { $n = Get-DriveNow $D; "now: name '$($n.name)', folder $($n.folder), $($n.state)" }
            $script:Renamed.Remove($D.Id)
            $S.BackAt = Get-Now
        },
        {
            param($D, $S, $V)
            Wait-Until { @(Get-RunOps $D '').Count -eq 0 } -TimeoutSec 120 -What 'the drive to be idle after the renames' -Detail { Show-Stuck $D '' }
            Wait-Quiet $S.BackAt 12
            $n = Get-DriveNow $D
            Assert ("$($n.state)" -eq 'connected') "the drive is $($n.state) after its folder was renamed back"
            $moved = @(Get-Act $D '' @('upload', 'download', 'conflict') $S.Mark2 -WholeDrive)
            Assert ($moved.Count -eq 0) "after the renames: $((@($moved | Select-Object -First 4 | ForEach-Object { $_.line })) -join ' / ')"
            Assert ((Get-Sha (Read-RunFile $D $S.Rel)) -eq $S.Before) 'the file changed over the renames'
            Assert ((Get-CloudFiles $D 'c8p').ContainsKey('held back.txt')) "the cloud copy is gone: $(Show-Cloud $D 'c8p')"
            $new = @(Get-OwnTrash $D '' | Where-Object { $S.TrashBefore -notcontains [int64]$_.id })
            Assert ($new.Count -eq 0) "went to the Trash over the renames: $((@($new | Select-Object -First 4 | ForEach-Object { $_.path })) -join ', ')"
            Wait-Icon $D $S.Rel @(2, 3) 'after the renames'
            $S.Note = "named '$($S.NewName)' and back; no uploads, downloads or conflicts on the whole drive"
        }
    )
}

# ---------------------------------------------------------------------
# After the checks: copies for the report, then cleanup, then check 9.

function Save-Evidence {
    $dir = Join-Path $script:OutDir 'logs'
    [void](New-Item -ItemType Directory -Path $dir -Force)
    try {
        $src = Join-Path $script:StateDir 'logs'
        if (Test-Path -LiteralPath $src) { Copy-Item -Path (Join-Path $src '*') -Destination $dir -Recurse -Force -ErrorAction SilentlyContinue }
        Get-ChildItem -LiteralPath $script:StateDir -Filter 'state.db*' -ErrorAction SilentlyContinue | ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $dir -Force -ErrorAction SilentlyContinue }
        $enc = New-Object System.Text.UTF8Encoding($false)
        foreach ($m in 'status', 'drive.list', 'activity', 'ops', 'trash.list', 'conflicts.list', 'attention') {
            try {
                $p = if ($m -eq 'activity') { @{ limit = 1000 } } elseif ($m -eq 'conflicts.list') { @{ all = $true } } else { @{} }
                [IO.File]::WriteAllText((Join-Path $dir "$m.json"), (ConvertTo-Json @(Invoke-Rpc $m $p) -Depth 8), $enc)
            } catch { }
        }
        $lines = foreach ($e in $script:StatusLog) { "$($e.At.ToString('HH:mm:ss'))  $($e.State)  failed=$($e.Failed) conflicts=$($e.Conflicts) not-synced=$($e.Unsyncable) on-hold=$($e.Held)" }
        [IO.File]::WriteAllLines((Join-Path $dir 'status-during-the-run.txt'), [string[]]@($lines), $enc)
    } catch { [void]$script:Notes.Add("Copying the logs failed: $($_.Exception.Message)") }
}

# What this run sent to the Windows Recycle Bin (files Synclone removed
# here because they were deleted in the cloud): only entries that came from
# a run folder are removed.
function Clear-OwnRecycleBin {
    $removed = 0
    try {
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        $vols = @($script:AllDrives | ForEach-Object { [IO.Path]::GetPathRoot($_.Folder) } | Sort-Object -Unique)
        foreach ($v in $vols) {
            $bin = Join-Path $v ('$Recycle.Bin\' + $sid)
            if (-not (Test-Path -LiteralPath $bin)) { continue }
            foreach ($i in @(Get-ChildItem -LiteralPath $bin -Force -Filter '$I*' -ErrorAction SilentlyContinue)) {
                try {
                    $b = [IO.File]::ReadAllBytes($i.FullName)
                    if ($b.Length -lt 28) { continue }
                    $ver = [BitConverter]::ToInt64($b, 0)
                    if ($ver -eq 2) { $n = [BitConverter]::ToInt32($b, 24); $orig = [Text.Encoding]::Unicode.GetString($b, 28, [Math]::Max(0, [Math]::Min($b.Length - 28, $n * 2))) }
                    else { $orig = [Text.Encoding]::Unicode.GetString($b, 24, $b.Length - 24) }
                    $orig = $orig.Trim([char]0)
                    if (-not (Test-InRunLocal $orig)) { continue }
                    $data = Join-Path $bin ('$R' + $i.Name.Substring(2))
                    if (Test-Path -LiteralPath $data) { Remove-Item -LiteralPath $data -Force -Recurse }
                    Remove-Item -LiteralPath $i.FullName -Force
                    $removed++
                } catch { }
            }
        }
    } catch { }
    return $removed
}

function Restore-Drives {
    foreach ($d in $script:AllDrives) {
        # A drive folder check 8d renamed and could not rename back.
        try {
            $r = $script:Renamed[$d.Id]
            if ($r) {
                if ((Test-Path -LiteralPath $r.From) -and -not (Test-Path -LiteralPath $d.Folder)) {
                    Rename-Item -LiteralPath $r.From -NewName $r.Back
                    Wait-Until { "$((Get-DriveNow $d).name)" -eq $d.Name } -TimeoutSec 60 -What 'the drive to have its own name again'
                }
                $script:Renamed.Remove($d.Id)
            }
        } catch { [void]$script:Notes.Add("$($d.Name): its folder may still be named '$(Split-Path $r.From -Leaf)'; rename it back to '$($r.Back)' in the Synclone folder: $($_.Exception.Message)") }
        try { if ($script:Paused[$d.Id]) { Resume-Drive $d } } catch { [void]$script:Notes.Add("$($d.Name) may still be paused: $($_.Exception.Message)") }
        try {
            if ($script:Disconnected[$d.Id]) { [void](Invoke-Rpc 'drive.connect' @{ drive_id = $d.Id } 300); $script:Disconnected.Remove($d.Id) }
        } catch { [void]$script:Notes.Add("$($d.Name) may still be disconnected (connect it again from the tray): $($_.Exception.Message)") }
    }
}

# Whether the run's folder is on this PC. (Asked of .NET as well: Windows
# PowerShell 5.1 does not see every path longer than 260 characters.)
function Test-RunLocalThere($D) {
    return (Test-Path -LiteralPath $D.RunLocal) -or [IO.Directory]::Exists('\\?\' + $D.RunLocal)
}

# Remove the run's folder here. Paths longer than 260 characters, which
# Remove-Item in Windows PowerShell 5.1 leaves behind (as in the 8 Dec
# run), go with cmd's rd on the long form of the path.
function Remove-RunLocal($D) {
    if (-not (Test-RunLocalThere $D)) { return }
    if (-not (Test-InRunLocal $D.RunLocal)) { throw 'not a run folder' }
    for ($i = 0; $i -lt 5 -and (Test-RunLocalThere $D); $i++) {
        Remove-Item -LiteralPath $D.RunLocal -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-RunLocalThere $D) {
            [void](Start-Tool (Join-Path $env:SystemRoot 'System32\cmd.exe') @('/d', '/c', 'rd', '/s', '/q', ('\\?\' + $D.RunLocal)) 120)
        }
        if (Test-RunLocalThere $D) { Start-Sleep -Milliseconds 800 }
    }
}

# 9. Remove what the run made, then: Up to date, nothing needing attention.
function Invoke-Cleanup {
    $title = 'The run''s folder is gone from this PC, the cloud and the Trash'
    foreach ($d in $script:AllDrives) {
        $t = Get-Now
        if ($KeepRunFolder) { Add-Result '9a' $d.Name 'SKIP' 0 $title "kept for inspection: $($d.RunLocal) and $($script:RunName) in the cloud folder"; continue }
        $left = @()
        try {
            # Conflicts of this run that are still open are marked done, as
            # the Conflicts window's button does.
            foreach ($c in @(Get-OwnConflicts $d '')) { [void](Invoke-Rpc 'conflicts.resolve' @{ id = [int64]$c.id }) }
            Wait-Until { @(Get-RunOps $d '').Count -eq 0 } -TimeoutSec 120 -What 'the drive to be idle before cleaning up' -Detail { Show-Stuck $d '' }
            Remove-RunLocal $d
            # The deletes arrive in Synclone's Trash; "Delete selected from
            # the cloud" on exactly those entries, until none come any more.
            $quietSince = Get-Now
            $rounds = 0
            while (((Get-Now) - $quietSince).TotalSeconds -lt 8 -and $rounds -lt 12) {
                $own = @(Get-OwnTrash $d '')
                if ($own.Count -and @(Get-RunOps $d '').Count -eq 0) {
                    [void](Invoke-Rpc 'trash.empty' @{ confirm = $true; ids = @($own | ForEach-Object { [int64]$_.id }) } 600)
                    $quietSince = Get-Now
                    $rounds++
                }
                Watch-Status
                Start-Sleep -Milliseconds 700
            }
            # What Synclone did not remove (it never knew it, or kept it
            # because it changed): the run's own cloud folder is removed
            # with rclone, and Synclone is told to look.
            $probe = Invoke-Rclone @('lsjson', '--max-depth', '1', (Get-CloudPath $d '')) 120
            $purged = $false
            if ($probe.Code -eq 0) {
                $was = @(try { @($probe.Out | ConvertFrom-Json) | ForEach-Object { $_.Name } } catch { })
                [void]$script:Notes.Add("$($d.Name): after Synclone's Trash was emptied, the run's cloud folder still held $(if ($was.Count) { $was -join ', ' } else { 'nothing listed' }); the kit removed it with rclone.")
                $r = Invoke-Rclone @('purge', (Get-CloudPath $d '')) 300
                if ($r.Code -ne 0 -and $r.Code -ne 3) { $left += "the cloud folder $($script:RunName) could not be removed: $(Get-LastLine $r.Err)" }
                else { $purged = $true }
                Invoke-Refresh $d
            }
            Wait-Until { @(Get-RunOps $d '').Count -eq 0 } -TimeoutSec 120 -What 'the drive to be idle after cleaning up' -Detail { Show-Stuck $d '' }
            # Removing it outside Synclone can leave a one-folder drive's
            # cloud folder empty: Synclone then says the drive shows nothing
            # (D-061), rightly, since files it knew went from the cloud
            # without it. The kit emptied it on purpose and answers as a
            # person would, with "I emptied it".
            # (Answered in Invoke-FinalStatus, which waits for it.)
            if ($purged) { $script:KitEmptied[[int64]$d.Id] = $d.Name }
        } catch { $left += "$($_.Exception.Message)" }
        # Looked at whatever happened above (in the 8 Dec run a step before
        # this failed, the folder stayed on both sides and the report did
        # not say so): the run's folder must be gone here and in the cloud.
        try { Remove-RunLocal $d } catch { $left += "$($_.Exception.Message)" }
        try {
            if (Test-RunLocalThere $d) { $left += "NOT CLEANED UP: the folder $($d.RunLocal) is still on this PC" }
            $probe = Invoke-Rclone @('lsjson', '--max-depth', '1', (Get-CloudPath $d '')) 120
            if ($probe.Code -eq 0) { $left += "NOT CLEANED UP: the folder $($script:RunName) is still in the cloud folder of $($d.Name)" }
            elseif ($probe.Code -ne 3) { $left += "could not ask the cloud whether $($script:RunName) is gone from $($d.Name): $(Get-LastLine $probe.Err)" }
            $own = @(Get-OwnTrash $d '')
            if ($own.Count) { $left += "$($own.Count) of this run's items are still in Synclone's Trash (delete or restore them there): $((@($own | Select-Object -First 3 | ForEach-Object { $_.path })) -join ', ')" }
        } catch { $left += "$($_.Exception.Message)" }
        if ($left.Count) { Add-Result '9a' $d.Name 'FAIL' ((Get-Now) - $t).TotalSeconds $title ($left -join '; ') }
        else { Add-Result '9a' $d.Name 'PASS' ((Get-Now) - $t).TotalSeconds $title 'looked: not on this PC, not in the cloud folder, not in Synclone''s Trash (deleted items are in the service''s own trash, where it has one)' }
    }
    $n = Clear-OwnRecycleBin
    if ($n) { [void]$script:Notes.Add("Removed $n of this run's files from the Windows Recycle Bin (files Synclone put there when they were deleted in the cloud).") }
    # Entries in the Trash that were there before the run are untouched.
    $now = @(@(Invoke-Rpc 'trash.list') | ForEach-Object { [int64]$_.id })
    $gone = @($script:TrashBefore | Where-Object { $now -notcontains $_ })
    if ($gone.Count) { [void]$script:Notes.Add("WARNING: $($gone.Count) Trash entries from before the run are no longer listed.") }
}

# A drive whose cloud folder the kit emptied with rclone (Invoke-Cleanup):
# Synclone's "shows nothing in the cloud" for it is answered with "I emptied
# it", once, and said in the report's notes.
$script:KitEmptied = @{}
function Confirm-KitEmptied {
    if (-not $script:KitEmptied.Count) { return }
    foreach ($it in @(@((Invoke-Rpc 'attention').items) | Where-Object { $_.kind -eq 'empty' })) {
        $id = [int64]$it.drive_id
        if (-not $script:KitEmptied.ContainsKey($id)) { continue }
        [void](Invoke-Rpc 'drive.emptied_ok' @{ drive_id = $id })
        [void]$script:Notes.Add("$($script:KitEmptied[$id]): Synclone said ""$($it.title)"" after the kit removed the run's folder outside it; the kit answered ""I emptied it"".")
        $script:KitEmptied.Remove($id)
    }
}

function Invoke-FinalStatus {
    $t = Get-Now
    $title = 'At the end: "Up to date", nothing needing attention'
    try {
        Wait-Until {
            Confirm-KitEmptied
            "$((Get-Status).state)" -eq 'Up to date'
        } -TimeoutSec 120 -What 'the status to be "Up to date"' -Detail {
            $s = Get-Status
            $a = @((Invoke-Rpc 'attention').items | ForEach-Object { "$($_.title)" })
            @("it says ""$($s.state)"" (waiting: $($s.pending), failed: $($s.failed), conflicts: $($s.conflicts), not synced: $($s.unsyncable))") + $a
        }
        $s = Get-Status
        $items = @((Invoke-Rpc 'attention').items)
        Assert ($items.Count -eq 0) "something needs attention: $((@($items | ForEach-Object { $_.title })) -join ' / ')"
        Add-Result '9b' '(all drives)' 'PASS' ((Get-Now) - $t).TotalSeconds $title "Trash ($($s.trash.count)), Conflicts ($($s.conflicts))"
    } catch {
        Add-Result '9b' '(all drives)' 'FAIL' ((Get-Now) - $t).TotalSeconds $title "$($_.Exception.Message)"
    }
}

# -CleanUpEarlierRuns: the run folders at the top of each test drive's
# cloud folder that an earlier run left (named as the kit names a run's
# folder, and only those), each removed by Invoke-Cleanup as if it were
# this run's, then the service's own trash emptied of it through the guard
# (Clear-LargeFromServiceTrash, D-064). Returns how many could not be removed.
function Invoke-CleanupEarlier {
    $left = 0
    $drives = @($script:AllDrives)
    $script:TrashBefore = @(@(Invoke-Rpc 'trash.list') | ForEach-Object { [int64]$_.id })
    foreach ($d in $drives) {
        $base = "$($d.Remote):"
        if ($d.CloudFolder) { $base += "$($d.CloudFolder)/" }
        $r = Invoke-Rclone @('lsf', '--dirs-only', '--max-depth', '1', $base) 120
        if ($r.Code -ne 0) { Say "$($d.Name): could not list the cloud folder: $(Get-LastLine $r.Err)"; $left++; continue }
        $names = @($r.Out -split "`r?`n" | ForEach-Object { $_.Trim().TrimEnd('/') } | Where-Object { $_ -match $script:RunNamePattern })
        if (-not $names.Count) { Say "$($d.Name): no run folder left by an earlier run"; continue }
        foreach ($n in $names) {
            Say "$($d.Name): $n was left by an earlier run; removing it"
            $script:RunName = $n
            $d.RunLocal = Join-Path $d.Folder $n
            $script:AllDrives = New-Object System.Collections.ArrayList
            [void]$script:AllDrives.Add($d)
            $script:LargeWritten = New-Object System.Collections.ArrayList
            [void]$script:LargeWritten.Add($d)
            $before = $script:Results.Count
            Invoke-Cleanup
            Clear-LargeFromServiceTrash
            $left += @($script:Results | Select-Object -Skip $before | Where-Object { $_.Status -ne 'PASS' }).Count
        }
    }
    $script:AllDrives = New-Object System.Collections.ArrayList
    foreach ($d in $drives) { [void]$script:AllDrives.Add($d) }
    if ($script:KitEmptied.Count) { Invoke-FinalStatus }
    foreach ($n in $script:Notes) { Say "  - $n" }
    return $left
}

# ---------------------------------------------------------------------
# -PrepareManual / -RemoveManual: the files the manual checks start from
# (docs/RETEST_MANUAL.md), each in the state its step needs.

function New-Picture([string]$Label) {
    Add-Type -AssemblyName System.Drawing
    $bmp = New-Object System.Drawing.Bitmap 1280, 800
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.Clear([System.Drawing.Color]::FromArgb(40, 90, 160))
        $rng = New-Object System.Random(5)
        for ($i = 0; $i -lt 60; $i++) {
            $brush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb($rng.Next(256), $rng.Next(256), $rng.Next(256)))
            $g.FillEllipse($brush, $rng.Next(1280), $rng.Next(800), 80 + $rng.Next(200), 80 + $rng.Next(200))
            $brush.Dispose()
        }
        $font = New-Object System.Drawing.Font 'Segoe UI', 44
        $g.DrawString($Label, $font, [System.Drawing.Brushes]::White, 40, 40)
        $font.Dispose()
        $ms = New-Object System.IO.MemoryStream
        $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
        return , $ms.ToArray()
    } finally { $g.Dispose(); $bmp.Dispose() }
}

function Invoke-PrepareManual {
    $files = @(
        @{ Name = 'home picture.png'; Bytes = (New-Picture 'Synclone manual check: Home'); State = 'cloud' }
        @{ Name = 'zip one.txt'; Bytes = (Text "The first file to zip. If you can read this inside the zip, it worked.`r`n"); State = 'cloud' }
        @{ Name = 'zip two.txt'; Bytes = (Text "The second file to zip.`r`n"); State = 'cloud' }
        @{ Name = 'zip picture.png'; Bytes = (New-Picture 'Synclone manual check: zip'); State = 'cloud' }
        @{ Name = 'compress to.txt'; Bytes = (Text "For Windows 11's own Compress to > ZIP file.`r`n"); State = 'cloud' }
        @{ Name = 'look cloud only.txt'; Bytes = (Text "This one should show the cloud icon.`r`n"); State = 'cloud' }
        @{ Name = 'look on this device.txt'; Bytes = (Text "This one should show the outlined check.`r`n"); State = 'device' }
        @{ Name = 'look always kept.txt'; Bytes = (Text "This one should show the solid check.`r`n"); State = 'kept' }
        @{ Name = 'editor same size.txt'; Bytes = (Text 'cloud edit here'); State = 'device'; Drime = $true }
        @{ Name = 'editor conflict.txt'; Bytes = (Text 'cloud edit here'); State = 'device'; Drime = $true }
    )
    $bad = 0
    foreach ($d in $script:AllDrives) {
        if ($d.Broken) { Say "$($d.Name): not prepared: $($d.Broken)"; $bad++; continue }
        try {
            $mine = @($files | Where-Object { -not $_.Drime -or $d.Type -eq 'drime' -or $script:LocalMode })
            $mark = Get-ActivityMark
            foreach ($f in $mine) { if (-not (Test-RunFile $d $f.Name)) { Write-RunFile $d $f.Name $f.Bytes } }
            foreach ($f in $mine) {
                Wait-Until { (Get-CloudFiles $d '')[$f.Name] -eq $f.Bytes.Length -and @(Get-RunOps $d $f.Name).Count -eq 0 } -TimeoutSec 180 -What "$($f.Name) in the cloud" -Detail { Show-Stuck $d $f.Name } -EveryMs 1000
                Wait-Icon $d $f.Name @(1, 2, 3) 'after its upload'
            }
            foreach ($f in $mine) {
                if ($f.State -eq 'cloud') { Set-FreeUpSpace $d $f.Name }
                elseif ($f.State -eq 'device') {
                    # A file an earlier run left in the cloud is here as
                    # cloud-only and was not written again above: opening
                    # it brings it to this device, as a person would
                    # (OneDrive's whole cloud, 10 Dec: the step waited 45 s
                    # for an outlined check nothing was going to give).
                    if ((Get-Icon $d $f.Name) -eq 1) { [void](Read-RunFile $d $f.Name) }
                }
                elseif ($f.State -eq 'kept') {
                    $r = Start-Tool (Join-Path $env:SystemRoot 'System32\attrib.exe') @('+P', '-U', (Get-LocalPath $d $f.Name)) 60
                    if ($r.Code -ne 0 -or $r.Out.Trim()) { throw "Always keep on this device on $($f.Name) was refused: $($r.Out.Trim())" }
                }
            }
            foreach ($f in $mine) {
                $want = switch ($f.State) { 'cloud' { 1 } 'kept' { 3 } default { 2 } }
                Wait-Icon $d $f.Name @($want) 'for the manual checks'
            }
            Write-Host ''
            Write-Host "$($d.Name): ready in $($d.RunLocal)"
            Write-Host "  cloud icon:      $((@($mine | Where-Object { $_.State -eq 'cloud' } | ForEach-Object { $_.Name })) -join ', ')"
            Write-Host "  outlined check:  $((@($mine | Where-Object { $_.State -eq 'device' } | ForEach-Object { $_.Name })) -join ', ')"
            Write-Host "  solid check:     $((@($mine | Where-Object { $_.State -eq 'kept' } | ForEach-Object { $_.Name })) -join ', ')"
        } catch { Say "$($d.Name): NOT ready: $(Get-ErrorText $_)"; $bad++ }
    }
    Write-Host ''
    Write-Host 'Now follow the manual page (MANUAL-CHECKS.md). When you are done: retest.ps1 -RemoveManual'
    return $bad
}

# The machine's offset from UTC, as "+01:00": its clock and this PC's
# differ by the time zone only (the runner checks the two in UTC).
function Get-UtcOffset([datetime]$At) {
    $o = [TimeZoneInfo]::Local.GetUtcOffset($At)
    return "$(if ($o -lt [TimeSpan]::Zero) { '-' } else { '+' })$($o.Duration().ToString('hh\:mm'))"
}

function Write-Report {
    $pass = @($script:Results | Where-Object { $_.Status -eq 'PASS' }).Count
    $fail = @($script:Results | Where-Object { $_.Status -eq 'FAIL' }).Count
    $skip = @($script:Results | Where-Object { $_.Status -eq 'SKIP' }).Count
    $inc = @($script:Results | Where-Object { $_.Status -eq 'INCONCLUSIVE' }).Count
    $na = @($script:Results | Where-Object { $_.Status -eq 'N/A' }).Count
    $took = (Get-Now) - $script:Started
    $out = New-Object System.Collections.ArrayList
    [void]$out.Add("Synclone retest report (kit $($script:KitVersion))")
    [void]$out.Add("Run $($script:RunName), started $($script:Started.ToString('yyyy-MM-dd HH:mm:ss')) this computer's time (UTC$(Get-UtcOffset $script:Started)), took $([int]$took.TotalMinutes) min $($took.Seconds) s")
    [void]$out.Add($(if ($script:LocalMode) { 'Mode: LOCAL TEST DRIVES (rclone''s local backend, a developer build; no cloud account)' } else { 'Mode: the installed Synclone and its connected test drives' }))
    foreach ($l in $script:BuildLines) { [void]$out.Add($l) }
    $opts = @()
    if ($LargeFileMB -gt 0) { $opts += "large file $LargeFileMB MB" } elseif ($LargeFile) { $opts += 'large file (sizes per service)' }
    if ($KeepRunFolder) { $opts += 'run folder kept' }
    if ($script:Only) { $opts += "only checks $($script:Only -join ', ')" }
    if ($opts.Count) { [void]$out.Add("Options: $($opts -join '; ')") }
    [void]$out.Add('')
    [void]$out.Add("RESULT: $(if ($fail) { 'FAILED' } elseif ($inc) { 'PASSED, WITH CHECKS THAT SHOWED NOTHING' } else { 'PASSED' }): $pass passed, $fail failed, $inc inconclusive, $skip skipped, $na not applicable")
    if ($na) { [void]$out.Add('N/A (not applicable): what the check is about is something the service does by itself, and it did not do it in this run; the reason says why that is not a fault.') }
    if ($inc) { [void]$out.Add('INCONCLUSIVE: the check ran without a fault, but what it is about did not happen in this run, so it shows nothing either way. Not counted as passed.') }
    [void]$out.Add('')
    foreach ($r in $script:Results) {
        [void]$out.Add(("{0,-4}  {1,-3} {2,-24} {3,6:0.0}s  {4}" -f $r.Status, $r.Id, $r.Drive, $r.Seconds, $r.Title))
        if ($r.Reason) { [void]$out.Add("      $(if ($r.Status -eq 'FAIL') { 'WHY: ' } elseif ($r.Status -eq 'INCONCLUSIVE') { 'DID NOT HAPPEN: ' } else { '' })$($r.Reason)") }
        foreach ($c in @($r.Context)) { if ($c) { [void]$out.Add("        $c") } }
    }
    if (-not $PrepareManual -and -not $RemoveManual -and $script:AllDrives) {
        [void]$out.Add('')
        [void]$out.Add('Requests to each cloud during this run (one request to rclone may be several to the service):')
        foreach ($l in @(Get-CallLines)) { [void]$out.Add($l) }
    }
    if ($script:Notes.Count) {
        [void]$out.Add('')
        [void]$out.Add('Notes:')
        foreach ($n in $script:Notes) { [void]$out.Add("- $n") }
    }
    [void]$out.Add('')
    [void]$out.Add("Logs and database copies: $(Join-Path $script:OutDir 'logs.zip')")
    $path = Join-Path $script:OutDir 'report.txt'
    [IO.File]::WriteAllLines($path, [string[]]@($out), (New-Object System.Text.UTF8Encoding($true)))
    return @{ Path = $path; Fail = $fail; Lines = $out }
}

# ---------------------------------------------------------------------

$exit = 2
if ($CleanUpEarlierRuns) {
    try {
        Initialize-Run
        $exit = [int]((Invoke-CleanupEarlier) -gt 0)
    } catch {
        Write-Host "Stopped: $(Get-ErrorText $_)"
        $exit = 1
    } finally {
        if ($script:OutDir -and (Test-Path -LiteralPath $script:OutDir)) { Remove-Item -LiteralPath $script:OutDir -Recurse -Force -ErrorAction SilentlyContinue }
    }
    exit $exit
}
if ($PrepareManual -or $RemoveManual) {
    # Not a retest run: no checks, no report.
    try {
        Initialize-Run
        if ($PrepareManual) {
            foreach ($d in $script:AllDrives) { [void](New-Item -ItemType Directory -Path $d.RunLocal -Force) }
            $exit = [int]((Invoke-PrepareManual) -gt 0)
        } else {
            Invoke-Cleanup
            Clear-LargeFromServiceTrash
            $exit = [int](@($script:Results | Where-Object { $_.Status -eq 'FAIL' }).Count -gt 0)
        }
    } catch {
        Write-Host "Stopped: $(Get-ErrorText $_)"
        $exit = 1
    } finally {
        if ($script:OutDir -and (Test-Path -LiteralPath $script:OutDir)) { Remove-Item -LiteralPath $script:OutDir -Recurse -Force -ErrorAction SilentlyContinue }
        if ($script:LocalMode) { Stop-LocalService }
    }
    exit $exit
}
try {
    Initialize-Run
    $script:BuildLines = @(Get-BuildLines)
    foreach ($l in $script:BuildLines) { Say $l }
    Say "Run folder: $($script:RunName) in each drive. Report: $($script:OutDir)"
    Invoke-Preflight
    $script:CallsBefore = Get-ServiceCalls
    Start-Check6
    Invoke-Check1
    Invoke-Check2
    Invoke-Check3
    Invoke-Check4
    Invoke-Check5
    Invoke-Check7
    Invoke-Check8
    Invoke-Check10
    Invoke-Check12
    Invoke-Check11
    Complete-Check6
} catch {
    Add-Result '-' '(the kit)' 'FAIL' 0 'The run stopped early' (Get-ErrorText $_)
} finally {
    try {
        if ($script:AllDrives) {
            Restore-Drives
            Save-Evidence
            try { Invoke-Cleanup; Clear-LargeFromServiceTrash; Invoke-FinalStatus } catch { Add-Result '9' '(the kit)' 'FAIL' 0 'Cleanup' (Get-ErrorText $_) }
        }
        if ($script:OutDir -and (Test-Path -LiteralPath $script:OutDir)) {
            if (-not $script:BuildLines) { $script:BuildLines = @() }
            $tmp = Join-Path $script:OutDir 'tmp'
            if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
            $logs = Join-Path $script:OutDir 'logs'
            if (Test-Path -LiteralPath $logs) {
                try {
                    Compress-Archive -Path (Join-Path $logs '*') -DestinationPath (Join-Path $script:OutDir 'logs.zip') -Force
                    Remove-Item -LiteralPath $logs -Recurse -Force -ErrorAction SilentlyContinue
                } catch { [void]$script:Notes.Add("Could not zip the logs; they are in $logs ($($_.Exception.Message))") }
            }
            $rep = Write-Report
            Write-Host ''
            foreach ($l in $rep.Lines) { Write-Host $l }
            Write-Host ''
            Write-Host "Report: $($rep.Path)"
            $exit = if ($rep.Fail -eq 0 -and $script:Results.Count -gt 0) { 0 } else { 1 }
        }
    } finally {
        if ($script:LocalMode) { Stop-LocalService }
    }
}
exit $exit
