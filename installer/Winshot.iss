; Winshot installer (Inno Setup 6). Built by scripts/build-installer.ps1.
; Per-user install (no admin rights needed), like dragging macshot into Applications.
;
; AppId, folder, shortcuts and file types are the ones every release has had, so it replaces any earlier version.
; crates/update/README.md says what the in-app updaters expect from this Setup.

#ifndef PublishDir
  #error Run scripts\build-installer.ps1, which passes PublishDir, OutputDir, AppVersion and NumericVersion.
#endif
#ifndef OutputDir
  #error OutputDir is missing.
#endif
#ifndef AppVersion
  #error AppVersion is missing.
#endif
; Numeric x.y.z for the version resource (AppVersion may carry a -beta.N suffix).
#ifndef NumericVersion
  #error NumericVersion is missing.
#endif

#define AppName "Winshot"
#define AppExe "Winshot.exe"
#define AppPublisher "Winshot"
#define AppURL "https://github.com/neoyarus/Winshot"

; /DWinshotTest (test-component-update.ps1, -SyntheticPayload): another app id and file name, and no shortcuts, file
; types, relaunch or running-app check, so a test never touches a real installation.
#ifdef WinshotTest
  #define AppGuid "{D0B6E0B4-6F0C-4C57-9C1B-3E1B7A5D2F68}"
  #define SetupName "Winshot-Test-Setup-"
  #define InstallFolder "Winshot Test"
#else
  ; INSTALLER_APP_ID in crates/update/src/lib.rs.
  #define AppGuid "{9C4B2E71-3F0A-4F6B-8E2D-5A1C7B9D0E42}"
  #define SetupName "Winshot-Setup-"
  #define InstallFolder "Winshot"
#endif

[Setup]
AppId={{#AppGuid}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
OutputBaseFilename={#SetupName}{#AppVersion}
VersionInfoVersion={#NumericVersion}
VersionInfoProductVersion={#NumericVersion}
VersionInfoProductTextVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#InstallFolder}
DisableDirPage=auto
DisableProgramGroupPage=yes
LicenseFile=..\LICENSE
; Always per user: updates, file types and the entry in Installed apps are all per user.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#OutputDir}
SetupIconFile=..\src\Winshot\Resources\Images\AppIcon.ico
UninstallDisplayIcon={app}\{#AppExe}
#ifdef WinshotTest
UninstallDisplayName={#AppName} (installer test)
Compression=none
#else
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
; ffmpeg.exe and ffprobe.exe are mostly the same 84 MB, which only a larger window than ultra64's 64 MB can see.
LZMADictionarySize=131072
SolidCompression=yes
LZMAUseSeparateProcess=yes
ChangesAssociations=yes
#endif
WizardStyle=modern
; Only asks programs that have files in {app} open, and never by force.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
; build-installer.ps1 puts everything here, winshot-files.json included.
Source: "{#PublishDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

#ifndef WinshotTest
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; winshot:// URL scheme (macshot:// equivalent)
Root: HKCU; Subkey: "Software\Classes\winshot"; ValueType: string; ValueName: ""; ValueData: "URL:Winshot"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\winshot"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\winshot\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\winshot\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
; .winshot editable projects (.macshot equivalent)
Root: HKCU; Subkey: "Software\Classes\.winshot"; ValueType: string; ValueName: ""; ValueData: "Winshot.Project"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Winshot.Project"; ValueType: string; ValueName: ""; ValueData: "Winshot Project"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Winshot.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\Winshot.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
; "Open with" registration for images and videos
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Flags: uninsdeletekey
#sub OpenWith
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: "{#Extension}"; ValueData: ""
#endsub
#dim Extensions[8] {".png", ".jpg", ".jpeg", ".webp", ".heic", ".mp4", ".mov", ".winshot"}
#define Index
#define Extension
#for {Index = 0; Index < DimOf(Extensions); Index++} Extension = Extensions[Index], OpenWith

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; In-app updates run Setup silently with /RELAUNCH=1: start the updated Winshot again afterwards.
Filename: "{app}\{#AppExe}"; Flags: nowait; Check: IsUpdateRelaunch
#endif

[UninstallDelete]
; Updates add files the uninstall log doesn't know. PrepareToInstall makes sure the folder holds nothing else.
Type: filesandordirs; Name: "{app}"

[Code]
const
  FileListName = 'winshot-files.json';
  { The same list in versions up to 1.0.14, which were .NET programs. }
  OldFileListName = 'update-files.json';

{ Uninstalling deletes the whole folder, so it must be new, empty or already Winshot's. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder: String;
  Entry: TFindRec;
  Used: Boolean;
begin
  Result := '';
  Folder := ExpandConstant('{app}');
  if FileExists(AddBackslash(Folder) + FileListName) or FileExists(AddBackslash(Folder) + OldFileListName) or
     (CompareText(RemoveBackslash(Folder), RemoveBackslash(WizardForm.PrevAppDir)) = 0) then
    Exit;
  Used := False;
  if FindFirst(AddBackslash(Folder) + '*', Entry) then
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then
        Used := True;
    until Used or not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
  if Used then
    Result := Folder + ' already has other files in it. Choose an empty folder for {#AppName}.';
end;

{ The path on a line like "path": "ffmpeg/ffmpeg.exe", of a file list, or nothing. }
function ListedPath(Line: String): String;
var
  At: Integer;
begin
  Result := '';
  At := Pos('"path": "', Line);
  if At = 0 then Exit;
  Result := Copy(Line, At + 9, Length(Line));
  Result := Copy(Result, 1, Pos('"', Result) - 1);
  if (Pos('..', Result) > 0) or (Pos(':', Result) > 0) or (Pos('\', Result) > 0) or (Copy(Result, 1, 1) = '/') then
    Result := '';
  StringChangeEx(Result, '/', '\', True);
end;

{ Removes what a version up to 1.0.14 installed and this one doesn't have. }
procedure RemoveOldFiles;
var
  Folder, Name: String;
  Old, New: TArrayOfString;
  Keep: TStringList;
  I: Integer;
begin
  Folder := ExpandConstant('{app}\');
  if not LoadStringsFromFile(Folder + OldFileListName, Old) or not LoadStringsFromFile(Folder + FileListName, New) then Exit;
  Keep := TStringList.Create;
  try
    for I := 0 to GetArrayLength(New) - 1 do
      Keep.Add(Lowercase(ListedPath(New[I])));
    for I := 0 to GetArrayLength(Old) - 1 do
    begin
      Name := ListedPath(Old[I]);
      if (Name <> '') and (Keep.IndexOf(Lowercase(Name)) < 0) and not DeleteFile(Folder + Name) then
        Log('Could not remove ' + Name);
    end;
  finally
    Keep.Free;
  end;
  DeleteFile(Folder + OldFileListName);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RemoveOldFiles;
end;

#ifndef WinshotTest
const
  WinshotMutex = 'Local\Winshot.SingleInstance.{0B5F3C1A-7B0C-4D8E-9F1E-5A4C2D7E9B13}';

function IsUpdateRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

function AskToQuit(Silent: Boolean): Boolean;
begin
  Result := True;
  while Result and CheckForMutexes(WinshotMutex) do
    Result := (not Silent) and
      (MsgBox('{#AppName} is still running. Quit it from its tray menu, then click OK to continue.', mbInformation, MB_OKCANCEL) = IDOK);
end;

function InitializeSetup: Boolean;
var
  Waited: Integer;
begin
  { An in-app update starts Setup just before Winshot quits: give it two minutes to save and exit, as the applier does. }
  Waited := 0;
  while WizardSilent and CheckForMutexes(WinshotMutex) and (Waited < 240) do
  begin
    Sleep(500);
    Waited := Waited + 1;
  end;
  Result := AskToQuit(WizardSilent);
end;

function InitializeUninstall: Boolean;
begin
  Result := AskToQuit(UninstallSilent);
end;

{ A different user may own the only task on this PC. Both commands run as the uninstalling user,
  from the protected folder. The helper identifies that user before requesting UAC consent. }
procedure RemoveElevatedHelper;
var
  Folder, Helper: String;
  ResultCode: Integer;
begin
  Folder := ExpandConstant('{commonpf64}\Winshot Helper');
  Helper := AddBackslash(Folder) + 'Winshot-Elevated.exe';
  if not FileExists(Helper) then Exit;
  if not Exec(Helper, '--is-installed', Folder, SW_HIDE, ewWaitUntilTerminated, ResultCode) then
  begin
    Log('Could not check the administrator helper: ' + SysErrorMessage(ResultCode));
    Exit;
  end;
  if ResultCode <> 0 then Exit;
  if Exec(Helper, '--uninstall', Folder, SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log(Format('Administrator helper uninstall returned %d.', [ResultCode]))
  else
    Log('Could not start administrator helper removal: ' + SysErrorMessage(ResultCode));
end;

{ The one that versions up to 1.0.14 installed. }
procedure RemoveOldElevatedHelper;
var
  Helper: String;
  ResultCode: Integer;
begin
  Helper := ExpandConstant('{commonpf64}\Winshot\Winshot-Elevated.exe');
  if FileExists(Helper) and not ShellExec('runas', Helper, '--uninstall', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log('Could not start removal of the old administrator helper: ' + SysErrorMessage(ResultCode));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  { User data (settings, history, recordings) is kept, like macshot keeps ~/Library data when the app is deleted. }
  if CurUninstallStep = usUninstall then
  begin
    RemoveElevatedHelper;
    RemoveOldElevatedHelper;
    { The app adds this one itself. }
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Winshot');
  end;
end;
#endif
