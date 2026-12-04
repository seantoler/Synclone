<#
.SYNOPSIS
  Install, upgrade and uninstall the Windows installer for the current user,
  and check that Synclone's data survives everything but an uninstall that
  asks to delete it (findings 1 and 9 of the 4 Dec retest; D-044).

.DESCRIPTION
  Runs only in CI (GITHUB_ACTIONS): it installs and uninstalls Synclone for
  the account running it, and would replace a real install's program files.
  Every step is silent (/S). Synclone's data is a stand-in made here (no
  Synclone folder is registered and no cloud is used).

  1. A new install goes to %LOCALAPPDATA%\Programs\Synclone; the data folder
     %LOCALAPPDATA%\Synclone holds no program files.
  2. Installing the same version again leaves the data exactly as it was.
  3. Uninstalling without /DELETEAPPDATA removes the program and keeps the
     data.
  4. A copy installed the old way, in the data folder, is moved out by the
     next install; the data stays.
  5. Uninstalling with /DELETEAPPDATA deletes the data but the Recovered
     folder.

.EXAMPLE
  ./scripts/installer-test.ps1 -Setup dist/Synclone-0.1.0-alpha.2-windows-x64-setup.exe
#>
param([Parameter(Mandatory)] [string]$Setup)
$ErrorActionPreference = 'Stop'

if (-not $env:GITHUB_ACTIONS) {
    throw 'installer-test.ps1 runs only in CI: it installs and uninstalls Synclone for the current user.'
}
$Setup = (Resolve-Path $Setup).Path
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
    Remove-Item -Force -ErrorAction SilentlyContinue $u
    Remove-Item -Force -ErrorAction SilentlyContinue $dir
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

Write-Host '::notice::Installer test passed: new install, same-version reinstall, uninstall keeping data, move out of the data folder, uninstall deleting data.'
