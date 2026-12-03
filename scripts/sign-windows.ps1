# Sign one Windows executable with Microsoft Artifact Signing (D-039).
#
# Used by the "Windows release" workflow: for rclone.exe before the build,
# and by Tauri (bundle.windows.signCommand) for Synclone.exe, the
# uninstaller and the installer. Signing in is done beforehand by
# azure/login with GitHub OIDC (no client secret); the Artifact Signing
# client finds that sign-in through the Azure CLI.
#
# Reads these environment variables (repository variables, not secrets):
#   ARTIFACT_SIGNING_ENDPOINT  e.g. https://eus.codesigning.azure.net/
#   ARTIFACT_SIGNING_ACCOUNT   the Artifact Signing account name
#   ARTIFACT_SIGNING_PROFILE   the certificate profile name
#   ARTIFACT_SIGNING_DLIB      Azure.CodeSigning.Dlib.dll (set by the workflow)
#
# Timestamps come from Microsoft's timestamp server, so signatures stay
# valid after the short-lived certificate expires.
#
# Check mode (unsigned builds, D-040): when SYNCLONE_SIGN_CHECK names a log
# file, nothing is signed. The script only confirms it was started with one
# existing file and appends that file's path to the log, so the workflow can
# see Tauri ran the exact sign command for every file it would sign.
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = 'Stop'

if ($env:SYNCLONE_SIGN_CHECK) {
  if (-not (Test-Path -LiteralPath $File -PathType Leaf)) { throw "check mode: no such file: $File" }
  Add-Content -LiteralPath $env:SYNCLONE_SIGN_CHECK -Value (Resolve-Path -LiteralPath $File).Path -Encoding utf8
  Write-Host "Sign command check: would sign $File"
  exit 0
}

foreach ($v in 'ARTIFACT_SIGNING_ENDPOINT', 'ARTIFACT_SIGNING_ACCOUNT', 'ARTIFACT_SIGNING_PROFILE', 'ARTIFACT_SIGNING_DLIB') {
  if (-not [Environment]::GetEnvironmentVariable($v)) { throw "$v is not set" }
}
if (-not (Test-Path -LiteralPath $File)) { throw "no such file: $File" }

$meta = Join-Path ([IO.Path]::GetTempPath()) 'synclone-artifact-signing.json'
@{
  Endpoint               = $env:ARTIFACT_SIGNING_ENDPOINT
  CodeSigningAccountName = $env:ARTIFACT_SIGNING_ACCOUNT
  CertificateProfileName = $env:ARTIFACT_SIGNING_PROFILE
  # Only the GitHub OIDC sign-in (via the Azure CLI) is used.
  ExcludeCredentials     = @('ManagedIdentityCredential', 'EnvironmentCredential', 'WorkloadIdentityCredential',
    'SharedTokenCacheCredential', 'VisualStudioCredential', 'VisualStudioCodeCredential',
    'AzurePowerShellCredential', 'AzureDeveloperCliCredential', 'InteractiveBrowserCredential')
} | ConvertTo-Json | Set-Content -LiteralPath $meta -Encoding utf8

# The newest x64 signtool from the Windows SDK.
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
  Sort-Object { [version]($_.Directory.Parent.Name) } | Select-Object -Last 1
if (-not $signtool) { throw 'signtool.exe was not found (Windows SDK)' }

for ($attempt = 1; $attempt -le 3; $attempt++) {
  & $signtool.FullName sign /v /fd SHA256 /tr 'http://timestamp.acs.microsoft.com' /td SHA256 `
    /dlib $env:ARTIFACT_SIGNING_DLIB /dmdf $meta $File
  if ($LASTEXITCODE -eq 0) { break }
  if ($attempt -eq 3) { throw "signing $File failed" }
  Start-Sleep -Seconds (5 * $attempt)
}
$sig = Get-AuthenticodeSignature -LiteralPath $File
if ($sig.Status -ne 'Valid') { throw "$File is not validly signed after signing: $($sig.Status)" }
Write-Host "Signed $File ($($sig.SignerCertificate.Subject))"
