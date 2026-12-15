[Setup]
AppId={{8D6E4A2F-5E94-4C3A-B1B2-94E7A8F21D90}
AppName=ISF-FlyOut
AppVersion=1.1.0
AppPublisher=laciisf
AppPublisherURL=https://github.com/laciisf/isf-flyouts
AppSupportURL=https://github.com/laciisf/isf-flyouts/issues
AppUpdatesURL=https://github.com/laciisf/isf-flyouts/releases
PrivilegesRequired=lowest
DefaultDirName={localappdata}\isf-flyouts
DefaultGroupName=ISF-FlyOut
OutputDir=..\dist
OutputBaseFilename=isf-flyouts-setup
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
AppMutex=Local\isf_flyouts_single_instance
CloseApplications=yes
UninstallDisplayIcon={app}\isf-flyouts.exe
SetupIconFile=..\assets\icon.ico

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "autostart"; Description: "Start ISF-FlyOut with Windows"; GroupDescription: "Startup:";

[Files]
Source: "..\target\release\isf-flyouts.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ISF-FlyOut"; Filename: "{app}\isf-flyouts.exe"
Name: "{autodesktop}\ISF-FlyOut"; Filename: "{app}\isf-flyouts.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ISFFlyouts"; ValueData: """{app}\isf-flyouts.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\isf-flyouts.exe"; Description: "Launch ISF-FlyOut"; Flags: nowait postinstall skipifsilent

[Code]
procedure StopRunningApp();
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM isf-flyouts.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopRunningApp();
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    StopRunningApp();
  end;
end;
