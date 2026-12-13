; The Windows installer for RustyTube, made with Inno Setup 6 (https://jrsoftware.org/isinfo.php).
; It packs the folder from packaging/build-windows.sh (rustytube-VERSION-windows-x64).
;
;   iscc /DAppVersion=0.2.0 /DSourceDir=..\..\target\rustytube-0.2.0-windows-x64 /O..\..\dist rustytube.iss
;
; By default it installs just for you (no admin needed) into %LOCALAPPDATA%\Programs\RustyTube;
; it can also install for everyone. Your settings (%APPDATA%\rustytube) stay when you uninstall.
; RustyTube's updater runs it quietly:  setup.exe /VERYSILENT /CURRENTUSER /UPDATE=1 /RELAUNCH=1
;   /UPDATE=1    closes RustyTube's leftover processes (like the upload checker) first
;   /RELAUNCH=1  starts RustyTube again afterwards

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=the bundle folder
#endif

[Setup]
; Never change AppId: Windows uses it to know this is the same program when updating.
AppId={{371f3fca-db13-454d-8d15-aff2621f2877}
AppName=RustyTube
AppVersion={#AppVersion}
AppVerName=RustyTube {#AppVersion}
AppPublisher=RustyTube contributors
AppPublisherURL=https://github.com/NightWeb117/RustyTube
AppSupportURL=https://github.com/NightWeb117/RustyTube/issues
AppUpdatesURL=https://github.com/NightWeb117/RustyTube/releases
AppComments=Unofficial YouTube app, not made or endorsed by YouTube or Google.
DefaultDirName={autopf}\RustyTube
DefaultGroupName=RustyTube
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#SourceDir}\LICENSE.txt
SetupIconFile=rustytube.ico
UninstallDisplayIcon={app}\rustytube.exe
UninstallDisplayName=RustyTube
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
OutputBaseFilename=rustytube-{#AppVersion}-windows-x64-setup
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "desktopicon"; Description: "Put a RustyTube shortcut on my desktop"; GroupDescription: "Shortcuts:"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
; Old helper files from an earlier version (so updates start clean).
Type: filesandordirs; Name: "{app}\python"
Type: filesandordirs; Name: "{app}\tools"

[Icons]
Name: "{autoprograms}\RustyTube"; Filename: "{app}\rustytube.exe"; WorkingDir: "{app}"; Comment: "Watch YouTube with RustyTube"
Name: "{autodesktop}\RustyTube"; Filename: "{app}\rustytube.exe"; WorkingDir: "{app}"; Comment: "Watch YouTube with RustyTube"; Tasks: desktopicon

[Registry]
; Upload alerts start at login if you turn them on in RustyTube; remove that when uninstalling.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "RustyTubeAlerts"; ValueType: none; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\rustytube.exe"; Description: "Open RustyTube now"; Flags: nowait postinstall skipifsilent
; After an automatic update (also when quiet).
Filename: "{app}\rustytube.exe"; Description: "Open RustyTube"; Flags: nowait postinstall runasoriginaluser; Check: WantRelaunch

[UninstallRun]
; Stop RustyTube (and its upload checker) so all its files can be removed.
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM rustytube.exe"; Flags: runhidden; RunOnceId: "StopRustyTube"

[UninstallDelete]
; Python makes __pycache__ folders while RustyTube runs.
Type: filesandordirs; Name: "{app}\python"
Type: filesandordirs; Name: "{app}\tools"

[Code]
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

function WantRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RELAUNCH|0}') = '1';
end;

// When RustyTube updates itself: give it a moment to close, then stop anything of it that's
// still running (the upload checker), so its files can be replaced.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if IsUpdate then
  begin
    Sleep(1500);
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM rustytube.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
    Sleep(500);
  end;
end;
