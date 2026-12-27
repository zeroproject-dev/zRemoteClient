# Sign one local updater artifact. Never upload it or put secrets on a command line.
# Requires the official Tauri CLI 2.13.1 (or a compatible signed-version CLI).
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Artifact,
  [Parameter(Mandatory)][string]$TauriJs,
  [string]$KeyDirectory = "$env:LOCALAPPDATA\zRemoteClient-signing"
)
$ErrorActionPreference='Stop'
if (!$IsWindows) { throw 'Use the Tauri signer with your CI secret on non-Windows hosts.' }
$package=Get-Item -LiteralPath $Artifact
$cli=Get-Item -LiteralPath $TauriJs
if ($cli.Name -ne 'tauri.js') {throw 'Expected the official @tauri-apps/cli/tauri.js'}
$version=(Select-String -LiteralPath "$PSScriptRoot\..\app\Cargo.toml" -Pattern '^version = "([^"]+)"$').Matches[0].Groups[1].Value
if (!$version -or $package.Name -cnotmatch ('^zRemoteClient-'+[regex]::Escape($version)+'-(windows-(x86_64|aarch64)\.zip|linux-(x86_64|aarch64)\.AppImage|darwin-(x86_64|aarch64)\.app\.tar\.gz)$')) {
    throw 'Check package version, OS and architecture.'
}
$pub=(Get-Content -Raw -LiteralPath "$PSScriptRoot\..\app\assets\updates.pub").Trim()
if ($pub -cne (Get-Content -Raw -LiteralPath "$KeyDirectory\updates-v1.pub").Trim()) {throw 'Signing identity mismatch'}
if (Test-Path -LiteralPath "$($package.FullName).sig") {throw 'Signature already exists'}
$node=(Get-Command node.exe).Source
$start=[Diagnostics.ProcessStartInfo]::new($node)
$start.UseShellExecute=$false
$start.CreateNoWindow=$true
foreach ($arg in @($cli.FullName,'signer','sign','--app-version',$version,$package.FullName)) {
    $start.ArgumentList.Add($arg)
}
$key=[Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes("$KeyDirectory\updates-v1.dpapi"),$null,'CurrentUser')
try {
    $start.Environment['TAURI_SIGNING_PRIVATE_KEY']=[Text.Encoding]::UTF8.GetString($key)
    $start.Environment['TAURI_SIGNING_PRIVATE_KEY_PASSWORD']=''
    $null=$start.Environment.Remove('TAURI_SIGNING_PRIVATE_KEY_PATH')
    $process=[Diagnostics.Process]::Start($start)
    $process.WaitForExit()
    if ($process.ExitCode -or !(Test-Path -LiteralPath "$($package.FullName).sig")) {throw 'Signature failed'}
} finally {
    [Array]::Clear($key,0,$key.Length)
    $null=$start.Environment.Remove('TAURI_SIGNING_PRIVATE_KEY')
}
