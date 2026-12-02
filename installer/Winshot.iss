; Winshot installer (Inno Setup 6). Built by scripts/build-installer.ps1.
; Per-user install (no admin rights needed), like dragging macshot into Applications.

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

[Setup]
AppId={{9C4B2E71-3F0A-4F6B-8E2D-5A1C7B9D0E42}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
VersionInfoVersion={#NumericVersion}
VersionInfoProductVersion={#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}/releases
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#OutputDir}
OutputBaseFilename=Winshot-Setup-{#AppVersion}
SetupIconFile=..\src\Winshot\Resources\Images\AppIcon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no
ChangesAssociations=yes
LicenseFile=..\LICENSE

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#PublishDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\NOTICE.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\src\Winshot\Resources\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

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

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    { Remove the launch-at-login entry the app may have created. User data (settings, history,
      recordings) is kept, like macshot keeps ~/Library data when the app is deleted. }
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'Winshot');
  end;
end;
