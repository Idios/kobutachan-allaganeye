[CmdletBinding()]
param(
  [string]$DepsRoot = (Join-Path $env:TEMP 'allaganeye-obs-poc-deps')
)

$ErrorActionPreference = 'Stop'

$Downloads = @(
  @{
    Name = 'OBS-Studio-33.0.3-Windows-x64.zip'
    Url  = 'https://github.com/obsproject/obs-studio/releases/download/33.0.3/OBS-Studio-33.0.3-Windows-x64.zip'
    Sha  = '18A68C325ADBDA6F6082D5281021A8D1E35A6432842800618E8690B71925C107'
  },
  @{
    Name = 'OBS-Studio-33.0.3-Sources.tar.gz'
    Url  = 'https://github.com/obsproject/obs-studio/releases/download/33.0.3/OBS-Studio-33.0.3-Sources.tar.gz'
    Sha  = '784879E4CE0C5CC69A34BB6AE0ED7F0A7C5FAD59950BA04C3B43614F1DF41A0C'
  },
  @{
    Name = 'windows-deps-qt6-2026-10-23-x64.zip'
    Url  = 'https://github.com/obsproject/obs-deps/releases/download/2026-10-23/windows-deps-qt6-2026-10-23-x64.zip'
    Sha  = '78CD7A138464BB6EDCDD3B85FCD63A5A7C69E369629963F3BC395BAB74FB3F47'
  }
)

function Get-VerifiedDownload {
  param(
    [string]$Url,
    [string]$OutFile,
    [string]$ExpectedSha256
  )
  if (Test-Path $OutFile) {
    $existingSha = (Get-FileHash -Algorithm SHA256 -Path $OutFile).Hash
    if ($existingSha -eq $ExpectedSha256) {
      Write-Host "Using cached: $OutFile (SHA256 OK)"
      return
    }
    Write-Warning "Cached file SHA256 mismatch; re-downloading: $OutFile"
  }
  Write-Host "Downloading: $Url"
  Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing
  $actualSha = (Get-FileHash -Algorithm SHA256 -Path $OutFile).Hash
  if ($actualSha -ne $ExpectedSha256) {
    throw "SHA256 mismatch for ${Url}: expected $ExpectedSha256, actual $actualSha"
  }
  Write-Host "  SHA256 verified: $actualSha"
}

function Find-VsDevCmd {
  $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
  if (-not (Test-Path $vswhere)) {
    throw "vswhere.exe not found at $vswhere. Install Visual Studio Build Tools with C++ workload."
  }
  $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  if (-not $installPath) {
    throw "Visual Studio C++ x64 Build Tools not found via vswhere."
  }
  $vcvars = Join-Path $installPath 'VC\Auxiliary\Build\vcvars64.bat'
  if (-not (Test-Path $vcvars)) {
    throw "vcvars64.bat not found at $vcvars"
  }
  return $vcvars
}

function Invoke-WithVsEnv {
  param([string]$CommandLine)
  if ((Get-Command dumpbin.exe -ErrorAction SilentlyContinue) -and (Get-Command lib.exe -ErrorAction SilentlyContinue)) {
    cmd.exe /c $CommandLine
    if ($LASTEXITCODE -ne 0) { throw "Command failed ($LASTEXITCODE): $CommandLine" }
    return
  }
  $vcvars = Find-VsDevCmd
  cmd.exe /c "call `"$vcvars`" >nul && $CommandLine"
  if ($LASTEXITCODE -ne 0) { throw "Command failed ($LASTEXITCODE): $CommandLine" }
}

function New-ImportLibFromDll {
  param(
    [string]$DllPath,
    [string]$OutLibDir,
    [string]$BaseName
  )
  $defPath = Join-Path $OutLibDir "$BaseName.def"
  $libPath = Join-Path $OutLibDir "$BaseName.lib"
  $exportsTxt = Join-Path $OutLibDir "$BaseName.exports.txt"

  Invoke-WithVsEnv "dumpbin /exports `"$DllPath`" > `"$exportsTxt`""

  $lines = Get-Content -Path $exportsTxt
  $exports = New-Object System.Collections.Generic.List[string]
  $inTable = $false
  foreach ($line in $lines) {
    if ($line -match '^\s*ordinal\s+hint\s+RVA\s+name') {
      $inTable = $true
      continue
    }
    if ($inTable) {
      if ($line -match '^\s*Summary') { break }
      if ($line -match '^\s*\d+\s+[0-9A-Fa-f]+\s+[0-9A-Fa-f]+\s+([^\s\(]+)') {
        $sym = $matches[1]
        if ($sym -and $sym -ne '[NONAME]') {
          $exports.Add("    $sym")
        }
      }
    }
  }
  if ($exports.Count -eq 0) {
    throw "No exports parsed from $DllPath"
  }

  $defContent = @("LIBRARY $BaseName.dll", 'EXPORTS') + $exports
  [System.IO.File]::WriteAllLines($defPath, $defContent, (New-Object System.Text.UTF8Encoding($false)))
  Invoke-WithVsEnv "lib /nologo /def:`"$defPath`" /out:`"$libPath`" /machine:x64"
  Remove-Item -Force $exportsTxt
  Write-Host "Generated import library: $libPath ($($exports.Count) exports)"
}

$CacheDir = Join-Path $DepsRoot 'cache'
$ObsBinDir = Join-Path $DepsRoot 'obs-studio-33.0.3'
$ObsSrcRoot = Join-Path $DepsRoot 'obs-src'
$Qt6Dir = Join-Path $DepsRoot 'qt6'
$GenIncludeDir = Join-Path $DepsRoot 'generated-include'
$ObsLibDir = Join-Path $DepsRoot 'obs-libs'

New-Item -ItemType Directory -Force -Path $CacheDir, $ObsBinDir, $ObsSrcRoot, $Qt6Dir, $GenIncludeDir, $ObsLibDir | Out-Null

foreach ($item in $Downloads) {
  $outFile = Join-Path $CacheDir $item.Name
  Get-VerifiedDownload -Url $item.Url -OutFile $outFile -ExpectedSha256 $item.Sha
}

if (-not (Test-Path (Join-Path $ObsBinDir 'bin\64bit\obs64.exe'))) {
  Write-Host "Extracting OBS Studio 33.0.3 Portable ZIP..."
  Expand-Archive -Force -Path (Join-Path $CacheDir 'OBS-Studio-33.0.3-Windows-x64.zip') -DestinationPath $ObsBinDir
}

$ObsSrcDir = Join-Path $ObsSrcRoot 'obs-studio-33.0.3'
if (-not (Test-Path (Join-Path $ObsSrcDir 'libobs\obs.h'))) {
  Write-Host "Extracting OBS Studio 33.0.3 Sources..."
  tar -xzf (Join-Path $CacheDir 'OBS-Studio-33.0.3-Sources.tar.gz') -C $ObsSrcRoot
}

if (-not (Test-Path (Join-Path $Qt6Dir 'lib\cmake\Qt6\Qt6Config.cmake'))) {
  Write-Host "Extracting Qt6 deps (2026-10-23)..."
  Expand-Archive -Force -Path (Join-Path $CacheDir 'windows-deps-qt6-2026-10-23-x64.zip') -DestinationPath $Qt6Dir
}

$obsConfigHeader = @'
#pragma once
#define OBS_INSTALL_PREFIX ""
#define OBS_DATA_PATH "data"
#define OBS_PLUGIN_PATH "plugins"
#define OBS_PLUGIN_DESTINATION "plugins"
#define OBS_RELEASE_CANDIDATE 0
#define OBS_BETA 0
'@
[System.IO.File]::WriteAllText(
  (Join-Path $GenIncludeDir 'obsconfig.h'),
  $obsConfigHeader,
  (New-Object System.Text.UTF8Encoding($false))
)

New-ImportLibFromDll -DllPath (Join-Path $ObsBinDir 'bin\64bit\obs.dll') -OutLibDir $ObsLibDir -BaseName 'obs'
New-ImportLibFromDll -DllPath (Join-Path $ObsBinDir 'bin\64bit\obs-frontend-api.dll') -OutLibDir $ObsLibDir -BaseName 'obs-frontend-api'

Write-Host ''
Write-Host 'OBS 33.0.3 PoC dependencies ready:'
Write-Host "  OBS_BIN_DIR            = $ObsBinDir"
Write-Host "  OBS_SOURCE_DIR         = $ObsSrcDir"
Write-Host "  OBS_LIB_DIR            = $ObsLibDir"
Write-Host "  OBS_CONFIG_INCLUDE_DIR = $GenIncludeDir"
Write-Host "  QT6_CMAKE_PREFIX       = $Qt6Dir"
