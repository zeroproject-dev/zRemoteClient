# Build a self-contained, local Windows x64 prototype. Never copies profiles or credentials.
[CmdletBinding()]
param(
  [string]$Root="$env:LOCALAPPDATA\zRemoteClient-lab",
  [string]$Toolchain='C:\Strawberry\c',
  [switch]$Verify,
  [switch]$VerifyWindows,
  [switch]$VerifyMemory,
  [switch]$Stage,
  [switch]$Run
)
if ($VerifyMemory -and $VerifyWindows) { throw 'Ejecuta las verificaciones de memoria y teclado por separado.' }
if ($VerifyWindows -or $VerifyMemory) { $Verify=$true }
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
$previousTarget=$env:CARGO_TARGET_DIR
$previousOutput=$env:ZRC_TEST_OUTPUT
$previousAdapter=$env:ZRC_ADAPTER
Push-Location -LiteralPath "$PSScriptRoot\.."
try {
    $package = & "$PSScriptRoot\desktop-metadata.ps1"
    $product = $package.metadata.desktop.'product-name'
    $env:CARGO_TARGET_DIR=Join-Path $Root 'cargo'
    $native=Join-Path $Root 'native'
    $adapter=Get-Item -LiteralPath "$native\zrc-adapter.dll" -ErrorAction SilentlyContinue
    $sources=Get-Item -LiteralPath 'lab\rdp\adapter.c','lab\freerdp.lock','scripts\native.ps1'
    if (!$adapter -or ($sources | Where-Object { $_.LastWriteTimeUtc -gt $adapter.LastWriteTimeUtc })) {
        & "$PSScriptRoot\native.ps1" -Root $Root -Toolchain $Toolchain
    }
    # Keep the running client's executable and loaded libraries together.
    $distribution=if ($Stage) { 'dist\windows-x64-next' } else { 'dist\windows-x64' }
    $destination=Join-Path (Get-Location) $distribution
    if ($Verify) {
        $destination=Join-Path $Root 'test-desktop'
        cargo build --locked --profile lab -p $package.name --features test-desktop
    } else {
        cargo build --locked --profile lab -p $package.name
    }
    New-Item -Path $destination -ItemType Directory -Force | Out-Null
    # Use the x64 redistributable from the build tools, never an arbitrary
    # runtime from PATH. The target machine may have no global VC++ runtime.
    $roots = @($env:VCToolsRedistDir)
    foreach ($base in ($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if ($base) { $roots += "$base\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*" }
    }
    $crt=foreach ($base in $roots) {
        if ($base) {
            Get-Item -Path (Join-Path $base 'x64\Microsoft.VC*.CRT\vcruntime140.dll') -ErrorAction SilentlyContinue
        }
    }
    $runtime=$crt | Sort-Object { $_.VersionInfo.FileVersionRaw } -Descending | Select-Object -First 1
    if(!$runtime) { throw 'Falta el redistribuible x64 de Visual C++ en las herramientas de compilación.' }
    Copy-Item -LiteralPath $runtime.FullName -Destination $destination -Force
    foreach($name in 'libfreerdp-client3.dll','libfreerdp3.dll','libwinpr3.dll','zrc-adapter.dll') {
        Copy-Item -LiteralPath (Join-Path $native $name) -Destination $destination -Force
    }
    foreach($name in 'libcrypto-3-x64__.dll','libssl-3-x64__.dll','libgcc_s_seh-1.dll','libwinpthread-1.dll','zlib1__.dll') {
        Copy-Item -LiteralPath (Join-Path "$Toolchain\bin" $name) -Destination $destination -Force
    }
    $exe=Join-Path $destination "$product.exe"
    $built = Get-Item -LiteralPath "$env:CARGO_TARGET_DIR\lab\$($package.name).exe"
    $info = $built.VersionInfo
    if ($info.ProductName -cne $product -or $info.CompanyName -cne $package.metadata.desktop.brand -or
        $info.ProductVersion -cne $package.version -or $info.OriginalFilename -cne "$product.exe") {
        throw 'The executable version information does not match the desktop manifest.'
    }
    Copy-Item -LiteralPath $built.FullName -Destination $exe -Force
    if (!$Verify) {
        Set-Content -LiteralPath "$destination\$product.portable" -Value $product -Encoding ascii
    }
    $env:ZRC_ADAPTER=$null
    if ($Verify) {
        $env:ZRC_TEST_OUTPUT=Join-Path $Root "ui-$([guid]::NewGuid().ToString('N'))"
        $arguments=@('--verificar')
        if ($VerifyWindows) { $arguments+='--verificar-win' }
        if ($VerifyMemory) { $arguments+='--memoria' }
        $process=Start-Process -FilePath $exe -WorkingDirectory (Get-Location).Path -ArgumentList $arguments -PassThru -WindowStyle Hidden -RedirectStandardError "$env:ZRC_TEST_OUTPUT.log"
        if(!$process.WaitForExit(90000)){throw 'Se agotó el tiempo de la prueba gráfica.'}
        if ($process.ExitCode -ne 0) {throw "Revisar $env:ZRC_TEST_OUTPUT.log"}
        if ($VerifyMemory) {
            $report=Get-Content -Path "$env:ZRC_TEST_OUTPUT/memory-*.json" | ConvertFrom-Json
            if ($report.Count -ne 10) {throw "Revisar $env:ZRC_TEST_OUTPUT"}
            $report | Sort-Object step | Select-Object step,backend,profiles,sessions,paused,
                @{n='PrivateMiB';e={[math]::Round($_.private_resident/1MB,1)}},
                @{n='TexturesMiB';e={[math]::Round($_.textures/1MB,1)}} | Format-Table
        } elseif ($VerifyWindows) {
            $report=Get-Content -LiteralPath "$env:ZRC_TEST_OUTPUT\native.json" -Raw|ConvertFrom-Json
            if (!$report.ok -or $report.fullscreen_checks -lt 2 -or $report.win_events_passed_to_guard -ne 0) {throw "Revisar $env:ZRC_TEST_OUTPUT"}
        } else {
            $report=Get-Content -LiteralPath "$env:ZRC_TEST_OUTPUT\report.json" -Raw|ConvertFrom-Json
            if ($report.Count -ne 2 -or ($report|Where-Object {!$_.ok})) {throw "Revisar $env:ZRC_TEST_OUTPUT"}
        }
        Write-Output "Resultados en $env:ZRC_TEST_OUTPUT"
    } elseif ($Run) {
        Start-Process -FilePath $exe -WorkingDirectory $destination
    }
    Write-Output $exe
} finally {
    $env:CARGO_TARGET_DIR=$previousTarget
    $env:ZRC_ADAPTER=$previousAdapter
    $env:ZRC_TEST_OUTPUT=$previousOutput
    Pop-Location
}
