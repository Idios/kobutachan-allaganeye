<#
Pester v5 tests for scripts/build-obs-plugin.ps1 and obs-plugin/installer/allaganeye-obs.iss.
#>

BeforeAll {
  $script:RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
  $script:BuildScript = Join-Path $script:RepoRoot 'scripts\build-obs-plugin.ps1'
  $script:PortableScript = Join-Path $script:RepoRoot 'scripts\build-portable-zip.ps1'
  $script:IssPath = Join-Path $script:RepoRoot 'obs-plugin\installer\allaganeye-obs.iss'
  . $script:BuildScript
}

Describe 'OBS plugin file encoding (UTF-8 with BOM)' {
  It 'saves test script, build script, and .iss with UTF-8 BOM' {
    foreach ($file in @($PSCommandPath, $script:BuildScript, $script:IssPath)) {
      $bytes = [System.IO.File]::ReadAllBytes($file)
      $bytes[0] | Should -Be 0xEF
      $bytes[1] | Should -Be 0xBB
      $bytes[2] | Should -Be 0xBF
    }
  }
}

Describe 'Assert-ObsSafeVersion' {
  It 'accepts valid semver and prerelease labels' {
    { Assert-ObsSafeVersion -Value '0.5.0' } | Should -Not -Throw
    { Assert-ObsSafeVersion -Value '0.5.0-rc.1' } | Should -Not -Throw
  }

  It 'rejects path traversal and unsafe characters' {
    foreach ($bad in @('../0.5.0', '0.5.0/evil', '0.5.0 foo', '0.5..0')) {
      { Assert-ObsSafeVersion -Value $bad } | Should -Throw
    }
  }
}

Describe 'Invoke-ObsDownload' {
  BeforeAll {
    $script:TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) "build-obs-plugin-dl-$(New-Guid)"
    New-Item -ItemType Directory -Force -Path $script:TmpDir | Out-Null
  }

  AfterAll {
    if (Test-Path -LiteralPath $script:TmpDir) {
      Remove-Item -Recurse -Force -LiteralPath $script:TmpDir
    }
  }

  It 'moves .part file into place when SHA256 matches' {
    $outPath = Join-Path $script:TmpDir 'match.bin'
    $expected = '1FCD54F3ACE7BB354D466C56742E4DCE7879EB2D8E6AF99308A8967DBE6A9DE6'
    Mock Invoke-WebRequest {
      $bytes = [System.Text.Encoding]::ASCII.GetBytes('pester-match')
      [System.IO.File]::WriteAllBytes($OutFile, $bytes)
    }
    Invoke-ObsDownload -Uri 'https://example.invalid/match' -OutPath $outPath -ExpectedSha256 $expected
    Test-Path -LiteralPath $outPath | Should -Be $true
    Test-Path -LiteralPath "$outPath.part" | Should -Be $false
  }

  It 'deletes .part file and throws when SHA256 mismatches' {
    $outPath = Join-Path $script:TmpDir 'mismatch.bin'
    Mock Invoke-WebRequest {
      $bytes = [System.Text.Encoding]::ASCII.GetBytes('pester-mismatch')
      [System.IO.File]::WriteAllBytes($OutFile, $bytes)
    }
    { Invoke-ObsDownload -Uri 'https://example.invalid/mismatch' -OutPath $outPath `
        -ExpectedSha256 '0000000000000000000000000000000000000000000000000000000000000000' } |
      Should -Throw -ExpectedMessage '*SHA256 mismatch*'
    Test-Path -LiteralPath $outPath | Should -Be $false
    Test-Path -LiteralPath "$outPath.part" | Should -Be $false
  }
}

Describe 'Assert-ObsFFmpegLayout and Get-ObsFFmpegSourceRef' {
  BeforeAll {
    $script:ExtractRoot = Join-Path ([System.IO.Path]::GetTempPath()) "obs-ffmpeg-layout-$(New-Guid)"
    New-Item -ItemType Directory -Force -Path $script:ExtractRoot | Out-Null
  }

  AfterAll {
    if (Test-Path -LiteralPath $script:ExtractRoot) {
      Remove-Item -Recurse -Force -LiteralPath $script:ExtractRoot
    }
  }

  It 'throws when bin directory is missing and succeeds on valid layout' {
    $noBin = Join-Path $script:ExtractRoot 'no-bin'
    New-Item -ItemType Directory -Force -Path (Join-Path $noBin 'ffmpeg-top') | Out-Null
    { Assert-ObsFFmpegLayout -ExtractDir $noBin } | Should -Throw -ExpectedMessage '*bin directory not found*'

    $ok = Join-Path $script:ExtractRoot 'ok'
    $top = Join-Path $ok 'ffmpeg-top'
    New-Item -ItemType Directory -Force -Path (Join-Path $top 'bin') | Out-Null
    Set-Content -Path (Join-Path $top 'LICENSE.txt') -Value 'lgpl'
    $layout = Assert-ObsFFmpegLayout -ExtractDir $ok
    $layout.Bin | Should -Be (Join-Path $top 'bin')
    $layout.License | Should -Be (Join-Path $top 'LICENSE.txt')
  }

  It 'extracts commit hash or release tag and rejects invalid names' {
    Get-ObsFFmpegSourceRef -AssetName 'ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1' | Should -Be '945159fc5b'
    Get-ObsFFmpegSourceRef -AssetName 'ffmpeg-n8.1.1-win64-lgpl-shared-8.1.zip' | Should -Be 'n8.1.1'
    { Get-ObsFFmpegSourceRef -AssetName 'bad-name.zip' } | Should -Throw
  }
}

Describe 'BtbN FFmpeg pin policy and parity (#705)' {
  It 'matches monthly snapshot rules and scripts/build-portable-zip.ps1 exactly' {
    $ObsFFmpegBuildTag | Should -Match '^autobuild-\d{4}-\d{2}-(28|29|30|31)-\d{2}-\d{2}$'
    $ObsFFmpegAsset | Should -Match '^ffmpeg-n[\d.]+(-\d+-g[0-9a-f]+)?-win64-lgpl-shared-[\d.]+$'

    $portableText = Get-Content -Raw -LiteralPath $script:PortableScript
    $portableText | Should -Match ([regex]::Escape("`$FFmpegBuildTag = '$ObsFFmpegBuildTag'"))
    $portableText | Should -Match ([regex]::Escape("`$FFmpegAsset = '$ObsFFmpegAsset'"))
    $portableText | Should -Match ([regex]::Escape("`$FFmpegSha256 = '$ObsFFmpegSha256'"))
  }
}

Describe 'Format-ObsReadmeContent and Format-ObsLicenseNotice' {
  It 'includes OBS 33 install/uninstall guidance, SmartScreen, config.json rules, and licenses' {
    $readme = Format-ObsReadmeContent -Version '0.5.0' -FFmpegVersion '8.1' -FFmpegBuildTag 'autobuild-2026-11-30-12-45' -FFmpegSourceRef '945159fc5b'
    $readme | Should -Match 'OBS Studio 33'
    $readme | Should -Match 'ProgramData\\obs-studio\\plugins\\allaganeye-obs\\'
    $readme | Should -Match 'SmartScreen'
    $readme | Should -Match '/DELETECONFIG=1'
    $readme | Should -Match '\{userappdata\}'
    $readme | Should -Match 'plugins\\allaganeye-obs\\'
    $readme | Should -Match 'ドック'
    $readme | Should -Match '案 3b'
    $readme | Should -Match 'metadata\.json'
    $readme | Should -Match '945159fc5b'

    $notice = Format-ObsLicenseNotice
    $notice | Should -Match 'GPLv2\+'
    $notice | Should -Match 'Qt6'
    $notice | Should -Match 'MIT'
    $notice | Should -Match 'LGPLv3'
    $notice | Should -Match 'obs-websocket-api\.h'
  }
}

Describe 'New-ObsIntegrityManifest' {
  BeforeAll {
    $script:StageTmp = Join-Path ([System.IO.Path]::GetTempPath()) "obs-manifest-$(New-Guid)"
    New-Item -ItemType Directory -Force -Path (Join-Path $script:StageTmp 'data'), (Join-Path $script:StageTmp 'ffmpeg'), (Join-Path $script:StageTmp '.hidden') | Out-Null
    foreach ($rel in @('allaganeye-obs.dll', 'allaganeye.exe', 'data\manifest.json', 'ffmpeg\LICENSE.txt', 'LICENSE', 'LICENSE-OBS-PLUGIN.txt', 'README-obs-plugin.txt', 'integrity-manifest.json', 'skip.pyc', '.hidden\secret.txt')) {
      [System.IO.File]::WriteAllText((Join-Path $script:StageTmp $rel), 'x', [System.Text.UTF8Encoding]::new($false))
    }
  }

  AfterAll {
    if (Test-Path -LiteralPath $script:StageTmp) {
      Remove-Item -Recurse -Force -LiteralPath $script:StageTmp
    }
  }

  It 'emits sorted BOM-less JSON including required payload files and excluding manifest/.pyc/dotfiles' {
    $json = New-ObsIntegrityManifest -PayloadDir $script:StageTmp
    $json.StartsWith([char]0xFEFF) | Should -Be $false
    $parsed = $json | ConvertFrom-Json
    $parsed.version | Should -Be 1
    $paths = @($parsed.files | ForEach-Object { $_.path })
    foreach ($req in @('allaganeye-obs.dll', 'allaganeye.exe', 'data/manifest.json', 'ffmpeg/LICENSE.txt', 'LICENSE', 'LICENSE-OBS-PLUGIN.txt', 'README-obs-plugin.txt')) {
      $paths | Should -Contain $req
    }
    $paths | Should -Not -Contain 'integrity-manifest.json'
    $paths | Should -Not -Contain 'skip.pyc'
    $paths | Should -Not -Contain '.hidden/secret.txt'
    ($paths -join '|') | Should -Be ((($paths | Sort-Object) -join '|'))
  }
}

Describe 'allaganeye-obs.iss safety contract' {
  It 'enforces production AppId, fixed ProgramData dir, running-OBS guard, and safe config deletion' {
    $iss = Get-Content -Raw -LiteralPath $script:IssPath
    $iss | Should -Match '#define MyAppVersion "0\.5\.0"'
    $iss | Should -Not -Match '8E5F7B42-3C1A-4D9E-9A62-6E4C1B8D0500'
    $iss | Should -Not -Match '-poc'
    $iss | Should -Match 'DefaultDirName=\{commonappdata\}\\obs-studio\\plugins\\\{#MyPluginId\}'
    $iss | Should -Match 'DisableDirPage=yes'
    $iss | Should -Match 'ChangesEnvironment=no'
    $iss | Should -Match '\[UninstallDelete\]'
    $iss | Should -Match 'IsObsRunning'
    $iss | Should -Match 'InitializeSetup'
    $iss | Should -Match 'InitializeUninstall'
    $iss | Should -Match 'WizardSilent'
    $iss | Should -Match 'UninstallSilent'
    $iss | Should -Match '/DELETECONFIG=1'
    $iss | Should -Match 'DeleteFile\(ConfigFile\)'
    $iss | Should -Match 'RemoveDir\(ConfigDir\)'
    $iss | Should -Not -Match '\bDelTree\b'
  }
}

Describe 'Zero Python / PyInstaller residue in build-obs-plugin.ps1' {
  It 'contains no pip, python, or PyInstaller command invocations' {
    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($script:BuildScript, [ref]$tokens, [ref]$errors)
    $errors.Count | Should -Be 0
    $commands = $ast.FindAll({ param($n) $n -is [System.Management.Automation.Language.CommandAst] }, $true)
    $banned = $commands | ForEach-Object { $_.GetCommandName() } | Where-Object { $_ -match '^(pip3?|python3?|pyinstaller)(\.exe)?$' }
    @($banned).Count | Should -Be 0
  }
}
