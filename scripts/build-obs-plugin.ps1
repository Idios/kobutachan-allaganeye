<#
.SYNOPSIS
Build standalone distribution assets for the Allagan Eye OBS Studio 33+ plugin.

.DESCRIPTION
Stages allaganeye-obs.dll, data/manifest.json, allaganeye.exe, BtbN LGPLv3
FFmpeg n8.1.3 shared DLLs, license notices, README-obs-plugin.txt, and
integrity-manifest.json under build/obs-plugin/allaganeye-obs/.
Creates dist/allaganeye-obs-plugin-v<version>-windows.zip and, when ISCC.exe
is available, dist/allaganeye-obs-plugin-v<version>-windows-installer.exe.
Dot-source without -Version to load helper functions for Pester tests.
#>
[CmdletBinding()]
param(
  [string]$Version = '',
  [string]$PluginDllPath = '',
  [string]$CliExePath = '',
  [string]$FfmpegDir = '',
  [string]$IsccPath = '',
  [switch]$SkipArchive,
  [switch]$SkipInstaller,
  [switch]$RequireInstaller
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$ProgressPreference = 'SilentlyContinue'

# Keep BtbN FFmpeg pins synchronized with scripts/build-portable-zip.ps1 (#705).
$ObsFFmpegVersion = '8.1'
$ObsFFmpegBuildTag = 'autobuild-2026-11-30-12-45'
$ObsFFmpegAsset = 'ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1'
$ObsFFmpegUrl = "https://github.com/BtbN/FFmpeg-Builds/releases/download/$ObsFFmpegBuildTag/$ObsFFmpegAsset.zip"
$ObsFFmpegSha256 = 'EE25BBE9F737686B2184FF119CADA3F3DB3371E73D9A5839C63FEAEE84537D4E'

function Assert-ObsSafeVersion {
  param(
    [Parameter(Mandatory = $true)][string]$Value
  )
  if ($Value -notmatch '^[0-9A-Za-z._-]+$' -or $Value.Contains('..')) {
    throw "Invalid -Version value '$Value': expected [0-9A-Za-z._-]+ without '..'"
  }
}

function Invoke-ObsDownload {
  param(
    [Parameter(Mandatory = $true)][string]$Uri,
    [Parameter(Mandatory = $true)][string]$OutPath,
    [Parameter(Mandatory = $true)][string]$ExpectedSha256
  )
  $partPath = "$OutPath.part"
  if (Test-Path -LiteralPath $partPath) {
    Remove-Item -Force -LiteralPath $partPath
  }
  Write-Host "Downloading $Uri"
  try {
    Invoke-WebRequest -Uri $Uri -OutFile $partPath -UseBasicParsing
    $actual = (Get-FileHash -Algorithm SHA256 -Path $partPath).Hash
    if ($actual -ne $ExpectedSha256.ToUpperInvariant()) {
      throw "SHA256 mismatch for ${Uri}: expected $ExpectedSha256, actual $actual"
    }
    Move-Item -Force -LiteralPath $partPath -Destination $OutPath
    Write-Host "  SHA256 verified: $actual"
  }
  catch {
    if (Test-Path -LiteralPath $partPath) {
      Remove-Item -Force -LiteralPath $partPath -ErrorAction SilentlyContinue
    }
    throw
  }
}

function Assert-ObsFFmpegLayout {
  param(
    [Parameter(Mandatory = $true)][string]$ExtractDir
  )
  $root = Get-ChildItem -LiteralPath $ExtractDir -Directory | Select-Object -First 1
  if (-not $root) {
    throw "FFmpeg root directory not found under $ExtractDir"
  }
  $bin = Join-Path $root.FullName 'bin'
  $license = Join-Path $root.FullName 'LICENSE.txt'
  if (-not (Test-Path -LiteralPath $bin)) {
    throw "FFmpeg bin directory not found: $bin"
  }
  if (-not (Test-Path -LiteralPath $license)) {
    throw "FFmpeg LICENSE.txt not found: $license"
  }
  return [pscustomobject]@{
    Root    = $root.FullName
    Bin     = $bin
    License = $license
  }
}

function Get-ObsFFmpegSourceRef {
  param(
    [Parameter(Mandatory = $true)][string]$AssetName
  )
  if ($AssetName -match '^ffmpeg-n[^-]+-[0-9]+-g([0-9a-f]+)-') {
    return $matches[1]
  }
  if ($AssetName -match '^ffmpeg-(n\d+(?:\.\d+)+)-[A-Za-z]') {
    return $matches[1]
  }
  throw "Cannot extract upstream source ref from asset name: $AssetName"
}

function Format-ObsReadmeContent {
  param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$FFmpegVersion,
    [Parameter(Mandatory = $true)][string]$FFmpegBuildTag,
    [Parameter(Mandatory = $true)][string]$FFmpegSourceRef
  )
  return @"
# Allagan Eye OBS Plugin v$Version (OBS Studio 33 以降向け)

OBS Studio 33 以降でフロントライン録画の試合分割・書き出し・ミニマップ提案・KO/ASSIST 切り抜きを完結させるためのプラグインです。
``allaganeye-obs.dll``・``allaganeye.exe``・FFmpeg LGPLv3 を同梱しているため、本体 Portable ZIP がなくても単体で動作します。

## 動作要件

- Windows 10 / 11 (x64)
- OBS Studio 33.0 以降（旧 ``bin\64bit`` 配置および OBS 32 以前は非対応）

## 導入方法

### 通常版 OBS Studio（インストーラ ``.exe``）

1. OBS Studio を終了します（起動中は導入・削除が阻止されます）。
2. ``allaganeye-obs-plugin-v$Version-windows-installer.exe`` を実行します。
   未署名バイナリのため SmartScreen（「WindowsによってPCが保護されました」）が表示された場合は、「詳細情報」→「実行」で続行してください。
3. UAC 確認を承認すると ``C:\ProgramData\obs-studio\plugins\allaganeye-obs\`` へ配置されます。

### Portable 版 OBS Studio（``.zip``）

1. ダウンロードした ``allaganeye-obs-plugin-v$Version-windows.zip`` のプロパティを開き、「セキュリティ」の「許可する」にチェックを入れてから展開します。
2. 展開された ``allaganeye-obs`` フォルダを ``<OBS フォルダ>\plugins\allaganeye-obs\`` へ配置します。

## 使い方

1. OBS Studio を起動し、メニューの「ドック」→「Allagan Eye」を開きます。
2. 既定の実行モードは「案 3b（録画中に輝度サンプルを収集し、停止直後に自動実行）」です。MKV 録画かつ検知経路が ``standard`` の場合のみ「案 3（録画中に -c copy で並行切り抜き）」へ切り替えられます（Hybrid MP4 / MP4 では末尾欠落を防ぐため自動で案 3b に切り替わります）。
3. 検知経路は ``standard`` / ``masked`` / ``vtuber`` を選択できます。``masked`` / ``vtuber`` では録画中の生フレームフックを使わず、録画停止後にフルスキャンが実行されます。
4. 出力先には既存 GUI / CLI と同じ ``<録画名>_allaganeye\metadata.json`` と MP4 が保存されるため、境界の微調整は既存 GUI（``allaganeye-gui.exe``）へそのまま引き継げます。

## アンインストール

### 通常版 OBS Studio（インストーラ ``.exe``）

1. OBS Studio を終了します。
2. Windows「設定」→「アプリ」から「Allagan Eye OBS Plugin」をアンインストールします。
   ``C:\ProgramData\obs-studio\plugins\allaganeye-obs\`` 配下の全ファイルが削除されます。
3. アンインストール時の確認ダイアログで ``%AppData%\obs-studio\plugin_config\allaganeye-obs\config.json`` を削除するか残すかを選べます。
   サイレント削除時は既定で残置され、``/DELETECONFIG=1`` を明示指定したときのみ削除されます。
   注意: 標準ユーザーとは別の管理者アカウントで UAC 昇格した場合、``{userappdata}`` は昇格先アカウントの ``%AppData%`` を指します。

### Portable 版 OBS Studio（``.zip``）

OBS Studio を終了し、``<OBS フォルダ>\plugins\allaganeye-obs\`` フォルダを削除してください。

## 整合性チェックとライセンス

起動時に ``integrity-manifest.json`` を使って同梱ファイルの存在とサイズを検査します（削除しないでください）。異常時のログは ``%AppData%\obs-studio\plugin_config\allaganeye-obs\logs\`` に出力されます。

- ``allaganeye-obs.dll``: GPLv2+（libobs・``obs-websocket-api.h``）および Qt6（LGPLv3 / GPLv3）。詳細は ``LICENSE-OBS-PLUGIN.txt``。
- ``allaganeye.exe``: MIT（詳細は ``LICENSE``）。
- ``ffmpeg\``: LGPLv3（全文は ``ffmpeg\LICENSE.txt``）。
  Build: ffmpeg n$FFmpegVersion win64-lgpl-shared ($FFmpegBuildTag)
  Source: https://git.ffmpeg.org/ffmpeg.git (ref $FFmpegSourceRef)
  Build scripts: https://github.com/BtbN/FFmpeg-Builds
"@
}

function Format-ObsLicenseNotice {
  return @'
Allagan Eye OBS Plugin — Third-Party License Notice

1. allaganeye-obs.dll
   Links against OBS Studio libobs / obs-frontend-api / obs-websocket-api.h (GPLv2+)
   and Qt6 Widgets / Core / Gui (LGPLv3 / GPLv3).
   Upstream OBS Studio source: https://github.com/obsproject/obs-studio (tag 33.0.3)
   Upstream Qt6 source: https://code.qt.io/cgit/qt/
   Plugin source: https://github.com/Idios/kobutachan-allaganeye

2. allaganeye.exe
   Licensed under the MIT License (see LICENSE in this directory).
   Invoked as a separate subprocess by allaganeye-obs.dll.

3. ffmpeg\ (ffmpeg.exe, ffprobe.exe, shared DLLs)
   Licensed under LGPLv3 (full text in ffmpeg\LICENSE.txt).
   Distributed as an unmodified BtbN/FFmpeg-Builds win64-lgpl-shared archive.
   Build scripts: https://github.com/BtbN/FFmpeg-Builds
   FFmpeg upstream source: https://git.ffmpeg.org/ffmpeg.git
'@
}

function New-ObsIntegrityManifest {
  param(
    [Parameter(Mandatory = $true)][string]$PayloadDir
  )
  $manifestName = 'integrity-manifest.json'
  $entries = @()
  $base = (Resolve-Path -LiteralPath $PayloadDir).Path
  Get-ChildItem -LiteralPath $PayloadDir -Recurse -File | Sort-Object FullName | ForEach-Object {
    if ($_.Name -eq $manifestName) { return }
    if ($_.Extension -eq '.pyc') { return }
    $rel = $_.FullName.Substring($base.Length).TrimStart('\', '/')
    $relPosix = $rel -replace '\\', '/'
    if ($relPosix -match '(^|/)\.[^/]') { return }
    $entries += [pscustomobject]@{
      path = $relPosix
      size = $_.Length
      tolerance_bytes = 0
    }
  }
  $manifest = [ordered]@{
    version = 1
    generated_at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    files = @($entries)
  }
  return ($manifest | ConvertTo-Json -Depth 4)
}

function Resolve-IsccPath {
  param(
    [string]$ExplicitPath = ''
  )
  if ($ExplicitPath) {
    if (-not (Test-Path -LiteralPath $ExplicitPath)) {
      throw "ISCC.exe not found at explicit path: $ExplicitPath"
    }
    return (Resolve-Path -LiteralPath $ExplicitPath).Path
  }
  $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
  if ($cmd) { return $cmd.Source }
  $candidates = @()
  if (${env:ProgramFiles(x86)}) {
    $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
    $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 7\ISCC.exe')
  }
  if ($env:ProgramFiles) {
    $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
    $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe')
  }
  if ($env:LOCALAPPDATA) {
    $candidates += (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
  }
  foreach ($candidate in $candidates) {
    if (Test-Path -LiteralPath $candidate) { return $candidate }
  }
  return $null
}

# Dot-sourced without -Version: expose helpers only.
if ([string]::IsNullOrEmpty($Version)) { return }

Assert-ObsSafeVersion -Value $Version

$RepoRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$BuildRoot = Join-Path $RepoRoot 'build\obs-plugin'
$StageDir = Join-Path $BuildRoot 'allaganeye-obs'
$FFmpegExtract = Join-Path $BuildRoot 'ffmpeg-extracted'
$FFmpegZip = Join-Path $BuildRoot 'ffmpeg.zip'
$DistDir = Join-Path $RepoRoot 'dist'
$ZipPath = Join-Path $DistDir "allaganeye-obs-plugin-v$Version-windows.zip"
$InstallerExe = Join-Path $DistDir "allaganeye-obs-plugin-v$Version-windows-installer.exe"
$ManifestSrc = Join-Path $RepoRoot 'obs-plugin\data\manifest.json'
$LicenseSrc = Join-Path $RepoRoot 'LICENSE'
$IssPath = Join-Path $RepoRoot 'obs-plugin\installer\allaganeye-obs.iss'
$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)

$ResolvedCli = if ($CliExePath) { $CliExePath } else { Join-Path $RepoRoot 'target\release\allaganeye.exe' }
if (-not (Test-Path -LiteralPath $ResolvedCli)) {
  throw "Rust CLI binary not found at $ResolvedCli. Build allaganeye-cli in release mode first."
}
if (-not $PluginDllPath) {
  throw 'Pass -PluginDllPath pointing to the built allaganeye-obs.dll.'
}
if (-not (Test-Path -LiteralPath $PluginDllPath)) {
  throw "OBS plugin DLL not found at $PluginDllPath."
}

foreach ($dir in @($StageDir, $FFmpegExtract)) {
  if (Test-Path -LiteralPath $dir) { Remove-Item -Recurse -Force -LiteralPath $dir }
}
New-Item -ItemType Directory -Force -Path $BuildRoot, $DistDir, (Join-Path $StageDir 'data'), (Join-Path $StageDir 'ffmpeg') | Out-Null

# 1. Stage plugin binary, manifest, and standalone Rust CLI
Copy-Item -Force -LiteralPath $PluginDllPath -Destination (Join-Path $StageDir 'allaganeye-obs.dll')
Copy-Item -Force -LiteralPath $ManifestSrc -Destination (Join-Path $StageDir 'data\manifest.json')
Copy-Item -Force -LiteralPath $ResolvedCli -Destination (Join-Path $StageDir 'allaganeye.exe')

# 2. Stage BtbN LGPLv3 FFmpeg shared build
$FFmpegSourceRef = Get-ObsFFmpegSourceRef -AssetName $ObsFFmpegAsset
if ($FfmpegDir) {
  $ffmpegBin = if (Test-Path -LiteralPath (Join-Path $FfmpegDir 'bin\ffmpeg.exe')) { Join-Path $FfmpegDir 'bin' } else { $FfmpegDir }
  $ffmpegLicense = Join-Path $FfmpegDir 'LICENSE.txt'
  if (-not (Test-Path -LiteralPath $ffmpegLicense)) {
    throw "FFmpeg LICENSE.txt not found under $FfmpegDir"
  }
} else {
  $cacheDir = $env:ALLAGANEYE_BUILD_CACHE_DIR
  if (Test-Path -LiteralPath $FFmpegZip) { Remove-Item -Force -LiteralPath $FFmpegZip }
  if ($cacheDir) {
    $cachedZip = Join-Path $cacheDir "$ObsFFmpegAsset.zip"
    if (Test-Path -LiteralPath $cachedZip) {
      $hash = (Get-FileHash -Algorithm SHA256 -Path $cachedZip).Hash
      if ($hash -eq $ObsFFmpegSha256.ToUpperInvariant()) {
        Copy-Item -Force -LiteralPath $cachedZip -Destination $FFmpegZip
        Write-Host "Using cached FFmpeg zip: $cachedZip"
      } else {
        Write-Host 'Cached FFmpeg zip SHA256 mismatch, re-downloading'
      }
    }
  }
  if (-not (Test-Path -LiteralPath $FFmpegZip)) {
    Invoke-ObsDownload -Uri $ObsFFmpegUrl -OutPath $FFmpegZip -ExpectedSha256 $ObsFFmpegSha256
    if ($cacheDir) {
      New-Item -ItemType Directory -Force -Path $cacheDir | Out-Null
      Copy-Item -Force -LiteralPath $FFmpegZip -Destination (Join-Path $cacheDir "$ObsFFmpegAsset.zip")
    }
  }
  Expand-Archive -Force -Path $FFmpegZip -DestinationPath $FFmpegExtract
  $layout = Assert-ObsFFmpegLayout -ExtractDir $FFmpegExtract
  $ffmpegBin = $layout.Bin
  $ffmpegLicense = $layout.License
}

$ffmpegDest = Join-Path $StageDir 'ffmpeg'
Copy-Item -Force -LiteralPath (Join-Path $ffmpegBin 'ffmpeg.exe') -Destination $ffmpegDest
Copy-Item -Force -LiteralPath (Join-Path $ffmpegBin 'ffprobe.exe') -Destination $ffmpegDest
Get-ChildItem -LiteralPath $ffmpegBin -Filter '*.dll' | Copy-Item -Force -Destination $ffmpegDest
Copy-Item -Force -LiteralPath $ffmpegLicense -Destination (Join-Path $ffmpegDest 'LICENSE.txt')

# 3. Stage licenses and user README
Copy-Item -Force -LiteralPath $LicenseSrc -Destination (Join-Path $StageDir 'LICENSE')
[System.IO.File]::WriteAllText((Join-Path $StageDir 'LICENSE-OBS-PLUGIN.txt'), (Format-ObsLicenseNotice), $Utf8NoBom)
$readme = Format-ObsReadmeContent -Version $Version -FFmpegVersion $ObsFFmpegVersion -FFmpegBuildTag $ObsFFmpegBuildTag -FFmpegSourceRef $FFmpegSourceRef
[System.IO.File]::WriteAllText((Join-Path $StageDir 'README-obs-plugin.txt'), $readme, $Utf8NoBom)

# 4. Generate BOM-less integrity-manifest.json
$manifestJson = New-ObsIntegrityManifest -PayloadDir $StageDir
[System.IO.File]::WriteAllText((Join-Path $StageDir 'integrity-manifest.json'), $manifestJson, $Utf8NoBom)
Write-Host "Staged OBS plugin payload: $StageDir"

# 5. Portable OBS ZIP
if (-not $SkipArchive) {
  if (Test-Path -LiteralPath $ZipPath) { Remove-Item -Force -LiteralPath $ZipPath }
  Compress-Archive -Force -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal
  Write-Host "Built Portable OBS ZIP: $ZipPath"
}

# 6. Inno Setup installer
if (-not $SkipInstaller) {
  $resolvedIscc = Resolve-IsccPath -ExplicitPath $IsccPath
  if (-not $resolvedIscc) {
    if ($RequireInstaller) {
      throw 'ISCC.exe not found and -RequireInstaller was specified.'
    }
    Write-Warning 'ISCC.exe not found; skipped Inno Setup installer compilation.'
  } else {
    if (Test-Path -LiteralPath $InstallerExe) { Remove-Item -Force -LiteralPath $InstallerExe }
    Write-Host "Compiling Inno Setup installer via $resolvedIscc..."
    & $resolvedIscc "/DPluginStageDir=$StageDir" "/DOutputDir=$DistDir" "/DBuildAppVersion=$Version" $IssPath
    if ($LASTEXITCODE -ne 0) {
      throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }
    if (-not (Test-Path -LiteralPath $InstallerExe)) {
      throw "Expected installer executable not found: $InstallerExe"
    }
    Write-Host "Built Inno Setup installer: $InstallerExe"
  }
}
