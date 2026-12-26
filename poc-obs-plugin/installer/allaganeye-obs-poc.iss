#ifndef PluginStageDir
  #error "Pass /DPluginStageDir=<path-to-staged-allaganeye-obs> to ISCC"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

#define MyAppName "Allagan Eye OBS Plugin (PoC)"
#define MyAppVersion "0.5.0-poc"
#define MyAppPublisher "Idios"
#define MyAppURL "https://github.com/Idios/kobutachan-allaganeye"
#define MyPluginId "allaganeye-obs"

[Setup]
AppId={{8E5F7B42-3C1A-4D9E-9A62-6E4C1B8D0500}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={commonappdata}\obs-studio\plugins\{#MyPluginId}
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=no
OutputDir={#OutputDir}
OutputBaseFilename=allaganeye-obs-plugin-poc-windows-installer
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName={#MyAppName}

[Languages]
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#PluginStageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
function IsObsRunning(): Boolean;
var
  ResultCode: Integer;
begin
  Result := False;
  if Exec(
    ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -Command "if (Get-Process -Name obs64 -ErrorAction SilentlyContinue) { exit 0 } else { exit 1 }"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  ) then
  begin
    Result := (ResultCode = 0);
  end;
end;

function InitializeSetup(): Boolean;
begin
  if IsObsRunning() then
  begin
    MsgBox(
      'OBS Studio が起動中です。終了してからインストーラを再度実行してください。',
      mbError,
      MB_OK
    );
    Result := False;
    exit;
  end;
  Result := True;
end;

function InitializeUninstall(): Boolean;
begin
  if IsObsRunning() then
  begin
    MsgBox(
      'OBS Studio が起動中です。終了してからアンインストーラを再度実行してください。',
      mbError,
      MB_OK
    );
    Result := False;
    exit;
  end;
  Result := True;
end;
