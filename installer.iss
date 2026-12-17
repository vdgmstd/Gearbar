#define VersionFile FileOpen(AddBackslash(SourcePath) + "VERSION")
#define Version Trim(FileRead(VersionFile))
#expr FileClose(VersionFile)

[Setup]
AppId={{8194A498-A950-4F6C-A417-81CBFEB2B746}
AppName=GearBar
AppVersion={#Version}
AppVerName=GearBar {#Version}
AppPublisher=coldestheart
AppPublisherURL=https://github.com/vdgmstd/Gearbar
AppSupportURL=https://github.com/vdgmstd/Gearbar/issues
AppUpdatesURL=https://github.com/vdgmstd/Gearbar/releases
VersionInfoVersion={#Version}.0
VersionInfoProductVersion={#Version}
VersionInfoCompany=coldestheart
VersionInfoDescription=GearBar Setup
VersionInfoProductName=GearBar
VersionInfoCopyright=Copyright (C) 2026 coldestheart. GPL-3.0-or-later
VersionInfoOriginalFileName=GearBar-Setup.exe
VersionInfoTextVersion={#Version}
DefaultDirName={localappdata}\Programs\GearBar
DefaultGroupName=GearBar
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=target\release
OutputBaseFilename=GearBar-Setup
SetupIconFile=res\GearBar.ico
UninstallDisplayIcon={app}\GearBar.exe
UninstallDisplayName=GearBar
CloseApplications=no
; Tells Explorer to refresh its icons after installing, so a new app icon shows at once.
ChangesAssociations=yes
RestartApplications=no
; Uncompressed payload: avoids LZMA "ObfuscatedPoly" heuristics that flag solid/compressed Inno stubs.
; Do not enable SignedUninstaller without a real SignTool / code-signing certificate (Inno aborts otherwise).
Compression=none
SolidCompression=no
Encryption=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"

[Files]
Source: "target\release\GearBar.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "NOTICE"; DestDir: "{app}"; DestName: "NOTICE.txt"; Flags: ignoreversion

[Icons]
Name: "{group}\GearBar"; Filename: "{app}\GearBar.exe"

[Registry]
; Default Start with Windows = On for new installs; do not overwrite if the user already removed it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "GearBar"; ValueData: """{app}\GearBar.exe"""; Flags: uninsdeletevalue createvalueifdoesntexist

[Run]
Filename: "{app}\GearBar.exe"; Flags: nowait postinstall skipifsilent
Filename: "{app}\GearBar.exe"; Parameters: "--updated"; Flags: nowait skipifnotsilent; Check: RestartAfterUpdate

[Code]
function RestartAfterUpdate(): Boolean;
begin
  Result := ExpandConstant('{param:AUTORESTART|0}') = '1';
end;

procedure StopProgram(const Path: String);
var
  ExitCode: Integer;
begin
  if FileExists(Path) then
  begin
    Exec(Path, '--exit', '', SW_HIDE, ewWaitUntilTerminated, ExitCode);
    Sleep(750);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  StopProgram(ExpandConstant('{app}\GearBar.exe'));
end;
