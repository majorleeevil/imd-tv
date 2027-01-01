; Makes dist\IMD-TV-Setup.exe; windows.ps1 runs it. For the user who opens it only, so no administrator is asked for.
; Playlists and settings are in %APPDATA%\IMD TV: updating and uninstalling leave them alone.
[Setup]
; Never change this: Windows knows by it that a newer one is an update.
AppId={{6E0B6B0B-5B0C-4B55-9C0E-2D7C3A1F84D1}
AppName=IMD TV
AppVersion={#Version}
AppPublisher=IMD TV
DefaultDirName={autopf}\IMD TV
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableProgramGroupPage=yes
WizardStyle=modern
; The app may be closing still when its update begins.
CloseApplications=force
RestartApplications=no
SetupIconFile=imd-tv.ico
UninstallDisplayIcon={app}\imd-tv.exe
OutputDir=..\dist
OutputBaseFilename=IMD-TV-Setup

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\imd-tv.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\target\mpv\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"
Source: "..\NOTICE"; DestDir: "{app}"
Source: "..\target\THIRD-PARTY.txt"; DestDir: "{app}"
Source: "..\app\ui\*-OFL.txt"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\IMD TV"; Filename: "{app}\imd-tv.exe"
Name: "{autodesktop}\IMD TV"; Filename: "{app}\imd-tv.exe"; Tasks: desktopicon

[Registry]
; What the app's own setting for opening when the computer starts has written.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "IMD TV"; ValueType: none; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\imd-tv.exe"; Description: "{cm:LaunchProgram,IMD TV}"; Flags: nowait postinstall skipifsilent
; An update from inside the app, which closed for it.
Filename: "{app}\imd-tv.exe"; Flags: nowait; Check: Updating

[Code]
function Updating: Boolean;
begin
  Result := ExpandConstant('{param:start|0}') = '1';
end;
