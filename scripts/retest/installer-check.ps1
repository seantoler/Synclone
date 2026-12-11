<#
.SYNOPSIS
  The installer paths a script can walk in the test account without
  administrator rights: the new build installed over the running copy, and
  (with -AlsoUninstall) uninstalled keeping its settings and installed again.

.DESCRIPTION
  Part of the retest kit (D-049). Run it in the test account, in Windows
  PowerShell, not as administrator, with Synclone installed "Just for me"
  and running. It starts the installer and the uninstaller the way a person
  does and presses their buttons with window messages, changing nothing on
  any page (the helpers are in installer-gui.ps1, the ones the release
  workflow uses).

  It asks Synclone only three read-only questions (status, drives,
  settings). It deletes nothing itself: what goes is what the uninstaller
  removes with its box NOT ticked, which keeps settings, sync history, the
  Synclone folder and the cloud sign-ins.

  It does not walk: a copy installed for everyone (the administrator
  prompt), the uninstaller with "Also delete settings and sync history"
  ticked (that ends the test setup), or the browser's download warning.
  Those are on the manual page.

  I1  The installer is signed and is the same version or newer.
  I2  Before: Synclone runs, installed just for this account.
  I3  Installed over the running copy: one step (welcome, installing,
      done), no question, no message, no "Create desktop shortcut" box.
  I4  Afterwards Synclone runs again with the same folder and drives.
  With -AlsoUninstall:
  I5  Uninstalled from its own window with the box not ticked: no question
      about closing Synclone; the program is gone, settings and the
      Synclone folder stay.
  I6  Installed again: asks who it is for ("Just for me" selected);
      Synclone comes back with the same folder and drives.

  Writes report.txt under C:\Users\Public\synclone-installer-check-<time>\.
  Exit code 0 only if every check passed.

.PARAMETER Setup
  The installer to check (Synclone-<version>-windows-x64-setup.exe). Left
  out, the newest such file in C:\Users\Public\Downloads is used, then the
  newest in C:\Users\Public, then in this account's Downloads folder; if there is none, the script
  says what it needs and ends with exit code 2. It never asks.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\installer-check.ps1
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\installer-check.ps1 -Setup "$env:USERPROFILE\Downloads\Synclone-0.1.0-alpha.1-windows-x64-setup.exe"
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\installer-check.ps1 -Setup <installer> -AlsoUninstall
#>
[CmdletBinding()]
param(
    # The installer to check. Default: the newest
    # Synclone-*-windows-x64-setup.exe in C:\Users\Public\Downloads, then in
    # C:\Users\Public, then in this account's Downloads folder.
    [string]$Setup,
    # Also uninstall (settings kept) and install again.
    [switch]$AlsoUninstall,
    # Where the report folder is made (default: C:\Users\Public).
    [string]$OutRoot,
    # For a build that is not signed (a pull request's build): say so in the
    # report instead of failing on the signatures.
    [switch]$AllowUnsigned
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

# No -Setup: look where the installer is usually put, or say what is needed
# and stop. (Never a prompt: run with no arguments, the script used to stop
# at "Setup:" and wait.)
if (-not $Setup) {
    $places = @((Join-Path $env:PUBLIC 'Downloads'), $env:PUBLIC, (Join-Path $env:USERPROFILE 'Downloads'))
    $found = @()
    foreach ($p in $places) {
        if (Test-Path -LiteralPath $p) {
            $found = @(Get-ChildItem -LiteralPath $p -Filter 'Synclone-*-windows-x64-setup.exe' -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending)
            if ($found.Count) { break }
        }
    }
    if (-not $found.Count) {
        Write-Host 'installer-check.ps1 needs the installer to check, and found none.'
        Write-Host "Looked for Synclone-*-windows-x64-setup.exe in: $($places -join ', ')"
        Write-Host 'Either put the installer there, or name it:'
        Write-Host '  powershell -ExecutionPolicy Bypass -File .\installer-check.ps1 -Setup <path to Synclone-...-setup.exe>'
        Write-Host 'Add -AlsoUninstall to also uninstall (settings kept) and install again.'
        exit 2
    }
    $Setup = $found[0].FullName
    Write-Host "Installer: $Setup"
    if ($found.Count -gt 1) { Write-Host "  (the newest of $($found.Count) found there; name another with -Setup)" }
}
if (-not (Test-Path -LiteralPath $Setup -PathType Leaf)) {
    Write-Host "The installer was not found: $Setup"
    Write-Host 'Name it with -Setup <path to Synclone-...-setup.exe>.'
    exit 2
}

$gui = Join-Path $PSScriptRoot 'installer-gui.ps1'
if (-not (Test-Path -LiteralPath $gui)) { $gui = Join-Path (Split-Path $PSScriptRoot -Parent) 'installer-gui.ps1' }
if (-not (Test-Path -LiteralPath $gui)) { throw 'installer-gui.ps1 was not found beside this script' }
. $gui

$script:Results = New-Object System.Collections.ArrayList
$script:Notes = New-Object System.Collections.ArrayList
$stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
$started = Get-Now
if (-not $OutRoot) { $OutRoot = $env:PUBLIC }
$outDir = Join-Path $OutRoot "synclone-installer-check-$stamp"
[void](New-Item -ItemType Directory -Path $outDir -Force)

$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Synclone'
$allKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Synclone'
$boxText = 'Also delete settings and sync history'
$keptText = 'Files in your Synclone folder are kept.', 'Your cloud sign-ins are kept on this computer too, in %APPDATA%\rclone\rclone.conf. To remove them, delete that file.'
$notOnAnUpgrade = 'Already Installed', 'Who should Synclone be installed for', 'Choose Install Location', 'Destination Folder', 'Uninstall before installing', 'Do not uninstall', 'Add/Reinstall'

function Say([string]$text) { Write-Host $text }

function Add-Result([string]$id, [string]$status, [double]$seconds, [string]$title, [string]$detail) {
    [void]$script:Results.Add(@{ Id = $id; Status = $status; Seconds = $seconds; Title = $title; Detail = $detail })
    Say ("{0}  {1,-3} {2,7:N1}s  {3}" -f $status, $id, $seconds, $title)
    if ($detail) { Say "      $(if ($status -eq 'FAIL') { 'WHY: ' })$detail" }
}

# One check: the body returns a line for the report, or throws why it failed.
# Returns whether it passed.
function Invoke-Step([string]$id, [string]$title, [scriptblock]$body) {
    $t = Get-Now
    try {
        $detail = & $body
        Add-Result $id 'PASS' ((Get-Now) - $t).TotalSeconds $title "$detail"
        return $true
    } catch {
        Add-Result $id 'FAIL' ((Get-Now) - $t).TotalSeconds $title "$($_.Exception.Message)"
        return $false
    }
}

function Need([bool]$ok, [string]$what) { if (-not $ok) { throw $what } }

# Three read-only questions to Synclone's service, nothing else.
function Invoke-Rpc([string]$method) {
    if (@('status', 'drive.list', 'settings.get') -notcontains $method) { throw "this script does not call '$method'" }
    $user = ($env:USERNAME -replace '[^A-Za-z0-9_\-]', '')
    if (-not $user) { $user = 'user' }
    $pipe = New-Object System.IO.Pipes.NamedPipeClientStream('.', "synclone-$user", [System.IO.Pipes.PipeDirection]::InOut)
    try {
        try { $pipe.Connect(3000) } catch { throw "Synclone's service does not answer" }
        $bytes = [Text.Encoding]::UTF8.GetBytes((@{ jsonrpc = '2.0'; id = 1; method = $method; params = @{} } | ConvertTo-Json -Compress) + "`n")
        $pipe.Write($bytes, 0, $bytes.Length)
        $pipe.Flush()
        $reader = New-Object System.IO.StreamReader($pipe, (New-Object System.Text.UTF8Encoding($false)))
        $until = (Get-Now).AddSeconds(60)
        while ($true) {
            $task = $reader.ReadLineAsync()
            $left = [int][Math]::Max(1, ($until - (Get-Now)).TotalMilliseconds)
            if (-not $task.Wait($left)) { throw "Synclone's service did not answer '$method' in 60 s" }
            $line = $task.Result
            if ($null -eq $line) { throw "Synclone's service closed the connection during '$method'" }
            $msg = $line | ConvertFrom-Json
            if ($msg.PSObject.Properties['method'] -and $msg.method -eq 'event') { continue }
            if ($msg.PSObject.Properties['error'] -and $msg.error) { throw "${method}: $($msg.error.message)" }
            return $msg.result
        }
    } finally { $pipe.Dispose() }
}

# What must be the same before and after: the folder and the drives.
function Get-Setup {
    $s = Invoke-Rpc 'status'
    $set = Invoke-Rpc 'settings.get'
    $list = Invoke-Rpc 'drive.list'
    $drives = @()
    foreach ($d in $list) { $drives += "$($d.name) [$($d.type), cloud folder '$($d.cloud_folder)', $($d.state)$(if ($d.paused) { ', paused' })]" }
    @{
        Version = "$($s.version)"
        Commit = if ($s.PSObject.Properties['commit'] -and $s.commit) { "$($s.commit)" } else { '' }
        Folder = "$($set.sync_root)"
        FirstRun = [bool]$set.first_run
        Drives = @($drives | Sort-Object)
        State = "$($s.state)"
    }
}

function Wait-Service([int]$seconds, [string]$when) {
    $until = (Get-Now).AddSeconds($seconds)
    $last = ''
    while ((Get-Now) -lt $until) {
        try { return (Get-Setup) } catch { $last = "$($_.Exception.Message)" }
        Start-Sleep -Milliseconds 500
    }
    throw "Synclone did not answer within $seconds s $when ($last)"
}

function Get-InstalledFolder {
    if (-not (Test-Path $uninstKey)) { return $null }
    $cmd = "$((Get-ItemProperty $uninstKey).UninstallString)"
    if ($cmd -match '^"([^"]+)\\uninstall\.exe"$') { return $Matches[1] }
    $null
}

function Get-ProcessesIn([string]$dir) {
    @(Get-Process -Name Synclone, rclone -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" })
}

function Test-DesktopShortcut {
    Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Synclone.lnk')
}

# This account's Synclone entries in Explorer (the registered folder).
function Get-ExplorerEntries {
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    @(Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager' -ErrorAction SilentlyContinue |
        Where-Object { $_.PSChildName -like "Synclone!$sid!*" } | ForEach-Object { $_.PSChildName })
}

# Start the installer and press Next / Install / Finish on every page,
# changing nothing. Returns the pages' texts; $script:shortcutBox says
# whether a page offered "Create desktop shortcut", $script:whoAsked what
# the "who is it for" page had selected.
function Install-ThroughItsWindows {
    $p = Start-Process $Setup -PassThru
    $w = Wait-SetupWindow $p '*Setup*' 'the installer'
    $pages = @()
    $script:shortcutBox = $false
    $script:whoAsked = $null
    $until = (Get-Now).AddMinutes(10)
    while (-not $p.HasExited) {
        if ((Get-Now) -gt $until) { $p | Stop-Process -Force; throw "the installer did not finish. Pages: $($pages -join ' // ')" }
        $box = Get-OtherWindowText $p.Id $w
        if ($box) { throw "the installer showed a message and waits for an answer (answer it yourself; this script presses nothing there): $box" }
        $b = [SyncloneGui.Win]::GetDlgItem($w, 1)
        if (-not ([SyncloneGui.Win]::IsWindowEnabled($b) -and [SyncloneGui.Win]::IsWindowVisible($b))) { Start-Sleep -Milliseconds 300; continue }
        Start-Sleep -Milliseconds 700
        $text = Get-PageText $w
        if (-not $text) { continue }
        $page = $text -join ' | '
        Say "  page: $page"
        $pages += $page
        if ((Find-Control $w '*desktop shortcut*') -ne [IntPtr]::Zero) { $script:shortcutBox = $true }
        if ($page -like '*Who should Synclone be installed for*') {
            $me = Find-Control $w 'Just for me*'
            $script:whoAsked = if ($me -ne [IntPtr]::Zero -and (Test-Checked $me)) { 'Just for me' } else { 'not Just for me' }
            # Never go on to an install for everyone: that is not this script's.
            if ($script:whoAsked -ne 'Just for me') { $p | Stop-Process -Force; throw 'the installer did not have "Just for me" selected; stopped it there' }
        }
        [void](Push-Button $w 1)
        $t = (Get-Now).AddSeconds(20)
        while (-not $p.HasExited -and (Get-Now) -lt $t -and ((Get-PageText $w) -join ' | ') -eq $page) { Start-Sleep -Milliseconds 200 }
    }
    Need ($p.ExitCode -eq 0) "the installer exited with $($p.ExitCode)"
    , $pages
}

function Write-Report {
    $failed = @($script:Results | Where-Object { $_.Status -eq 'FAIL' }).Count
    $passed = @($script:Results | Where-Object { $_.Status -eq 'PASS' }).Count
    $out = New-Object System.Collections.ArrayList
    $kit = 'from the repository'
    $vf = Join-Path $PSScriptRoot 'VERSION.txt'
    if (Test-Path -LiteralPath $vf) { $kit = (Get-Content -LiteralPath $vf -TotalCount 1).Trim() }
    [void]$out.Add("Synclone installer check (kit $kit)")
    [void]$out.Add("Started $($started.ToString('yyyy-MM-dd HH:mm:ss')), took $([int]((Get-Now) - $started).TotalSeconds) s; account $env:USERNAME; Windows $([Environment]::OSVersion.Version); PowerShell $($PSVersionTable.PSVersion)")
    foreach ($n in $script:Head) { [void]$out.Add($n) }
    [void]$out.Add('')
    [void]$out.Add("RESULT: $(if ($failed) { 'FAILED' } else { 'PASSED' }): $passed passed, $failed failed")
    [void]$out.Add('')
    foreach ($r in $script:Results) {
        [void]$out.Add(("{0}  {1,-3} {2,7:N1}s  {3}" -f $r.Status, $r.Id, $r.Seconds, $r.Title))
        if ($r.Detail) { [void]$out.Add("      $(if ($r.Status -eq 'FAIL') { 'WHY: ' })$($r.Detail)") }
    }
    if ($script:Notes.Count) { [void]$out.Add(''); [void]$out.Add('Notes:'); foreach ($n in $script:Notes) { [void]$out.Add("- $n") } }
    $file = Join-Path $outDir 'report.txt'
    [IO.File]::WriteAllLines($file, [string[]]$out, (New-Object System.Text.UTF8Encoding($true)))
    Say ''
    Say "RESULT: $(if ($failed) { 'FAILED' } else { 'PASSED' }): $passed passed, $failed failed"
    Say "Report: $file"
    return $failed
}

# ---------------------------------------------------------------------
$script:Head = @()
$Setup = (Resolve-Path -LiteralPath $Setup).Path
$before = $null
$prog = $null
$go = $true

$go = Invoke-Step 'I1' 'The installer is signed' {
    $sig = Get-AuthenticodeSignature -LiteralPath $Setup
    $hash = (Get-FileHash -LiteralPath $Setup -Algorithm SHA256).Hash.ToLower()
    $script:Head += "Installer: $Setup"
    $script:Head += "  SHA-256 $hash, version $((Get-Item -LiteralPath $Setup).VersionInfo.ProductVersion), signature $($sig.Status)"
    if ($AllowUnsigned -and $sig.Status -ne 'Valid') {
        [void]$script:Notes.Add("The installer is NOT signed ($($sig.Status)); -AllowUnsigned was given, so the signature checks were left out.")
        return "not signed ($($sig.Status)); allowed by -AllowUnsigned"
    }
    Need ($sig.Status -eq 'Valid') "its signature is $($sig.Status): $($sig.StatusMessage)"
    Need ($null -ne $sig.TimeStamperCertificate) 'its signature has no timestamp'
    "signed by $($sig.SignerCertificate.Subject), with a timestamp"
}
# An unsigned build can still be walked; the check above has said so.
$go = $true

$go = Invoke-Step 'I2' 'Before: Synclone runs, installed just for this account' {
    $admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    # (A CI runner's account is an administrator; there is no other there.)
    Need ((-not $admin) -or $env:GITHUB_ACTIONS) 'this PowerShell runs as administrator; run it as the test account itself'
    Need (-not (Test-Path $allKey)) 'Synclone is installed for everyone on this computer; that copy is on the manual page, not here'
    $script:prog = Get-InstalledFolder
    Need ($null -ne $script:prog) 'Synclone is not installed just for this account (no entry in Installed apps for it)'
    Need (Test-Path -LiteralPath (Join-Path $script:prog 'Synclone.exe')) "Synclone.exe is not in $script:prog"
    $running = Get-ProcessesIn $script:prog
    Need (@($running | Where-Object { $_.Name -eq 'Synclone' }).Count -ge 1) 'Synclone is not running; start it from the Start menu first'
    $script:before = Wait-Service 30 'before the install'
    Need (-not $script:before.FirstRun) 'Synclone has no folder yet (the first window is still open)'
    $script:Head += "Before: Synclone $($script:before.Version)$(if ($script:before.Commit) { ", commit $($script:before.Commit)" }) in $script:prog"
    $script:Head += "  Synclone folder $($script:before.Folder); drives: $(if ($script:before.Drives.Count) { $script:before.Drives -join '; ' } else { 'none' })"
    $script:shortcutBefore = Test-DesktopShortcut
    "version $($script:before.Version); $($script:before.Drives.Count) drive(s); desktop shortcut: $(if ($script:shortcutBefore) { 'yes' } else { 'no' })"
}

if ($go) {
    $go = Invoke-Step 'I3' 'Installed over the running copy: one step, no question' {
        $pages = Install-ThroughItsWindows
        foreach ($bad in $notOnAnUpgrade) {
            $hit = @($pages | Where-Object { $_ -like "*$bad*" })
            Need ($hit.Count -eq 0) "a page says '$bad'"
        }
        Need ($pages.Count -eq 3) "three pages were expected (welcome, installing, done); it showed $($pages.Count)"
        Need ($pages[0] -like '*Welcome*') 'the first page is not the welcome'
        Need (-not $script:shortcutBox) 'a page offered "Create desktop shortcut" on an upgrade'
        Need ((Test-DesktopShortcut) -eq $script:shortcutBefore) "the desktop shortcut changed (before: $script:shortcutBefore, now: $(Test-DesktopShortcut))"
        'welcome, installing, done; no message; no desktop shortcut box'
    }
}

function Test-SameSetup($now, [string]$when) {
    Need ($now.Folder -eq $script:before.Folder) "the Synclone folder is $($now.Folder) $when; it was $($script:before.Folder)"
    Need (-not $now.FirstRun) "Synclone asks where its folder goes $when"
    Need (($now.Drives -join '; ') -eq ($script:before.Drives -join '; ')) "the drives $when are: $($now.Drives -join '; '). Before: $($script:before.Drives -join '; ')"
}

function Test-InstalledCopy {
    Need ((Get-InstalledFolder) -eq $script:prog) "Installed apps points at $(Get-InstalledFolder), not $script:prog"
    foreach ($f in 'Synclone.exe', 'rclone.exe', 'uninstall.exe') {
        $path = Join-Path $script:prog $f
        Need (Test-Path -LiteralPath $path) "$f is missing from $script:prog"
        $sig = Get-AuthenticodeSignature -LiteralPath $path
        Need ($AllowUnsigned -or $sig.Status -eq 'Valid') "$f in $script:prog is not signed ($($sig.Status))"
    }
}

if ($go) {
    $go = Invoke-Step 'I4' 'Afterwards: Synclone runs again with the same folder and drives' {
        $now = Wait-Service 120 'after the install (the last page starts it)'
        Test-SameSetup $now 'after the install'
        Test-InstalledCopy
        Need ((Get-ProcessesIn $script:prog).Count -ge 2) "Synclone and its service are not both running from $script:prog"
        Need ((Get-ItemProperty $uninstKey).DisplayVersion -eq $now.Version) "Installed apps says version $((Get-ItemProperty $uninstKey).DisplayVersion), Synclone says $($now.Version)"
        $script:Head += "After: Synclone $($now.Version)$(if ($now.Commit) { ", commit $($now.Commit)" })"
        "version $($now.Version)$(if ($now.Commit) { ", commit $($now.Commit)" }); same folder; $($now.Drives.Count) drive(s) as before; program files $(if ($AllowUnsigned) { 'present' } else { 'signed' }); status: $($now.State)"
    }
}

if ($AlsoUninstall -and $go) {
    $go = Invoke-Step 'I5' 'Uninstalled from its window, box not ticked: settings and the Synclone folder stay' {
        $cmd = "$((Get-ItemProperty $uninstKey).UninstallString)"
        Need ($cmd -match '^"([^"]+uninstall\.exe)"$') "the uninstall entry is not the uninstaller alone: $cmd"
        # Files with content here (not cloud-only ones) are what must
        # stay. A Synclone folder holding none is removed by design.
        $recall = 0x400000 -bor 0x1000
        $kept = @(Get-ChildItem -LiteralPath $script:before.Folder -Recurse -File -Force -ErrorAction SilentlyContinue |
            Where-Object { -not ([int]$_.Attributes -band $recall) } | Select-Object -First 1).Count
        $u = Start-Uninstaller $Matches[1] $null
        $w = $u.Window
        $said = Get-PageText $w
        Say "  page: $($said -join ' | ')"
        $box = Find-Control $w $boxText
        Need ($box -ne [IntPtr]::Zero) "the page has no box '$boxText'"
        foreach ($line in $keptText) { Need (($said -join "`n").Contains($line)) "the page does not say: $line" }
        Need (-not (Test-Checked $box)) 'the box is ticked to begin with'
        $first = Push-Button $w 1
        Need ($first -like '*Uninstall*') "the button says '$first', not Uninstall"
        $until = (Get-Now).AddMinutes(3)
        $closed = $false
        while (-not $u.Process.HasExited) {
            if ((Get-Now) -gt $until) { throw "the uninstaller did not finish: $((Get-PageText $w) -join ' | ')" }
            $msg = Get-OtherWindowText $u.Process.Id $w
            if ($msg) { throw "the uninstaller showed a message and waits for an answer (answer it yourself): $msg" }
            $b = [SyncloneGui.Win]::GetDlgItem($w, 1)
            if (-not $closed -and [SyncloneGui.Win]::IsWindowEnabled($b) -and [SyncloneGui.Win]::Text($b) -like '*Close*') {
                Say "  page: $((Get-PageText $w) -join ' | ')"
                [void](Push-Button $w 1)
                $closed = $true
            }
            Start-Sleep -Milliseconds 300
        }
        Need $closed 'the uninstaller did not reach its last page'
        Need (-not (Test-Path -LiteralPath (Join-Path $script:prog 'Synclone.exe'))) "Synclone.exe is still in $script:prog"
        Need (-not (Test-Path $uninstKey)) 'Synclone is still listed in Installed apps'
        $left = Get-ProcessesIn $script:prog
        Need ($left.Count -eq 0) "still running from ${script:prog}: $(($left | ForEach-Object { $_.Name }) -join ', ')"
        $data = Join-Path $env:LOCALAPPDATA 'Synclone'
        Need (Test-Path -LiteralPath (Join-Path $data 'state.db')) "the settings and sync history are gone from $data though the box was not ticked"
        if ($kept) { Need (Test-Path -LiteralPath $script:before.Folder) "the Synclone folder $($script:before.Folder) is gone, though it held files that were on this computer" }
        elseif (Test-Path -LiteralPath $script:before.Folder) { [void]$script:Notes.Add("The Synclone folder held no file with content on this computer and was left in place.") }
        else { [void]$script:Notes.Add("The Synclone folder held no file with content on this computer, so the uninstaller removed it (by design).") }
        $entries = Get-ExplorerEntries
        Need ($entries.Count -eq 0) "Explorer still has Synclone's entry for this account: $($entries -join ', ')"
        "no question about closing Synclone; program and its Explorer entry gone; settings and sync history kept; the Synclone folder $(if ($kept) { 'kept' } else { 'held nothing to keep' })"
    }
    if (-not $go) { [void]$script:Notes.Add('The uninstall did not go as expected. Look at Settings > Apps > Installed apps before installing again.') }
    $again = Invoke-Step 'I6' 'Installed again: asks who it is for; the same folder and drives come back' {
        $pages = Install-ThroughItsWindows
        Need ($script:whoAsked -eq 'Just for me') 'the installer did not ask who Synclone is for with "Just for me" selected'
        Need $script:shortcutBox 'a new install did not offer "Create desktop shortcut"'
        $script:prog = Get-InstalledFolder
        Need ($null -ne $script:prog) 'Synclone is not listed in Installed apps for this account after the install'
        Need (-not (Test-Path $allKey)) 'Synclone is now installed for everyone'
        $now = Wait-Service 180 'after installing again (the last page starts it)'
        Test-SameSetup $now 'after installing again'
        Test-InstalledCopy
        "asked who it is for (Just for me); version $($now.Version); same folder; $($now.Drives.Count) drive(s) as before; status: $($now.State)"
    }
    if (-not $again) { [void]$script:Notes.Add('If Synclone is not installed now, run the installer yourself (Just for me); its settings and the Synclone folder were kept.') }
} elseif ($AlsoUninstall) {
    [void]$script:Notes.Add('Not uninstalled: an earlier check failed.')
}
[void]$script:Notes.Add('Not walked by this script (see MANUAL-CHECKS.md): a copy for everyone and its administrator prompt; uninstalling with the box ticked; how the pages look.')

$failed = Write-Report
exit ([int]($failed -gt 0))
