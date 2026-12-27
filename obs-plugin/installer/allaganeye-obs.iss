#ifndef PluginStageDir
  #error "Pass /DPluginStageDir=<path-to-staged-allaganeye-obs> to ISCC"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

#define MyAppName "Allagan Eye OBS Plugin"
#define MyAppVersion "0.5.0"
#ifndef BuildAppVersion
  #define BuildAppVersion MyAppVersion
#endif
#define MyAppPublisher "Idios"
#define MyAppURL "https://github.com/Idios/kobutachan-allaganeye"
#define MyPluginId "allaganeye-obs"

[Setup]
AppId={{A7C4E912-6F3B-4E8D-9C21-3B7D5A1E0500}
AppName={#MyAppName}
AppVersion={#BuildAppVersion}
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
OutputBaseFilename=allaganeye-obs-plugin-v{#BuildAppVersion}-windows-installer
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

function HasDeleteConfigParam(): Boolean;
var
  I: Integer;
  Padded: String;
begin
  Result := False;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), '/DELETECONFIG=1') = 0 then
    begin
      Result := True;
      exit;
    end;
  end;
  Padded := ' ' + UpperCase(GetCmdTail) + ' ';
  Result := (Pos(' /DELETECONFIG=1 ', Padded) > 0) or (Pos(' "/DELETECONFIG=1" ', Padded) > 0);
end;

function InitializeSetup(): Boolean;
begin
  if IsObsRunning() then
  begin
    if not WizardSilent() then
    begin
      MsgBox(
        'OBS Studio が起動中です。終了してからインストーラを再度実行してください。',
        mbError,
        MB_OK
      );
    end;
    Result := False;
    exit;
  end;
  Result := True;
end;

function InitializeUninstall(): Boolean;
begin
  if IsObsRunning() then
  begin
    if not UninstallSilent() then
    begin
      MsgBox(
        'OBS Studio が起動中です。終了してからアンインストーラを再度実行してください。',
        mbError,
        MB_OK
      );
    end;
    Result := False;
    exit;
  end;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ConfigDir: String;
  ConfigFile: String;
  ShouldDelete: Boolean;
begin
  if CurUninstallStep = usUninstall then
  begin
    ConfigDir := ExpandConstant('{userappdata}\obs-studio\plugin_config\{#MyPluginId}');
    ConfigFile := ConfigDir + '\config.json';
    Log('AE uninstall check: cmdtail=' + GetCmdTail + ' silent=' + IntToStr(Ord(UninstallSilent())) + ' file=' + ConfigFile + ' exists=' + IntToStr(Ord(FileExists(ConfigFile))));
    if FileExists(ConfigFile) then
    begin
      if UninstallSilent() then
      begin
        ShouldDelete := HasDeleteConfigParam();
      end
      else
      begin
        ShouldDelete := (MsgBox(
          'Allagan Eye OBS プラグインの設定ファイル (config.json) も削除しますか？'#13#10 + ConfigFile,
          mbConfirmation,
          MB_YESNO or MB_DEFBUTTON2
        ) = IDYES);
      end;
      Log('AE uninstall ShouldDelete=' + IntToStr(Ord(ShouldDelete)));
      if ShouldDelete then
      begin
        Log('AE DeleteFile=' + IntToStr(Ord(DeleteFile(ConfigFile))));
        Log('AE RemoveDir=' + IntToStr(Ord(RemoveDir(ConfigDir))));
      end;
    end;
  end;
end;
