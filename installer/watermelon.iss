#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif

#define AppName "Watermelon"
#define AppPublisher "Watermelon contributors"
#define AppExe "Watermelon.exe"

[Setup]
AppId={{9C3D2E41-7B8A-4F52-9E61-3A4B5C6D7E80}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
VersionInfoVersion={#AppVersion}
VersionInfoDescription={#AppName} setup
VersionInfoCompany={#AppPublisher}
VersionInfoProductName={#AppName}
DefaultDirName={localappdata}\Programs\Watermelon
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=Watermelon-{#AppVersion}-Setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
UninstallDisplayIcon={app}\{#AppExe}
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\dist\app\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "Watermelon.Desktop"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon; AppUserModelID: "Watermelon.Desktop"

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
var
  ToolchainPage: TOutputProgressWizardPage;

/// Splits the next pipe separated field off `Value`.
function NextField(var Value: String): String;
var
  Separator: Integer;
begin
  Separator := Pos('|', Value);
  if Separator = 0 then
  begin
    Result := Value;
    Value := '';
  end
  else
  begin
    Result := Copy(Value, 1, Separator - 1);
    Value := Copy(Value, Separator + 1, Length(Value) - Separator);
  end;
end;

/// Renders one progress line emitted by the daemon during tool installation.
///
/// The daemon prints `WM_TOOLCHAIN|stage|component|downloaded|total` so the
/// installer can show a real progress bar without duplicating the download and
/// verification logic that the application uses for toolchain updates.
procedure ToolchainLog(const Line: String; const Error, FirstLine: Boolean);
var
  Rest, Stage, Component, Downloaded, Total: String;
  Done, Maximum: Int64;
begin
  if Error then
    Exit;
  if Pos('WM_TOOLCHAIN|', Line) <> 1 then
    Exit;
  Rest := Copy(Line, Length('WM_TOOLCHAIN|') + 1, Length(Line));
  Stage := NextField(Rest);
  Component := NextField(Rest);
  Downloaded := NextField(Rest);
  Total := NextField(Rest);
  if ToolchainPage = nil then
    Exit;
  Done := StrToInt64Def(Downloaded, 0);
  Maximum := StrToInt64Def(Total, 0);
  if Maximum > 0 then
    ToolchainPage.SetProgress(Done, Maximum);
  if Component <> '' then
    ToolchainPage.SetText(Stage + ': ' + Component, '')
  else
    ToolchainPage.SetText(Stage, '');
end;

/// The daemon writes this marker after a toolchain set is installed and active.
/// The content is `2|<set_id>`; the version prefix keeps a marker written by an
/// older build from skipping the installation step.
function ToolchainReady: Boolean;
var
  Content, SetId: AnsiString;
  Manifest: String;
begin
  Result := False;
  if not FileExists(ExpandConstant('{localappdata}\Watermelon\toolchain\.ready')) then
    Exit;
  if not LoadStringFromFile(
    ExpandConstant('{localappdata}\Watermelon\toolchain\.ready'),
    Content) then
    Exit;
  Content := Trim(Content);
  if Copy(Content, 1, 2) <> '2|' then
    Exit;
  SetId := Copy(Content, 3, Length(Content) - 2);
  if SetId = '' then
    Exit;
  Manifest := ExpandConstant('{localappdata}\Watermelon\toolchain\') + SetId + '\manifest.json';
  Result := FileExists(Manifest);
end;

function InstallToolchain: Boolean;
var
  ResultCode: Integer;
  Daemon, DataDir: String;
begin
  Result := False;
  Daemon := ExpandConstant('{app}\watermelon-daemon.exe');
  DataDir := ExpandConstant('{localappdata}\Watermelon');
  // A silent update replaces files in the background while the user keeps
  // working in the previous window. The progress page belongs to an
  // interactive run only, so it is created just when a wizard is visible.
  if not WizardSilent then
  begin
    ToolchainPage := CreateOutputProgressPage(
      'Downloading tools',
      'Watermelon downloads Python, yt-dlp, FFmpeg, Deno and aria2 from their official releases.');
    ToolchainPage.SetProgress(0, 100);
    ToolchainPage.Show;
  end;
  try
    if ExecAndLogOutput(
      Daemon,
      '--data-dir "' + DataDir + '" --install-toolchain',
      ExpandConstant('{app}'),
      SW_SHOWNORMAL,
      ewWaitUntilTerminated,
      ResultCode,
      @ToolchainLog) then
      Result := ResultCode = 0;
  finally
    if ToolchainPage <> nil then
      ToolchainPage.Hide;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep <> ssPostInstall then
    Exit;
  if ToolchainReady then
    Exit;
  if not InstallToolchain then
  begin
    if not WizardSilent then
      MsgBox(
        'The download tools could not be installed. Check the network connection and run the installer again.',
        mbError,
        MB_OK);
    Abort;
  end;
end;
