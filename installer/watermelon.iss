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
SetupIconFile=..\desktop\src\Watermelon.Desktop\Assets\watermelon.ico
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
UninstallDisplayIcon={app}\{#AppExe}
CloseApplications=force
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
const
  InstallLockName = 'update-install.lock';
  GenericRead = $80000000;
  GenericWrite = $40000000;
  CreateAlways = 2;
  FileAttributeNormal = $80;
  InvalidHandleValue = 4294967295;
  TaskkillNoProcess = 128;

var
  ToolchainPage: TOutputProgressWizardPage;
  InstallLockHandle: Cardinal;
  InstallLockPath: String;

function CreateLockFile(
  FileName: String;
  DesiredAccess, ShareMode: Cardinal;
  SecurityAttributes: Cardinal;
  CreationDisposition, FlagsAndAttributes: Cardinal;
  TemplateFile: Cardinal): Cardinal;
  external 'CreateFileW@kernel32.dll stdcall';

function CloseLockFile(FileHandle: Cardinal): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function GetLastErrorCode: Cardinal;
  external 'GetLastError@kernel32.dll stdcall';

function InitializeSetup: Boolean;
begin
  InstallLockHandle := 0;
  InstallLockPath := '';
  Result := True;
end;

/// Takes the lock that tells a process started from the application directory
/// that its files are being replaced.
///
/// The handle stays open without a share mode for the whole installation. A
/// core started in that window opens the lock before it touches the database
/// or the pipe and leaves, so it never keeps the daemon binary busy while
/// Setup replaces it.
function AcquireInstallLock: Boolean;
var
  Path: String;
begin
  Result := True;
  if InstallLockHandle <> 0 then
    Exit;
  // A fresh install has no application directory yet and nothing to lock.
  if not DirExists(ExpandConstant('{app}')) then
    Exit;
  Path := ExpandConstant('{app}\' + InstallLockName);
  InstallLockHandle := CreateLockFile(
    Path,
    GenericRead or GenericWrite,
    0,
    0,
    CreateAlways,
    FileAttributeNormal,
    0);
  if InstallLockHandle = InvalidHandleValue then
  begin
    Log('cannot lock the application directory, error ' + IntToStr(GetLastErrorCode));
    InstallLockHandle := 0;
    Result := False;
    Exit;
  end;
  InstallLockPath := Path;
end;

/// Releases the lock before the new build starts from [Run].
procedure ReleaseInstallLock;
begin
  if InstallLockHandle = 0 then
    Exit;
  CloseLockFile(InstallLockHandle);
  InstallLockHandle := 0;
  DeleteFile(InstallLockPath);
  InstallLockPath := '';
end;

/// Stops the desktop, the core and a running command line client.
///
/// The desktop starts the core again as soon as the pipe disappears, so the
/// processes are stopped together and the check repeats until none is left.
/// Without it a restarted core holds the daemon binary while Setup replaces
/// it, and Setup stops with the page that offers to close the applications.
procedure StopApplicationProcesses;
var
  Attempt, ResultCode: Integer;
begin
  for Attempt := 1 to 5 do
  begin
    if not Exec(
      ExpandConstant('{sys}\taskkill.exe'),
      '/F /IM Watermelon.exe /IM watermelon-daemon.exe /IM watermelon-cli.exe',
      '',
      SW_HIDE,
      ewWaitUntilTerminated,
      ResultCode) then
    begin
      Log('taskkill is unavailable; Restart Manager closes the applications');
      Exit;
    end;
    if ResultCode = TaskkillNoProcess then
      Exit;
    Sleep(200);
  end;
  Log('an application process is still running; Restart Manager handles it');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  // The directory can change when the user returns to the directory page, so
  // a lock taken for the previous choice is released first.
  ReleaseInstallLock;
  if not AcquireInstallLock then
  begin
    Result := 'Another Watermelon installation is already running.';
    Exit;
  end;
  // An interactive run lets the user close the application from the wizard
  // page. A silent update has no wizard, so the processes are stopped here.
  if WizardSilent then
    StopApplicationProcesses;
end;

procedure DeinitializeSetup;
begin
  ReleaseInstallLock;
end;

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
/// The daemon prints `WM_TOOLCHAIN|stage|component|completed|total` using the
/// same unified monotonic scale as the desktop application, so the installer
/// shows a real single progress bar without duplicating the aggregation logic.
procedure ToolchainLog(const Line: String; const Error, FirstLine: Boolean);
var
  Rest, Stage, Component, Completed, Total: String;
  Done, Maximum: Int64;
begin
  if Error then
    Exit;
  if Pos('WM_TOOLCHAIN|', Line) <> 1 then
    Exit;
  Rest := Copy(Line, Length('WM_TOOLCHAIN|') + 1, Length(Line));
  Stage := NextField(Rest);
  Component := NextField(Rest);
  Completed := NextField(Rest);
  Total := NextField(Rest);
  if ToolchainPage = nil then
    Exit;
  Done := StrToInt64Def(Completed, 0);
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
    ToolchainPage.SetProgress(0, 1000);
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
  if not ToolchainReady then
  begin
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
  // The new build starts from [Run] and its core reads the lock on start, so
  // the lock is released only after every file is in place.
  ReleaseInstallLock;
end;
