[CmdletBinding()]
param(
  [string]$DepsRoot = (Join-Path $env:TEMP 'allaganeye-obs-poc-deps'),
  [string]$OutRoot = (Join-Path $env:TEMP 'allaganeye-obs-poc-dist'),
  [string]$FfmpegDir = ''
)

$ErrorActionPreference = 'Stop'

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$ObsSrcDir = Join-Path $DepsRoot 'obs-src\obs-studio-33.0.3'
$ObsLibDir = Join-Path $DepsRoot 'obs-libs'
$GenIncludeDir = Join-Path $DepsRoot 'generated-include'
$Qt6Dir = Join-Path $DepsRoot 'qt6'

if (-not (Test-Path (Join-Path $ObsLibDir 'obs.lib'))) {
  throw "Missing obs.lib under $ObsLibDir. Run poc-obs-plugin\scripts\Setup-Obs33Deps.ps1 first."
}

$FFmpegUrl = 'https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1.zip'
$FFmpegSha256 = 'EE25BBE9F737686B2184FF119CADA3F3DB3371E73D9A5839C63FEAEE84537D4E'

# 1. Build allaganeye.exe (native Rust CLI)
Write-Host 'Building allaganeye-cli (release)...'
cargo build --release -p allaganeye-cli --manifest-path (Join-Path $RepoRoot 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'cargo build allaganeye-cli failed' }
$CliExe = Join-Path $RepoRoot 'target\release\allaganeye.exe'

# 2. Build standalone Rust core staticlib
Write-Host 'Building allaganeye-obs-poc-core (release staticlib)...'
$RustCoreManifest = Join-Path $RepoRoot 'poc-obs-plugin\rust-core\Cargo.toml'
cargo build --release --manifest-path $RustCoreManifest
if ($LASTEXITCODE -ne 0) { throw 'cargo build allaganeye-obs-poc-core failed' }
$RustCoreLib = Join-Path $RepoRoot 'poc-obs-plugin\rust-core\target\release\allaganeye_obs_poc_core.lib'
if (-not (Test-Path $RustCoreLib)) {
  throw "Expected staticlib not found: $RustCoreLib"
}

# 3. Build C++20 Qt6 shim DLL via CMake
$ShimSrc = Join-Path $RepoRoot 'poc-obs-plugin\cpp-shim'
$ShimBuild = Join-Path $OutRoot 'cmake-build'
New-Item -ItemType Directory -Force -Path $ShimBuild | Out-Null

Write-Host 'Configuring & building allaganeye-obs.dll...'
cmake -S $ShimSrc -B $ShimBuild -A x64 `
  "-DCMAKE_PREFIX_PATH=$Qt6Dir" `
  "-DOBS_SOURCE_DIR=$ObsSrcDir" `
  "-DOBS_LIB_DIR=$ObsLibDir" `
  "-DOBS_CONFIG_INCLUDE_DIR=$GenIncludeDir" `
  "-DRUST_CORE_LIB=$RustCoreLib"
if ($LASTEXITCODE -ne 0) { throw 'CMake configure failed' }

cmake --build $ShimBuild --config Release
if ($LASTEXITCODE -ne 0) { throw 'CMake build failed' }

$PluginDll = Get-ChildItem -Path $ShimBuild -Recurse -Filter 'allaganeye-obs.dll' | Select-Object -First 1
if (-not $PluginDll) {
  throw "allaganeye-obs.dll not found under $ShimBuild"
}

# 4. Prepare self-contained FFmpeg n8.1.3 LGPLv3 shared directory
if (-not $FfmpegDir) {
  $ffCacheZip = Join-Path $DepsRoot 'cache\ffmpeg-n8.1.3-win64-lgpl-shared-8.1.zip'
  $ffExtract = Join-Path $DepsRoot 'ffmpeg-n8.1.3'
  if (-not (Test-Path $ffCacheZip)) {
    New-Item -ItemType Directory -Force -Path (Split-Path $ffCacheZip) | Out-Null
    Write-Host "Downloading BtbN FFmpeg n8.1.3..."
    Invoke-WebRequest -Uri $FFmpegUrl -OutFile $ffCacheZip -UseBasicParsing
  }
  $actualSha = (Get-FileHash -Algorithm SHA256 -Path $ffCacheZip).Hash
  if ($actualSha -ne $FFmpegSha256) {
    throw "FFmpeg SHA256 mismatch: expected $FFmpegSha256, actual $actualSha"
  }
  if (-not (Test-Path $ffExtract)) {
    New-Item -ItemType Directory -Force -Path $ffExtract | Out-Null
    Expand-Archive -Force -Path $ffCacheZip -DestinationPath $ffExtract
  }
  $ffRoot = Get-ChildItem -Path $ffExtract -Directory | Select-Object -First 1
  $FfmpegDir = $ffRoot.FullName
}

$FfmpegBinSrc = if (Test-Path (Join-Path $FfmpegDir 'bin\ffmpeg.exe')) { Join-Path $FfmpegDir 'bin' } else { $FfmpegDir }
$FfmpegLicenseSrc = if (Test-Path (Join-Path $FfmpegDir 'LICENSE.txt')) { Join-Path $FfmpegDir 'LICENSE.txt' } else { '' }

# 5. Stage OBS 33 self-contained plugin folder
$PluginsRoot = Join-Path $OutRoot 'plugins'
$StageDir = Join-Path $PluginsRoot 'allaganeye-obs'
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir 'data'), (Join-Path $StageDir 'ffmpeg') | Out-Null

Copy-Item -Force $PluginDll.FullName (Join-Path $StageDir 'allaganeye-obs.dll')
Copy-Item -Force (Join-Path $ShimSrc 'data\manifest.json') (Join-Path $StageDir 'data\manifest.json')
Copy-Item -Force $CliExe (Join-Path $StageDir 'allaganeye.exe')
Copy-Item -Force (Join-Path $FfmpegBinSrc 'ffmpeg.exe') (Join-Path $StageDir 'ffmpeg\')
Copy-Item -Force (Join-Path $FfmpegBinSrc 'ffprobe.exe') (Join-Path $StageDir 'ffmpeg\')
Get-ChildItem -Path $FfmpegBinSrc -Filter '*.dll' | Copy-Item -Force -Destination (Join-Path $StageDir 'ffmpeg\')
if ($FfmpegLicenseSrc) {
  Copy-Item -Force $FfmpegLicenseSrc (Join-Path $StageDir 'ffmpeg\LICENSE.txt')
}
Copy-Item -Force (Join-Path $RepoRoot 'LICENSE') (Join-Path $StageDir 'LICENSE')
$gplNotice = @'
allaganeye-obs.dll links against OBS Studio headers/libraries (GPLv2+) and Qt6 (LGPLv3/GPLv3).
allaganeye.exe is licensed under MIT (see LICENSE).
FFmpeg is licensed under LGPLv3 (see ffmpeg\LICENSE.txt).
'@
[System.IO.File]::WriteAllText((Join-Path $StageDir 'LICENSE-OBS-PLUGIN.txt'), $gplNotice, (New-Object System.Text.UTF8Encoding($false)))

# 6. Build Portable OBS ZIP
$ZipPath = Join-Path $OutRoot 'allaganeye-obs-plugin-poc-windows.zip'
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Force -Path $StageDir -DestinationPath $ZipPath
$ZipSizeMb = [math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
Write-Host "Staged plugin: $StageDir"
Write-Host "Portable ZIP:  $ZipPath ($ZipSizeMb MB)"

# 7. Optionally compile Inno Setup installer if ISCC.exe is installed
$iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
  $candidate = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
  if (Test-Path $candidate) { $iscc = $candidate }
}
if ($iscc) {
  $IssPath = Join-Path $RepoRoot 'poc-obs-plugin\installer\allaganeye-obs-poc.iss'
  Write-Host "Compiling Inno Setup installer via $iscc..."
  & $iscc "/DPluginStageDir=$StageDir" "/DOutputDir=$OutRoot" $IssPath
  if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
  $InstallerPath = Join-Path $OutRoot 'allaganeye-obs-plugin-poc-windows-installer.exe'
  $InstSizeMb = [math]::Round((Get-Item $InstallerPath).Length / 1MB, 2)
  Write-Host "Installer EXE: $InstallerPath ($InstSizeMb MB)"
} else {
  Write-Warning 'ISCC.exe (Inno Setup 6) not found; skipped installer compilation.'
}
