# Windows x64, GCC UCRT64, OpenSSL and zlib from the same prefix.
[CmdletBinding()]
param(
  [string]$Root="$env:LOCALAPPDATA\zRemoteClient-lab",
  [string]$Toolchain='C:\Strawberry\c',
  [string]$SourceDirectory,
  [string]$BuildDirectory,
  [switch]$LabAudio,
  [int]$Jobs=8
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
$project=(Resolve-Path -LiteralPath "$PSScriptRoot\..").Path
$tag,$commit=(Get-Content -LiteralPath "$project\lab\freerdp.lock" -Raw).Trim().Split(' ')
if ($tag -notmatch '^3\.\d+\.\d+$' -or $commit -notmatch '^[0-9a-f]{40}$') { throw 'Invalid FreeRDP lock' }
if (!$SourceDirectory) {$SourceDirectory=Join-Path $Root "src-$tag"}
if (!$BuildDirectory) {$BuildDirectory=Join-Path $Root "build-$tag"}
$source=$SourceDirectory
$b=$BuildDirectory
$out=Join-Path $Root 'native'
$original=$env:PATH
try {
  $env:PATH="$Toolchain\bin;$original"
  New-Item -ItemType Directory -Path $out -Force | Out-Null
  if (!(Test-Path -LiteralPath "$source\.git")) {
    git clone --quiet --depth 1 --branch $tag https://github.com/FreeRDP/FreeRDP.git $source
  }
  if ((git -C $source rev-parse HEAD) -ne $commit -or (git -C $source status --porcelain)) {
    throw 'Use a clean checkout at the locked revision.'
  }
  $prefix=$Toolchain.Replace('\','/')
  $options=@(
    '-G','Ninja','-DCMAKE_BUILD_TYPE=Release',"-DCMAKE_PREFIX_PATH=$prefix","-DOPENSSL_ROOT_DIR=$prefix",
    '-DCMAKE_C_FLAGS=-D__STDC_NO_THREADS__=1 -Wno-incompatible-pointer-types',
    '-DWITH_SERVER=OFF','-DWITH_CLIENT=OFF','-DWITH_CLIENT_COMMON=ON','-DWITH_CHANNELS=ON',
    '-DWITH_CLIENT_CHANNELS=ON','-DWITH_SDL=OFF','-DWITH_AAD=OFF','-DWITH_WEBVIEW=OFF',
    '-DWITH_FFMPEG=OFF','-DWITH_MEDIA_FOUNDATION=ON','-DWITH_URIPARSER=OFF','-DWITH_WINPR_JSON=OFF','-DWITH_MANPAGES=OFF',
    '-DWITH_WINPR_TOOLS=OFF','-DBUILD_TESTING=OFF','-DUSE_UNWIND=OFF','-DWITH_MBEDTLS=OFF',
    '-DWITH_CUPS=OFF','-DWITH_FUSE=OFF','-DWITH_PCSC=OFF','-DCHANNEL_URBDRC=OFF',
    '-DCHANNEL_URBDRC_CLIENT=OFF','-DWITH_SWSCALE=OFF','-DWITH_OPENH264=OFF','-DWITH_CLIENT_SDL=OFF'
  )
  cmake -S $source -B $b @options
  cmake --build $b --target freerdp-client --parallel $Jobs
  $flags=@(
    '-shared','-std=gnu11','-O2','-Wno-deprecated-declarations','-D__STDC_NO_THREADS__=1',
    '-D_WIN32_WINNT=0x0A00',"-I$source\include","-I$source\winpr\include","-I$b","-I$b\include","-I$b\winpr\include",
    "$project\lab\rdp\adapter.c","-L$b\client\common","-L$b\libfreerdp","-L$b\winpr\libwinpr",
    '-lfreerdp-client3','-lfreerdp3','-lwinpr3','-lcrypto','-lws2_32','-o',"$out\zrc-adapter.dll"
  )
  if($LabAudio) {
    $flags=@('-DZRC_LAB_AUDIO=1')+$flags
    $flags[-1]="$out\zrc-audio-lab.dll"
  }
  gcc @flags
  foreach($file in @("$b\client\common\libfreerdp-client3.dll","$b\libfreerdp\libfreerdp3.dll","$b\winpr\libwinpr\libwinpr3.dll")){
    Copy-Item -LiteralPath $file -Destination $out -Force
  }
  Write-Output "FreeRDP $tag · $($flags[-1])"
} finally { $env:PATH=$original }
