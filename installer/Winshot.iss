; Winshot installer, Rust edition (Inno Setup 6). Built by scripts/build-installer.ps1.
; Per-user install (no admin rights needed), like dragging macshot into Applications.
;
; It lives next to the WPF edition: its own AppId, folder, shortcuts and file types, and it never closes that edition.
; crates/update/README.md says what the in-app updater expects from this Setup.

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

#define AppName "Winshot Rust"
#define AppExe "Winshot.exe"
#define AppPublisher "Winshot"
#define AppURL "https://github.com/neoyarus/Winshot"

; /DWinshotTest (test-component-update.ps1, -SyntheticPayload): another app id and file name, and no shortcuts, file
; types, relaunch or running-app check, so a test never touches a real installation.
#ifdef WinshotTest
  #define AppGuid "{D0B6E0B4-6F0C-4C57-9C1B-3E1B7A5D2F68}"
  #define SetupName "WinshotRust-Test-Setup-"
  #define InstallFolder "Winshot Rust Test"
#else
  ; INSTALLER_APP_ID in crates/update/src/lib.rs.
  #define AppGuid "{FA56405A-42EC-44BE-905F-99B8759F8AB6}"
  #define SetupName "WinshotRust-Setup-"
  #define InstallFolder "Winshot Rust"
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
; build-installer.ps1 puts everything here, winshot-rust-files.json included.
Source: "{#PublishDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

#ifndef WinshotTest
[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "takelinks"; Description: "Open winshot:// links and .winshot projects with {#AppName} instead of the other Winshot"; GroupDescription: "File types:"; Flags: unchecked; Check: OtherEditionHasLinks

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; This edition's own file types. What both editions share (winshot://, the default for .winshot) is in [Code].
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Project"; ValueType: string; ValueName: ""; ValueData: "Winshot Project"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Project\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Project\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.winshot\OpenWithProgids"; ValueType: string; ValueName: "WinshotRust.Project"; ValueData: ""; Flags: uninsdeletevalue
; "Open with" for images and videos
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Media"; ValueType: string; ValueName: ""; ValueData: "Image or video"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Media\shell\open"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"
Root: HKCU; Subkey: "Software\Classes\WinshotRust.Media\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
#sub OpenWith
Root: HKCU; Subkey: "Software\Classes\{#Extension}\OpenWithProgids"; ValueType: string; ValueName: "WinshotRust.Media"; ValueData: ""; Flags: uninsdeletevalue
#endsub
#dim Extensions[7] {".png", ".jpg", ".jpeg", ".webp", ".heic", ".mp4", ".mov"}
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
  FileListName = 'winshot-rust-files.json';

{ Uninstalling deletes the whole folder, so it must be new, empty or already this edition's. This also keeps Setup out
  of the WPF edition's folder. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder: String;
  Entry: TFindRec;
  Used: Boolean;
begin
  Result := '';
  Folder := ExpandConstant('{app}');
  if FileExists(AddBackslash(Folder) + FileListName) or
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

#ifndef WinshotTest
const
  { Held by this edition only. The mutex shared with the WPF edition must not be used here. }
  RustMutex = 'Local\WinshotRust.SingleInstance.{#AppGuid}';
  Classes = 'Software\Classes\';
  LinkCommand = 'Software\Classes\winshot\shell\open\command';
  WpfUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{9C4B2E71-3F0A-4F6B-8E2D-5A1C7B9D0E42}_is1';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

function IsUpdateRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

function AskToQuit(Silent: Boolean): Boolean;
begin
  Result := True;
  while Result and CheckForMutexes(RustMutex) do
    Result := (not Silent) and
      (MsgBox('{#AppName} is still running. Quit it from its tray menu, then click OK to continue.', mbInformation, MB_OKCANCEL) = IDOK);
end;

function InitializeSetup: Boolean;
var
  Waited: Integer;
begin
  { An in-app update starts Setup just before Winshot quits: give it two minutes to save and exit, as the applier does. }
  Waited := 0;
  while WizardSilent and CheckForMutexes(RustMutex) and (Waited < 240) do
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

{ The program a "<exe>" "%1" command starts. }
function CommandProgram(Command: String): String;
begin
  Command := Trim(Command);
  Result := '';
  if Copy(Command, 1, 1) = '"' then
  begin
    Delete(Command, 1, 1);
    if Pos('"', Command) > 1 then
      Result := Copy(Command, 1, Pos('"', Command) - 1);
  end
  else if Pos(' ', Command) > 0 then
    Result := Copy(Command, 1, Pos(' ', Command) - 1)
  else
    Result := Command;
end;

function LinkProgram: String;
begin
  Result := '';
  if RegQueryStringValue(HKEY_CURRENT_USER, LinkCommand, '', Result) then
    Result := CommandProgram(Result);
end;

function ProjectType: String;
begin
  Result := '';
  RegQueryStringValue(HKEY_CURRENT_USER, Classes + '.winshot', '', Result);
end;

{ Check each association separately. An existing URL handler must not leave an
  unclaimed .winshot file type unusable, or vice versa. }
function OtherEditionHasProtocol: Boolean;
var
  Other: String;
begin
  Other := LinkProgram;
  Result := (Other <> '') and FileExists(Other) and (CompareText(Other, AddBackslash(WizardDirValue) + '{#AppExe}') <> 0);
end;

function OtherEditionHasProjects: Boolean;
var
  Other, Command: String;
begin
  Other := ProjectType;
  Result := False;
  if (Other <> '') and (CompareText(Other, 'WinshotRust.Project') <> 0) then
    if RegQueryStringValue(HKEY_CURRENT_USER, Classes + Other + '\shell\open\command', '', Command) then
      Result := FileExists(CommandProgram(Command));
end;

function OtherEditionHasLinks: Boolean;
begin
  Result := OtherEditionHasProtocol or OtherEditionHasProjects;
end;

procedure SetLinkProgram(Exe: String);
begin
  RegWriteStringValue(HKEY_CURRENT_USER, Classes + 'winshot', '', 'URL:Winshot');
  RegWriteStringValue(HKEY_CURRENT_USER, Classes + 'winshot', 'URL Protocol', '');
  RegWriteStringValue(HKEY_CURRENT_USER, Classes + 'winshot\DefaultIcon', '', '"' + Exe + '",0');
  RegWriteStringValue(HKEY_CURRENT_USER, LinkCommand, '', '"' + Exe + '" "%1"');
end;

procedure SetProjectType(Name: String);
begin
  RegWriteStringValue(HKEY_CURRENT_USER, Classes + '.winshot', '', Name);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  TakeLinks: Boolean;
begin
  if CurStep <> ssPostInstall then Exit;
  { A silent update must not reuse an older selection to override a handler
    that the user chose after installing this edition. }
  TakeLinks := (not WizardSilent) and WizardIsTaskSelected('takelinks');
  if TakeLinks or (not OtherEditionHasProtocol) then
    SetLinkProgram(ExpandConstant('{app}\{#AppExe}'));
  if TakeLinks or (not OtherEditionHasProjects) then
    SetProjectType('WinshotRust.Project');
end;

{ Gives links and projects back to the WPF edition if it is installed, and leaves them alone if it has them already. }
procedure RemoveLinks;
var
  Exe, Wpf: String;
  OurLinks, OurProjects, WpfInstalled: Boolean;
begin
  Exe := ExpandConstant('{app}\{#AppExe}');
  OurLinks := CompareText(LinkProgram, Exe) = 0;
  OurProjects := CompareText(ProjectType, 'WinshotRust.Project') = 0;
  Wpf := '';
  if not RegQueryStringValue(HKEY_CURRENT_USER, WpfUninstallKey, 'InstallLocation', Wpf) then
    RegQueryStringValue(HKEY_LOCAL_MACHINE, WpfUninstallKey, 'InstallLocation', Wpf);
  if Wpf <> '' then
    Wpf := AddBackslash(Wpf) + '{#AppExe}';
  WpfInstalled := (Wpf <> '') and FileExists(Wpf) and RegKeyExists(HKEY_CURRENT_USER, Classes + 'Winshot.Project');
  if OurLinks then
  begin
    if WpfInstalled then
      SetLinkProgram(Wpf)
    else
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, Classes + 'winshot');
  end;
  if OurProjects then
  begin
    if WpfInstalled then
      SetProjectType('Winshot.Project')
    else
      RegDeleteValue(HKEY_CURRENT_USER, Classes + '.winshot', '');
  end;
end;

{ Launch at login, unless the entry starts another copy. }
procedure RemoveStartup(Name: String);
var
  Command: String;
begin
  if RegQueryStringValue(HKEY_CURRENT_USER, RunKey, Name, Command) then
    if CompareText(CommandProgram(Command), ExpandConstant('{app}\{#AppExe}')) = 0 then
      RegDeleteValue(HKEY_CURRENT_USER, RunKey, Name);
end;

{ A different user may own the only task on this PC. Both commands run as the uninstalling user,
  from the protected folder. The helper identifies that user before requesting UAC consent. }
procedure RemoveElevatedHelper;
var
  Folder, Helper: String;
  ResultCode: Integer;
begin
  Folder := ExpandConstant('{commonpf64}\Winshot Rust');
  Helper := AddBackslash(Folder) + 'WinshotRust-Elevated.exe';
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

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  { User data (settings, history, recordings) is kept, like macshot keeps ~/Library data when the app is deleted. }
  if CurUninstallStep = usUninstall then
  begin
    RemoveElevatedHelper;
    RemoveLinks;
    RemoveStartup('Winshot');
    RemoveStartup('WinshotRust');
  end;
end;
#endif
