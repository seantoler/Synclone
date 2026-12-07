<#
.SYNOPSIS
  Check that an uninstaller shows its first page, with the checkbox, and
  close it with Cancel. Nothing is uninstalled. Safe on any computer.

.DESCRIPTION
  F11 of the 5 Dec retest: the uninstaller of run #31 crashed while drawing
  its first page, so "Uninstall" in Settings did nothing. This starts a copy
  of an uninstaller in a temp folder (in place, _?=), checks that the window
  and the checkbox are there, and presses Cancel.

  -Setup takes the uninstaller out of an installer with 7-Zip (the
  installer carries it ready-made).

.EXAMPLE
  ./scripts/uninstaller-window-check.ps1 -Setup dist/Synclone-0.1.0-alpha.1-windows-x64-setup.exe
#>
param([string]$Setup, [string]$Uninstaller)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'installer-gui.ps1')

$dir = Join-Path ([IO.Path]::GetTempPath()) ("synclone-uninstaller-check-" + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force $dir | Out-Null
try {
    if ($Setup) {
        7z x -y "-o$dir" (Resolve-Path $Setup).Path uninstall.exe | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "7z could not take uninstall.exe out of $Setup" }
    } elseif ($Uninstaller) {
        Copy-Item (Resolve-Path $Uninstaller).Path (Join-Path $dir 'uninstall.exe')
    } else {
        throw 'give -Setup or -Uninstaller'
    }
    $u = Start-Uninstaller (Join-Path $dir 'uninstall.exe') $dir
    try {
        $text = Get-PageText $u.Window
        $box = Find-Control $u.Window 'Also delete settings and sync history'
        if ($box -eq [IntPtr]::Zero) { throw "FAILED: no checkbox with the expected text. The window says: $($text -join ' | ')" }
        if (Test-Checked $box) { throw 'FAILED: the checkbox to delete settings is ticked to begin with' }
        Write-Host "ok: the uninstaller shows its first page with the checkbox: $([SyncloneGui.Win]::Text($box))"
        $said = $text -join "`n"
        foreach ($line in 'Files in your Synclone folder are kept.', '%APPDATA%\rclone\rclone.conf') {
            if (-not $said.Contains($line)) { throw "FAILED: the page does not say '$line'. It says: $($text -join ' | ')" }
        }
        Write-Host 'ok: under it, what is kept, and where the cloud sign-ins are'
        [void](Push-Button $u.Window 2)
        if (-not $u.Process.WaitForExit(10000)) { throw 'FAILED: Cancel did not close the uninstaller' }
        Write-Host 'ok: Cancel closes it; nothing was uninstalled'
    } finally {
        if (-not $u.Process.HasExited) { $u.Process | Stop-Process -Force }
    }
} finally {
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
}
