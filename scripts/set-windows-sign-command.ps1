# Point Tauri's bundle.windows.signCommand at a signing script (D-040).
#
# Tauri signs Synclone.exe, the NSIS uninstaller and the installer with this
# command (%1 is the file). It is written in the object form, { cmd, args },
# never as one string: tauri-cli splits a string on bare spaces and keeps any
# quotes inside the arguments, which broke the first signed build
# ("Illegal characters in path") and would split a path with spaces. In the
# object form every argument reaches PowerShell whole, and the uninstaller's
# !uninstfinalize line is built from the same argument list.
#
# Used by the "Windows release" workflow both for the real signing build and
# for the unsigned builds' check of this exact command (SYNCLONE_SIGN_CHECK).
param(
  [Parameter(Mandatory = $true)][string]$Script,
  [string]$Config = 'crates/synclone-app/tauri.release.conf.json'
)
$ErrorActionPreference = 'Stop'

$scriptPath = (Resolve-Path -LiteralPath $Script).Path
$cfg = Get-Content -LiteralPath $Config -Raw | ConvertFrom-Json
$command = [ordered]@{
  # pwsh (PowerShell 7), the host of the workflow's own steps: started from
  # pwsh, Windows PowerShell 5.1 inherits a PSModulePath it cannot use (D-042).
  cmd  = 'pwsh'
  args = @('-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $scriptPath, '%1')
}
$cfg.bundle.windows | Add-Member -Force -NotePropertyName signCommand -NotePropertyValue $command
$cfg | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $Config -Encoding utf8
Write-Host "signCommand: pwsh $($command.args -join ' | ')"
