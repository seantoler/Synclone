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
# file, nothing is signed. The script confirms it was started with one
# existing file, writes the signing metadata exactly as a real run would
# (with placeholder values) and checks it, then appends the file's path to
# the log, so the workflow can see Tauri ran the exact sign command for
# every file it would sign.
#
# Under Windows PowerShell 5.1 (which Tauri used until D-042),
# Set-Content -Encoding utf8 writes a byte-order mark. The signing library
# cannot parse metadata JSON with one and signtool then reports only "An
# unexpected internal error has occurred" (D-041), so the metadata is written
# as UTF-8 without a BOM.
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = 'Stop'
$check = [bool]$env:SYNCLONE_SIGN_CHECK

# Started as Windows PowerShell 5.1 from a pwsh 7 process, the script
# inherits pwsh 7's PSModulePath and cannot autoload 5.1's own modules
# (Get-AuthenticodeSignature: CouldNotAutoloadMatchingModule, D-042). The
# workflow runs it with pwsh; this keeps 5.1 working too.
if ($PSVersionTable.PSEdition -ne 'Core') {
  $env:PSModulePath = @(
    (Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'WindowsPowerShell\Modules'),
    (Join-Path $env:ProgramFiles 'WindowsPowerShell\Modules'),
    [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')
  ) -join ';'
}

if (-not (Test-Path -LiteralPath $File -PathType Leaf)) { throw "no such file: $File" }
if (-not $check) {
  foreach ($v in 'ARTIFACT_SIGNING_ENDPOINT', 'ARTIFACT_SIGNING_ACCOUNT', 'ARTIFACT_SIGNING_PROFILE', 'ARTIFACT_SIGNING_DLIB') {
    if (-not [Environment]::GetEnvironmentVariable($v)) { throw "$v is not set" }
  }
}

$meta = Join-Path ([IO.Path]::GetTempPath()) 'synclone-artifact-signing.json'
$json = [ordered]@{
  Endpoint               = if ($check) { 'https://check.invalid/' } else { $env:ARTIFACT_SIGNING_ENDPOINT }
  CodeSigningAccountName = if ($check) { 'check' } else { $env:ARTIFACT_SIGNING_ACCOUNT }
  CertificateProfileName = if ($check) { 'check' } else { $env:ARTIFACT_SIGNING_PROFILE }
  # Only the GitHub OIDC sign-in (via the Azure CLI) is used.
  ExcludeCredentials     = @('ManagedIdentityCredential', 'EnvironmentCredential', 'WorkloadIdentityCredential',
    'SharedTokenCacheCredential', 'VisualStudioCredential', 'VisualStudioCodeCredential',
    'AzurePowerShellCredential', 'AzureDeveloperCliCredential', 'InteractiveBrowserCredential')
} | ConvertTo-Json
[IO.File]::WriteAllText($meta, $json, (New-Object Text.UTF8Encoding $false))
$bytes = [IO.File]::ReadAllBytes($meta)
if ($bytes.Length -eq 0 -or $bytes[0] -ne [byte][char]'{') { throw "signing metadata $meta must start with '{' (no byte-order mark)" }

if ($check) {
  # The command used after signing must load in this host.
  $null = Get-AuthenticodeSignature -LiteralPath $File
  Add-Content -LiteralPath $env:SYNCLONE_SIGN_CHECK -Value (Resolve-Path -LiteralPath $File).Path -Encoding utf8
  Write-Host "Sign command check: would sign $File"
  exit 0
}

# The newest x64 signtool from the Windows SDK.
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" |
  Sort-Object { [version]($_.Directory.Parent.Name) } | Select-Object -Last 1
if (-not $signtool) { throw 'signtool.exe was not found (Windows SDK)' }

for ($attempt = 1; $attempt -le 3; $attempt++) {
  # Tauri shows only stderr when the command fails, so signtool's own
  # output (with the signing library's error) goes there on failure.
  $ErrorActionPreference = 'Continue'
  $out = & $signtool.FullName sign /v /fd SHA256 /tr 'http://timestamp.acs.microsoft.com' /td SHA256 `
    /dlib $env:ARTIFACT_SIGNING_DLIB /dmdf $meta $File 2>&1 | ForEach-Object { "$_" }
  $code = $LASTEXITCODE
  $ErrorActionPreference = 'Stop'
  if ($code -eq 0) { $out | ForEach-Object { Write-Host $_ }; break }
  [Console]::Error.WriteLine("signtool attempt $attempt for $File failed (exit $code):")
  $out | ForEach-Object { [Console]::Error.WriteLine($_) }
  if ($attempt -eq 3) { throw "signing $File failed" }
  Start-Sleep -Seconds (5 * $attempt)
}
$sig = Get-AuthenticodeSignature -LiteralPath $File
if ($sig.Status -ne 'Valid') { throw "$File is not validly signed after signing: $($sig.Status)" }
Write-Host "Signed $File ($($sig.SignerCertificate.Subject))"
