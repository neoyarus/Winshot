; Winshot installer (Inno Setup 6). Built by scripts/build-installer.ps1.
; Per-user install (no admin rights needed), like dragging macshot into Applications.
;
; Built with /DApplyOnly it becomes Winshot-Apply.exe, which applies a component update: Winshot stages the changed
; files in <stage>\files and the obsolete ones in <stage>\remove.txt, quits, and runs <stage>\Winshot-Apply.exe with
; Setup's update arguments plus /DIR=<install folder> /VERSION=<version>. It is compiled without version defines so
; its bytes only change when this script or Inno Setup does, and ships as its own "updater" part.

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif
#ifndef PublishDir
  #define PublishDir "..\dist\publish"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif
; Numeric x.y.z for the version resource (AppVersion may carry a -beta.N suffix).
#ifndef NumericVersion
  #define NumericVersion "1.0.0"
#endif

#define AppName "Winshot"
#define AppExe "Winshot.exe"
#define AppPublisher "Winshot"
#define AppURL "https://github.com/neoyarus/Winshot"

; /DWinshotTest (scripts/test-component-update.ps1): a separate app id with no shortcuts, file associations,
; relaunch or uninstall steps, so tests never touch the real installation.
#ifdef WinshotTest
  #define AppIdValue "{{6F1D0A57-2B9E-4C3A-A8D4-0E7C5B3F9A21}"
#else
  #define AppIdValue "{{9C4B2E71-3F0A-4F6B-8E2D-5A1C7B9D0E42}"
#endif

[Setup]
AppId={#AppIdValue}
AppName={#AppName}
#ifdef ApplyOnly
AppVersion={param:VERSION|0.0.0}
AppVerName={#AppName} {param:VERSION|}
OutputBaseFilename=Winshot-Apply
UsePreviousAppDir=no
DisableDirPage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
#else
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
OutputBaseFilename=Winshot-Setup-{#AppVersion}
DisableDirPage=auto
LicenseFile=..\LICENSE
#endif
VersionInfoVersion={#NumericVersion}
VersionInfoProductVersion={#NumericVersion}
VersionInfoProductTextVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#OutputDir}
SetupIconFile=..\src\Winshot\Resources\Images\AppIcon.ico
UninstallDisplayIcon={app}\{#AppExe}
#ifdef WinshotTest
UninstallDisplayName={#AppName} (update test)
#else
UninstallDisplayName={#AppName}
#endif
#ifdef WinshotTest
Compression=none
#else
Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
#endif
WizardStyle=modern
CloseApplications=force
RestartApplications=no
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
#ifdef ApplyOnly
Source: "{src}\files\*"; DestDir: "{app}"; Flags: external ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
#else
; build-installer.ps1 puts LICENSE.txt, NOTICE.md, THIRD-PARTY-NOTICES.txt, Winshot-Apply.exe and update-files.json here.
Source: "{#PublishDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
#endif

#ifndef WinshotTest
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
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".png"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".jpg"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".jpeg"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".webp"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".heic"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".mp4"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".mov"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".winshot"; ValueData: ""

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; In-app updates run Setup silently with /RELAUNCH=1: start the updated Winshot again afterwards.
Filename: "{app}\{#AppExe}"; Flags: nowait; Check: IsUpdateRelaunch

[UninstallRun]
Filename: "{cmd}"; Parameters: "/C taskkill /IM {#AppExe} /F"; Flags: runhidden; RunOnceId: "KillWinshot"

#endif

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
const
  WinshotMutex = 'Local\Winshot.SingleInstance.{0B5F3C1A-7B0C-4D8E-9F1E-5A4C2D7E9B13}';

function IsUpdateRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

function InitializeSetup: Boolean;
var
  Waited: Integer;
begin
  Result := True;
#ifdef WinshotTest
  Exit;
#endif
  { An in-app update starts Setup just before Winshot quits: give it time to drain pending saves and exit. }
  Waited := 0;
  while CheckForMutexes(WinshotMutex) and (Waited < 120) do
  begin
    Sleep(500);
    Waited := Waited + 1;
  end;
  if CheckForMutexes(WinshotMutex) then
  begin
    if WizardSilent then
      Result := False
    else
      Result := MsgBox('Winshot is still running. Quit Winshot from its tray menu, then click OK to continue.', mbInformation, MB_OKCANCEL) = IDOK;
  end;
end;

#ifdef ApplyOnly
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if (ExpandConstant('{param:VERSION|}') = '') or not FileExists(ExpandConstant('{app}\{#AppExe}')) or
     not DirExists(ExpandConstant('{src}\files')) then
    Result := 'This applies an update downloaded by Winshot to an installed copy; run Winshot-Setup to install Winshot.';
end;

{ Files the new version no longer has (remove.txt, one path relative to the install folder per line). }
procedure RemoveObsoleteFiles;
var
  Lines: TArrayOfString;
  I: Integer;
  Name: String;
begin
  if not LoadStringsFromFile(ExpandConstant('{src}\remove.txt'), Lines) then Exit;
  for I := 0 to GetArrayLength(Lines) - 1 do
  begin
    Name := Trim(Lines[I]);
    if (Name <> '') and (Pos('..', Name) = 0) and (Pos(':', Name) = 0) and (Pos('/', Name) = 0) and (Copy(Name, 1, 1) <> '\') then
    begin
      if DeleteFile(ExpandConstant('{app}\') + Name) then
        Log('Removed obsolete file: ' + Name);
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RemoveObsoleteFiles;
end;
#endif

#ifndef WinshotTest
{ Settings > Run as administrator installed a helper in Program Files and a scheduled task. Removing them needs
  administrator rights: one UAC prompt, only when the option was ever turned on. Checked now, not when Setup wrote
  the uninstall log ([UninstallRun] conditions are evaluated at install time). }
procedure RemoveElevatedHelper;
var
  ResultCode: Integer;
begin
  if not FileExists(ExpandConstant('{commonpf64}\Winshot\Winshot-Elevated.exe')) or
     not FileExists(ExpandConstant('{app}\Winshot-Elevated.exe')) then Exit;
  if ShellExec('runas', ExpandConstant('{app}\Winshot-Elevated.exe'), '--uninstall', '', SW_HIDE,
       ewWaitUntilTerminated, ResultCode) then
    Log(Format('Run as administrator helper removed (exit code %d)', [ResultCode]))
  else
    Log(Format('Run as administrator helper not removed: %s', [SysErrorMessage(ResultCode)]));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveElevatedHelper;
  if CurUninstallStep = usPostUninstall then
  begin
    { Remove the launch-at-login entry the app may have created. User data (settings, history,
      recordings) is kept, like macshot keeps ~/Library data when the app is deleted. }
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Winshot');
  end;
end;
#endif
