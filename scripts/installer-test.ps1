<#
.SYNOPSIS
  Install, upgrade and uninstall the Windows installer for the current user,
  and check that Synclone's data survives everything but an uninstall that
  asks to delete it (findings 1 and 9 of the 4 Dec retest; D-044).

.DESCRIPTION
  Runs only in CI (GITHUB_ACTIONS): it installs and uninstalls Synclone for
  the account running it, and would replace a real install's program files.
  Steps 1 to 5 are silent (/S); 6 to 10 press the buttons of the real
  windows. Synclone's data is a stand-in made here (no Synclone folder is
  registered and no cloud is used).

  1. A new install goes to %LOCALAPPDATA%\Programs\Synclone; the data folder
     %LOCALAPPDATA%\Synclone holds no program files.
  2. Installing the same version again leaves the data exactly as it was.
  3. Uninstalling without /DELETEAPPDATA removes the program and keeps the
     data.
  4. A copy installed the old way, in the data folder, is moved out by the
     next install; the data stays.
  5. Uninstalling with /DELETEAPPDATA deletes the data but the Recovered
     folder.

  Then through the windows, as a person does it (5 Dec retest, D-045; the
  helpers are in installer-gui.ps1). /S shows no pages, and run #31's
  uninstaller crashed on its first page while steps 1 to 5 passed:
  6. A new install: "Who should Synclone be installed for?" starts on "Just
     for me", also on a computer that once had a copy for everyone (F12).
  7. Installing over a copy, with an older version number and with the
     same one, is one step: Welcome, installing, done. No "Already
     Installed" page, no question about who or where; the data is as it
     was; a broken uninstall.exe (run #31's) is replaced, never run (F1).
  8. The uninstaller, started the way Settings > Installed apps starts it,
     shows its page with the checkbox; unticked, it removes the program
     and keeps the data (F11).
  9. A copy in a folder of the person's choosing stays there when
     installed over; the uninstaller with the box ticked deletes the data
     but the Recovered folder.
  10. A copy for everyone (Program Files) is installed over as it is and
      uninstalled through its window.

  6 Dec retest (D-046):
  - Installing over a copy never offers "Create desktop shortcut" again
    (N2); a new install does.
  - The uninstaller's checkbox is short, and what is kept is said under
    it, with where the cloud sign-ins are (N3, N5).
  - 10 runs Synclone itself (the copy for everyone, waiting on its first
    window, no cloud connected) while it is installed over and while it is
    uninstalled with the box ticked: no message asks to "kill" anything
    (N1); afterwards no Synclone or rclone process is left, Program
    Files\Synclone is gone with everything in it (N6), and so is the data
    folder, not left empty (N5).

.EXAMPLE
  ./scripts/installer-test.ps1 -Setup dist/Synclone-0.1.0-alpha.2-windows-x64-setup.exe
#>
param([Parameter(Mandatory)] [string]$Setup)
$ErrorActionPreference = 'Stop'

if (-not $env:GITHUB_ACTIONS) {
    throw 'installer-test.ps1 runs only in CI: it installs and uninstalls Synclone for the current user.'
}
$Setup = (Resolve-Path $Setup).Path
. (Join-Path $PSScriptRoot 'installer-gui.ps1')
$data = Join-Path $env:LOCALAPPDATA 'Synclone'
$prog = Join-Path $env:LOCALAPPDATA 'Programs\Synclone'
$uninstKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Synclone'
foreach ($d in $data, $prog) {
    if (Test-Path $d) { throw "$d exists before the test; this runner is not clean" }
}

function Step([string]$what) { Write-Host "::group::$what" }
function Done { Write-Host '::endgroup::' }
function Check([bool]$ok, [string]$what) {
    if (-not $ok) { throw "FAILED: $what" }
    Write-Host "ok: $what"
}

function Install([string[]]$extra) {
    $p = Start-Process $Setup -ArgumentList (@('/S') + $extra) -Wait -PassThru
    Check ($p.ExitCode -eq 0) "the installer exits with 0 (got $($p.ExitCode))"
}

function Uninstall([string]$dir, [string[]]$extra) {
    $u = Join-Path $dir 'uninstall.exe'
    Check (Test-Path $u) "an uninstaller in $dir"
    # _?= runs it in place, so Start-Process waits for it (it cannot then
    # delete itself; that is done below).
    $p = Start-Process $u -ArgumentList (@('/S') + $extra + "_?=$dir") -Wait -PassThru
    Check ($p.ExitCode -eq 0) "the uninstaller exits with 0 (got $($p.ExitCode))"
    # Windows can hold the uninstaller's file for a moment after it exits.
    # Deleted then, silently, it stayed, and Remove-Item of a folder that
    # still holds something asks for confirmation, which a shell without a
    # console cannot show: PowerShell 7 threw "Object reference not set to
    # an instance of an object" (CI, 11 Dec). So: the uninstaller is
    # deleted once Windows lets go of it, nothing else may be left, and the
    # empty folder goes without any question.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (Test-Path -LiteralPath $u) {
        try { Remove-Item -LiteralPath $u -Force -ErrorAction Stop }
        catch {
            if ($clock.Elapsed.TotalSeconds -gt 30) { throw "FAILED: the uninstaller in $dir could still not be deleted 30 s after it exited: $($_.Exception.Message)" }
            Start-Sleep -Milliseconds 250
        }
    }
    $left = @(Get-ChildItem -LiteralPath $dir -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    Check ($left.Count -eq 0) "nothing else is left in $dir (found: $($left -join ', '))"
    if (Test-Path -LiteralPath $dir) { [IO.Directory]::Delete($dir) }
}

# Synclone's data as an install in use leaves it.
function Seed {
    New-Item -ItemType Directory -Force (Join-Path $data 'logs'), (Join-Path $data 'Recovered') | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $data 'state.db'), [byte[]](1..200))
    Set-Content -NoNewline (Join-Path $data 'folder.txt') 'D:\Synclone'
    Set-Content (Join-Path $data 'logs\daemon.log') 'a log line'
    Set-Content (Join-Path $data 'Recovered\saved.txt') 'saved'
}

# The data's files and their hashes (the uninstall log Synclone adds is
# left out: it is written on every uninstall that keeps the data).
function Snapshot {
    Get-ChildItem -Recurse -File $data |
        Where-Object { $_.Name -ne 'uninstall.log' } |
        ForEach-Object { '{0} {1}' -f $_.FullName.Substring($data.Length), (Get-FileHash $_.FullName).Hash } |
        Sort-Object
}

function ProgramFilesIn([string]$dir) {
    @('Synclone.exe', 'rclone.exe', 'uninstall.exe') | Where-Object { Test-Path (Join-Path $dir $_) }
}

Step '1. A new install'
Install @()
Check (Test-Path (Join-Path $prog 'Synclone.exe')) "the program is in $prog"
Check (-not (ProgramFilesIn $data)) "no program files in the data folder $data"
Check ((Get-ItemProperty $uninstKey).UninstallString -like "*Programs\Synclone\uninstall.exe*") 'the uninstall entry points at the new folder'
Done

Seed
$before = Snapshot

Step '2. The same version installed again'
Install @()
Check (Test-Path (Join-Path $prog 'Synclone.exe')) 'the program is still there'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Done

Step '3. Uninstalled without deleting the data'
Uninstall $prog @()
Check (-not (Test-Path (Join-Path $prog 'Synclone.exe'))) 'the program is gone'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Check (-not (Test-Path $uninstKey)) 'the uninstall entry is gone'
Done

Step '4. A copy in the data folder (before 0.1.0-alpha.2) is moved out'
# /D= must come last and without quotes.
Install @("/D=$data")
Check (Test-Path (Join-Path $data 'Synclone.exe')) 'the old layout: the program in the data folder'
Install @()
Check (Test-Path (Join-Path $prog 'Synclone.exe')) "the program is in $prog"
$left = ProgramFilesIn $data
Check (-not $left) "no program files left in the data folder (found: $left)"
Check (-not (Test-Path (Join-Path $data 'licenses'))) 'no licenses folder left in the data folder'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Check ((Get-ItemProperty $uninstKey).UninstallString -like "*Programs\Synclone\uninstall.exe*") 'the uninstall entry points at the new folder'
Done

Step '5. Uninstalled, deleting the data'
Uninstall $prog @('/DELETEAPPDATA')
Check (-not (Test-Path (Join-Path $prog 'Synclone.exe'))) 'the program is gone'
$rest = @(Get-ChildItem -Recurse -File $data | ForEach-Object { $_.FullName.Substring($data.Length) })
Check (($rest -join ',') -eq '\Recovered\saved.txt') "only the Recovered folder stays (found: $($rest -join ', '))"
Done

# ---------------------------------------------------------------------
# Through the windows (5 Dec retest; D-045).

$boxText = 'Also delete settings and sync history'
$keptText = 'Files in your Synclone folder are kept.', 'Your cloud sign-ins are kept on this computer too, in %APPDATA%\rclone\rclone.conf. To remove them, delete that file.'
$notOnAnUpgrade = 'Already Installed', 'Who should Synclone be installed for', 'Choose Install Location', 'Destination Folder', 'Uninstall before installing', 'Do not uninstall', 'Add/Reinstall'

# Start the installer without /S and press Next / Install / Finish on every
# page, as a person who changes nothing. Returns what each page said.
# $onPage is called with the window and the page's texts before the button
# is pressed.
function InstallThroughItsWindows([scriptblock]$onPage) {
    $p = Start-Process $Setup -PassThru
    $w = Wait-SetupWindow $p '*Setup*' 'the installer'
    $pages = @()
    $script:desktopShortcutOffered = $false
    $until = (Get-Date).AddMinutes(10)
    while (-not $p.HasExited) {
        if ((Get-Date) -gt $until) { $p | Stop-Process -Force; throw "FAILED: the installer did not finish. Pages: $($pages -join ' // ')" }
        $box = Get-OtherWindowText $p.Id $w
        if ($box) { $p | Stop-Process -Force; throw "FAILED: the installer showed a message: $box" }
        $b = [SyncloneGui.Win]::GetDlgItem($w, 1)
        if (-not ([SyncloneGui.Win]::IsWindowEnabled($b) -and [SyncloneGui.Win]::IsWindowVisible($b))) {
            Start-Sleep -Milliseconds 300; continue   # installing
        }
        Start-Sleep -Milliseconds 700                 # let the page finish drawing
        $text = Get-PageText $w
        if (-not $text) { continue }
        $page = $text -join ' | '
        Write-Host "  page: $page"
        $pages += $page
        # Never start Synclone from the last page: this is a test runner.
        $run = Find-Control $w '*Run Synclone*'
        if ($run -ne [IntPtr]::Zero) { Set-Checked $run $false }
        # Nor leave a shortcut on its desktop; whether the box was there
        # is what N2 is about.
        $desk = Find-Control $w '*desktop shortcut*'
        if ($desk -ne [IntPtr]::Zero) { $script:desktopShortcutOffered = $true; Set-Checked $desk $false }
        if ($onPage) { & $onPage $w $text }
        [void](Push-Button $w 1)
        # The next page, or the end.
        $t = (Get-Date).AddSeconds(20)
        while (-not $p.HasExited -and (Get-Date) -lt $t -and ((Get-PageText $w) -join ' | ') -eq $page) { Start-Sleep -Milliseconds 200 }
    }
    Check ($p.ExitCode -eq 0) "the installer exits with 0 (got $($p.ExitCode))"
    , $pages
}

# The uninstaller as Settings > Installed apps starts it: the registered
# UninstallString and nothing else. Ticks the box if asked, presses
# Uninstall, then Close.
function UninstallThroughItsWindow([string]$key, [bool]$deleteData) {
    $cmd = (Get-ItemProperty $key).UninstallString
    Check ($cmd -match '^"([^"]+uninstall\.exe)"$') "the uninstall entry is the uninstaller and nothing else: $cmd"
    $u = Start-Uninstaller $Matches[1] $null
    $w = $u.Window
    Write-Host "  page: $((Get-PageText $w) -join ' | ')"
    $box = Find-Control $w $boxText
    Check ($box -ne [IntPtr]::Zero) "the checkbox says: $boxText"
    $said = (Get-PageText $w) -join "`n"
    foreach ($line in $keptText) { Check ($said.Contains($line)) "under it, on its own line: $line" }
    Check (-not (Test-Checked $box)) 'the checkbox is not ticked to begin with'
    if ($deleteData) { Set-Checked $box $true; Check (Test-Checked $box) 'the checkbox is ticked now' }
    $first = Push-Button $w 1
    Check ($first -like '*Uninstall*') "the button says Uninstall (it says $first)"
    # Uninstalling; then the same button says Close.
    $until = (Get-Date).AddMinutes(3)
    $closed = $false
    while (-not $u.Process.HasExited) {
        if ((Get-Date) -gt $until) { $u.Process | Stop-Process -Force; throw "FAILED: the uninstaller did not finish: $((Get-PageText $w) -join ' | ')" }
        $msg = Get-OtherWindowText $u.Process.Id $w
        if ($msg) { $u.Process | Stop-Process -Force; throw "FAILED: the uninstaller showed a message: $msg" }
        $b = [SyncloneGui.Win]::GetDlgItem($w, 1)
        if (-not $closed -and [SyncloneGui.Win]::IsWindowEnabled($b) -and [SyncloneGui.Win]::Text($b) -like '*Close*') {
            Write-Host "  page: $((Get-PageText $w) -join ' | ')"
            [void](Push-Button $w 1)
            $closed = $true
        }
        Start-Sleep -Milliseconds 300
    }
    Check $closed 'the uninstaller ran to its last page'
    # No exit code to read: Windows started this copy of the uninstaller
    # (from the temp folder), not this script. What it did is checked by
    # the caller; that it crashed would have shown above as a window that
    # never came or a last page never reached.
}

function CheckOneStep($pages, [string]$what) {
    foreach ($bad in $notOnAnUpgrade) {
        $hit = $pages | Where-Object { $_ -like "*$bad*" }
        Check (-not $hit) "$what`: no page says '$bad'"
    }
    Check ($pages.Count -eq 3) "$what`: three pages (welcome, installing, done); it showed $($pages.Count)"
    Check ($pages[0] -like '*Welcome*') "$what`: the first page is the welcome"
    Check (-not $script:desktopShortcutOffered) "$what`: no 'Create desktop shortcut' box (N2)"
}

# Start clean: steps 1 to 5 leave the Recovered folder, by design.
Remove-Item -Recurse -Force $data

Step '6. A new install through its windows'
# As on the trial computer: a copy for everyone was installed once and
# uninstalled keeping its settings, which leaves this key behind.
$stale = 'HKLM:\Software\Synclone contributors\Synclone'
New-Item -Force $stale | Out-Null
Set-ItemProperty $stale '(default)' 'C:\Program Files\Synclone'
$script:asked = $false
$pages = InstallThroughItsWindows {
    param($w, $text)
    if (($text -join ' ') -like '*Who should Synclone be installed for*') {
        $script:asked = $true
        Check (Test-Checked (Find-Control $w 'Just for me*')) '"Just for me" is the choice to begin with'
        Check (-not (Test-Checked (Find-Control $w 'Anyone who uses this computer'))) '"Anyone who uses this computer" is not'
    }
}
Check $script:asked 'a new install asks who Synclone is for'
Check $script:desktopShortcutOffered "a new install offers 'Create desktop shortcut'"
Check (Test-Path (Join-Path $prog 'Synclone.exe')) "the program is in $prog"
Check (Test-Path $uninstKey) 'installed for this person'
Check (-not (Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Synclone')) 'not installed for everyone'
Check (-not (Get-Process Synclone -ErrorAction SilentlyContinue)) 'Synclone was not started'
Done

Seed
$before = Snapshot
$realUninstaller = (Get-FileHash (Join-Path $prog 'uninstall.exe')).Hash

Step '7. Installed over a copy with an older version number: one step'
Set-ItemProperty $uninstKey DisplayVersion '0.0.9'
# Run #31's uninstaller cannot show a window; whatever is there is never
# run, only replaced.
Set-Content (Join-Path $prog 'uninstall.exe') 'not a program'
$pages = InstallThroughItsWindows $null
CheckOneStep $pages 'over an older version'
Check ((Get-ItemProperty $uninstKey).DisplayVersion -ne '0.0.9') 'the version in Installed apps is the new one'
Check ((Get-FileHash (Join-Path $prog 'uninstall.exe')).Hash -eq $realUninstaller) 'the broken uninstaller was replaced'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Check (-not (ProgramFilesIn $data)) 'no program files in the data folder'
Done

Step '7b. Installed over the same version: one step'
$pages = InstallThroughItsWindows $null
CheckOneStep $pages 'over the same version'
Check (Test-Path (Join-Path $prog 'Synclone.exe')) 'the program is where it was'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Done

Step '8. Uninstalled from Installed apps, box not ticked'
UninstallThroughItsWindow $uninstKey $false
Check (-not (Test-Path (Join-Path $prog 'Synclone.exe'))) 'the program is gone'
Check (-not (Test-Path $uninstKey)) 'the entry in Installed apps is gone'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
Done

Step '9. A copy somewhere else stays there; uninstalled with the box ticked'
$own = Join-Path $env:RUNNER_TEMP 'My Synclone'
Install @("/D=$own")
Check (Test-Path (Join-Path $own 'Synclone.exe')) "installed in $own"
$pages = InstallThroughItsWindows $null
CheckOneStep $pages 'over a copy in another folder'
Check (Test-Path (Join-Path $own 'Synclone.exe')) 'the program is where it was'
Check (-not (Test-Path (Join-Path $prog 'Synclone.exe'))) "and not also in $prog"
Check ((Get-ItemProperty $uninstKey).UninstallString -like "*My Synclone\uninstall.exe*") 'Installed apps points at it'
Check ((Compare-Object $before (Snapshot)) -eq $null) 'the data is exactly as it was'
UninstallThroughItsWindow $uninstKey $true
Check (-not (Test-Path (Join-Path $own 'Synclone.exe'))) 'the program is gone'
$rest = @(Get-ChildItem -Recurse -File $data | ForEach-Object { $_.FullName.Substring($data.Length) })
Check (($rest -join ',') -eq '\Recovered\saved.txt') "only the Recovered folder stays (found: $($rest -join ', '))"
Done

Step '10. A copy for everyone: installed over as it is, uninstalled through its window'
# The runner is an administrator, so no UAC prompt can be met here; the
# prompt itself is on the manual checklist.
$all = Join-Path $env:ProgramFiles 'Synclone'
$allKey = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Synclone'
Install @('/ALLUSERS')
Check (Test-Path (Join-Path $all 'Synclone.exe')) "installed in $all"
Check (Test-Path $allKey) 'installed for everyone'
Check (-not (Test-Path $uninstKey)) 'and not for this person alone'
$pages = InstallThroughItsWindows $null
CheckOneStep $pages 'over a copy for everyone'
Check (Test-Path (Join-Path $all 'Synclone.exe')) 'the program is where it was'
Check (-not (Test-Path $uninstKey)) 'still not installed for this person alone'
Check (-not (Test-Path (Join-Path $prog 'Synclone.exe'))) "nothing in $prog"
Done

Step '10b. With Synclone running: installed over and uninstalled without a question, nothing left'
# Synclone itself, as installed: it waits on its first window ("Where
# should your Synclone folder be?") with its service and rclone running,
# and connects no cloud. rclone is told to keep its settings in a temp
# file, never in this account's own.
$env:RCLONE_CONFIG = Join-Path $env:RUNNER_TEMP 'installer-test-rclone.conf'
Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
function ProcessesIn([string]$dir) {
    @(Get-Process -Name Synclone, rclone -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$dir\*" })
}
function StartSynclone {
    Start-Process (Join-Path $all 'Synclone.exe')
    $until = (Get-Date).AddSeconds(90)
    while (-not ((ProcessesIn $all).Name -contains 'rclone')) {
        if ((Get-Date) -gt $until) { throw "FAILED: Synclone did not start its service and rclone in 90 s (running: $((ProcessesIn $all).Name -join ', '))" }
        Start-Sleep -Milliseconds 500
    }
    Check ((ProcessesIn $all).Count -ge 3) "Synclone, its service and rclone are running from $all"
}
StartSynclone
# InstallThroughItsWindows and UninstallThroughItsWindow fail on any
# message box: "Synclone is running! Click OK to kill it" was one (N1).
$pages = InstallThroughItsWindows $null
CheckOneStep $pages 'over a running copy'
Check (-not (ProcessesIn $all)) 'the running copy was closed'
Check (Test-Path (Join-Path $all 'rclone.exe')) 'rclone was replaced, not lost'
StartSynclone
Check (Test-Path (Join-Path $data 'state.db')) 'Synclone made its data folder'
UninstallThroughItsWindow $allKey $true
Check (-not (ProcessesIn $all)) 'no Synclone or rclone process is left'
Check (-not (Test-Path $all)) "$all is gone, with everything in it (found: $((Get-ChildItem -Recurse -Force $all -ErrorAction SilentlyContinue).Name -join ', '))"
Check (-not (Test-Path $allKey)) 'the entry in Installed apps is gone'
Check (-not (Test-Path $data)) "the data folder is gone, not left empty (found: $((Get-ChildItem -Recurse -Force $data -ErrorAction SilentlyContinue).Name -join ', '))"
Done

Write-Host '::notice::Installer test passed: silent install, reinstall, uninstall and move out of the data folder; then through the windows: new install, one-step upgrades, and the uninstaller from Installed apps with the box unticked and ticked, for one person and for everyone.'
