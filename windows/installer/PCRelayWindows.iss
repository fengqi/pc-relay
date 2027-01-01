; PC Relay Windows Installer (Inno Setup 6)
; Usage:
;   iscc /DMyAppVersion=0.1.2 /DMyExePath=..\target\release\PCRelayWindows.exe windows\installer\PCRelayWindows.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifndef MyExePath
  #define MyExePath "..\target\release\PCRelayWindows.exe"
#endif

#ifndef MyOutputDir
  #define MyOutputDir "..\target\installer"
#endif

#define MyAppName "PC Relay"
#define MyAppExeName "PCRelayWindows.exe"
#define MyAppPublisher "fengqi"
#define MyAppURL "https://github.com/fengqi/pc-relay"

[Setup]
AppId={{8E3C2F71-4A19-4C8B-9B62-7D4E5F1A2B3C}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
; Install per-user under %LOCALAPPDATA%\Programs\PCRelay by default (no UAC prompt required).
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\PCRelay
UsePreviousAppDir=yes
DisableWelcomePage=yes
DisableProgramGroupPage=yes
DisableDirPage=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\Assets\AppIcon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
CloseApplications=yes
RestartApplications=no
OutputDir={#MyOutputDir}
OutputBaseFilename=PCRelayWindows-win-x64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "autostart"; Description: "Launch {#MyAppName} automatically when Windows starts"; GroupDescription: "Additional options:"
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional options:"; Flags: unchecked

[Files]
Source: "{#MyExePath}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "PCRelayWindows"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WM_CLOSE = $0010;
  UninstallRegKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{8E3C2F71-4A19-4C8B-9B62-7D4E5F1A2B3C}_is1';

function GetInstalledVersion(var InstalledVer: string): Boolean;
begin
  InstalledVer := '';
  Result := RegQueryStringValue(HKCU, UninstallRegKey, 'DisplayVersion', InstalledVer)
    or RegKeyExists(HKCU, UninstallRegKey);
end;

function InitializeSetup(): Boolean;
var
  InstalledVer: string;
  Prompt: string;
begin
  Result := True;
  if (not WizardSilent) and GetInstalledVersion(InstalledVer) then
  begin
    if InstalledVer <> '' then
      Prompt := 'PC Relay ' + InstalledVer + ' is already installed.' + #13#10#13#10 +
        'Close any running instance and install PC Relay {#MyAppVersion} over it?' + #13#10 +
        'Your saved pairing configuration and keys will be preserved.'
    else
      Prompt := 'PC Relay is already installed.' + #13#10#13#10 +
        'Close any running instance and install PC Relay {#MyAppVersion} over it?' + #13#10 +
        'Your saved pairing configuration and keys will be preserved.';

    if MsgBox(Prompt, mbConfirmation, MB_YESNO or MB_DEFBUTTON1) <> IDYES then
      Result := False;
  end;
end;

// Gracefully close all running tray instances so tray icons and BLE GATT services clean up before overwrite/uninstall.
procedure CloseRunningTrayApp;
var
  Hwnd: HWND;
  Attempts: Integer;
  ResultCode: Integer;
begin
  Attempts := 0;
  while Attempts < 30 do
  begin
    Hwnd := FindWindowByClassName('PCRelayTrayHiddenWindow');
    if Hwnd = 0 then
      Exit;
    PostMessage(Hwnd, WM_CLOSE, 0, 0);
    Sleep(100);
    Attempts := Attempts + 1;
  end;

  // Fallback if any instance remains unresponsive after 3 seconds.
  if FindWindowByClassName('PCRelayTrayHiddenWindow') <> 0 then
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#MyAppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Sleep(200);
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  // Close before Inno Setup enters the preparing/file-lock check page.
  if CurPageID = wpReady then
    CloseRunningTrayApp;
  Result := True;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  // Fallback for /SILENT and /VERYSILENT installs where NextButtonClick is skipped.
  if CurStep = ssInstall then
    CloseRunningTrayApp;
end;

function InitializeUninstall(): Boolean;
begin
  CloseRunningTrayApp;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  ConfigDir: string;
begin
  if (CurUninstallStep = usPostUninstall) and (not UninstallSilent) then
  begin
    ConfigDir := ExpandConstant('{userappdata}\PCRelay');
    if DirExists(ConfigDir) then
    begin
      if MsgBox('Remove saved pairing configuration and keys in ' + ConfigDir + '?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(ConfigDir, True, True, True);
    end;
  end;
end;
