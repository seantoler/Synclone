<#
.SYNOPSIS
  The part of the test-machine runner that runs inside the machine, on the
  tester account's own desktop (vm-run.ps1 starts it there; DECISIONS.md
  D-054). Not for use by hand.

.DESCRIPTION
  One step per call:
    install   installs the given installer silently and waits for Synclone
    mark      writes the mark of an account made for testing at the top of
              every signed-in cloud, and makes the folder _synclone-test
    connect   makes the test drives for the mode asked for, with the
              sign-ins the machine already has (no browser)
    state     prints the build and the drives
    accounts  prints, per signed-in cloud, the SHA-256 of the email address
              the service names for it (never the address): for
              vm-run.ps1 -RecordTestAccounts (test-accounts.ps1, D-064)

  It talks to Synclone through the service's own interface and to the
  clouds through the rclone Synclone ships. It never reads or prints a
  sign-in.
#>
param(
    [Parameter(Mandatory = $true)][ValidateSet('install', 'mark', 'connect', 'state', 'accounts')][string]$Step,
    [string]$Setup,
    [ValidateSet('Folder', 'WholeCloud')][string]$Mode = 'Folder'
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
$script:TestFolder = '_synclone-test'
$script:ThrowawayMark = 'synclone-throwaway-account.txt'

function Ask([string]$method, $params, [int]$timeoutSec = 120) {
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', "synclone-$($env:USERNAME -replace '[^A-Za-z0-9_\-]', '')", [System.IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(5000)
        if ($null -eq $params) { $params = @{} }
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ jsonrpc = '2.0'; id = 1; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 8) + "`n")
        $pipe.Write($bytes, 0, $bytes.Length); $pipe.Flush()
        $reader = New-Object System.IO.StreamReader($pipe, [Text.Encoding]::UTF8)
        while ($true) {
            $task = $reader.ReadLineAsync()
            if (-not $task.Wait($timeoutSec * 1000)) { throw "no answer to $method in $timeoutSec s" }
            $line = $task.Result
            if ($null -eq $line) { throw "no answer to $method" }
            $msg = $line | ConvertFrom-Json
            if ($msg.method -eq 'event') { continue }
            if ($msg.error) { throw "${method}: $($msg.error.message)" }
            return $msg.result
        }
    } finally { $pipe.Dispose() }
}

function Get-ProgramFolder {
    foreach ($p in @((Join-Path $env:LOCALAPPDATA 'Programs\Synclone'), (Join-Path $env:ProgramFiles 'Synclone'))) {
        if (Test-Path -LiteralPath (Join-Path $p 'Synclone.exe')) { return $p }
    }
    return $null
}

function Wait-Service([int]$Seconds = 150) {
    $until = (Get-Now).AddSeconds($Seconds)
    while ($true) {
        try { return (Ask 'status' @{} 20) } catch {
            if ((Get-Now) -gt $until) { throw "Synclone did not answer in $Seconds s: $($_.Exception.Message)" }
            Start-Sleep -Seconds 2
        }
    }
}

# rclone, with a limit it cannot outstay: a cloud that refuses every call
# kept "mkdir" busy for a quarter of an hour (OneDrive, 10 Dec).
function Invoke-Cloud([string[]]$Arguments, [int]$Seconds = 120) {
    $exe = Join-Path (Get-ProgramFolder) 'rclone.exe'
    $all = $Arguments + @('--retries', '2', '--low-level-retries', '3', '--contimeout', '20s', '--timeout', '60s')
    $line = ($all | ForEach-Object { if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ } }) -join ' '
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe; $psi.Arguments = $line
    $psi.UseShellExecute = $false; $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true; $psi.RedirectStandardInput = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $p.StandardInput.Close()
    $so = $p.StandardOutput.ReadToEndAsync(); $se = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit($Seconds * 1000)) {
        try { $p.Kill() } catch { }
        return @{ Code = -1; Out = @("no answer from the cloud in $Seconds s") }
    }
    [void]$so.Wait(5000); [void]$se.Wait(5000)
    $text = @("$($so.Result)" -split "`r?`n") + @("$($se.Result)" -split "`r?`n")
    return @{ Code = $p.ExitCode; Out = @($text | Where-Object { $_ }) }
}

# The sign-ins this account has: rclone's name and kind for each. No more
# than that is read.
function Get-SignIns {
    $r = Invoke-Cloud @('listremotes', '--long')
    if ($r.Code -ne 0) { throw "could not list the sign-ins: $($r.Out -join ' ')" }
    $script:Kinds = @{}
    $names = @()
    foreach ($l in $r.Out) {
        if ($l -match '^\s*([^:]+):\s*(\S+)\s*$') { $names += $Matches[1]; $script:Kinds[$Matches[1]] = $Matches[2] }
    }
    return $names
}

function Show-State {
    $s = Ask 'status' @{}
    "Build: $($s.app) $($s.version), commit $($s.commit); status: $($s.state)"
    foreach ($d in @(Ask 'drive.list' @{})) { "Drive: $($d.name) [$($d.type), sign-in $($d.remote), cloud folder '$($d.cloud_folder)'] $($d.state)$(if ($d.attention) { ", attention: $($d.attention)" })" }
}

switch ($Step) {
    'accounts' {
        . (Join-Path $PSScriptRoot 'test-accounts.ps1')
        foreach ($r in Get-SignIns) {
            $e = Get-SignInEmail $r $script:Kinds[$r] { param([string[]]$A) Invoke-Cloud $A 120 }
            if ($e) { "ACCOUNT $($script:Kinds[$r]) $(Get-AccountHash $e)" } else { "${r}: the service named no email address" }
        }
    }
    'install' {
        if (-not (Test-Path -LiteralPath $Setup)) { throw "no installer at $Setup" }
        $sig = Get-AuthenticodeSignature -LiteralPath $Setup
        "Installer: $(Split-Path $Setup -Leaf), $((Get-Item -LiteralPath $Setup).Length) bytes, SHA-256 $((Get-FileHash -LiteralPath $Setup -Algorithm SHA256).Hash.ToLower())"
        "Signature: $(if ($sig.Status -eq 'Valid') { "signed by $($sig.SignerCertificate.Subject)" } else { "not signed ($($sig.Status))" })"
        $p = Start-Process -FilePath $Setup -ArgumentList '/S' -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "the installer ended with code $($p.ExitCode)" }
        $prog = Get-ProgramFolder
        if (-not $prog) { throw 'the installer ended well, and Synclone.exe is nowhere it installs to' }
        Start-Sleep -Seconds 3
        if (-not (Get-Process Synclone -ErrorAction SilentlyContinue)) { Start-Process (Join-Path $prog 'Synclone.exe') }
        [void](Wait-Service)
        Show-State
    }
    'mark' {
        [void](Wait-Service)
        # Copied from a file: text piped into rclone was never taken by
        # Drime (the step hung, 10 Dec).
        $file = Join-Path ([IO.Path]::GetTempPath()) $script:ThrowawayMark
        [IO.File]::WriteAllText($file, "This account was made only for testing Synclone. Everything in it may be created, changed and deleted by the test kit (retest.ps1 -WholeCloud).`r`n")
        foreach ($r in Get-SignIns) {
            $a = Invoke-Cloud @('copyto', $file, "${r}:$($script:ThrowawayMark)")
            $b = Invoke-Cloud @('mkdir', "${r}:$($script:TestFolder)")
            "${r}: mark $(if ($a.Code -eq 0) { 'written' } else { "NOT written: $($a.Out -join ' ')" }); folder $($script:TestFolder) $(if ($b.Code -eq 0) { 'there' } else { "NOT made: $($b.Out -join ' ')" })"
            if ($a.Code -ne 0 -or $b.Code -ne 0) { $script:Bad = $true }
        }
        Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue
        if ($script:Bad) { exit 1 }
    }
    'connect' {
        [void](Wait-Service)
        $signIns = @(Get-SignIns)
        if (-not $signIns.Count) { throw 'this account has no cloud sign-ins; a browser sign-in is needed first (see scripts/retest/README.md, "Refreshing the snapshots")' }
        $want = if ($Mode -eq 'WholeCloud') { '' } else { $script:TestFolder }
        foreach ($r in $signIns) {
            $mine = @(Ask 'drive.list' @{} | Where-Object { $_.remote -eq $r })
            $have = @($mine | Where-Object { "$($_.cloud_folder)".Trim('/') -eq $want -and $_.state -eq 'connected' })
            if ($have.Count) { "${r}: '$($have[0].name)' is already connected"; continue }
            # Two drives may not show the same part of a cloud: what is in
            # the way goes first. Disconnecting changes nothing in the cloud.
            foreach ($d in $mine) {
                [void](Ask 'drive.remove' @{ drive_id = $d.id; forget = $true } 300)
                "${r}: removed the drive '$($d.name)' (cloud folder '$($d.cloud_folder)') from Synclone"
            }
            if ($want) {
                $m = Invoke-Cloud @('mkdir', "${r}:$want")
                if ($m.Code -ne 0) { "${r}: could NOT make the folder $want in the cloud: $($m.Out -join ' ')"; $script:Bad = $true; continue }
            }
            $service = "$((Ask 'drive.suggest_name' @{ type = $script:Kinds[$r] }).name)"
            if (-not $service) { $service = $r }
            # "OneDrive_synclone-test": the folder's name brings its own underscore.
            $name = "$service$want"
            try {
                $d = Ask 'drive.connect' @{ remote = "${r}:$want"; name = $name } 300
                "${r}: connected '$($d.name)' on $(if ($want) { "the cloud folder $want" } else { 'the whole cloud' })"
            } catch { "${r}: could NOT connect: $($_.Exception.Message)"; $script:Bad = $true }
        }
        Start-Sleep -Seconds 5
        Show-State
        if ($script:Bad) { exit 1 }
    }
    'state' {
        [void](Wait-Service)
        Show-State
    }
}
