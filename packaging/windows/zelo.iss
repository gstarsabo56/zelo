; Inno Setup 6 installer script for Zelo (Windows x64 user-level install - zero UAC required)
; Installed into %LOCALAPPDATA%\Programs\Zelo so no Administrator elevation prompt is required.

#ifndef MyAppVersion
  #define MyAppVersion "1.5.0"
#endif

[Setup]
AppId={{C7B42E91-8A3F-4D12-B6E8-9F1A5D204C73}
AppName=Zelo
AppVersion={#MyAppVersion}
AppVerName=Zelo {#MyAppVersion}
AppPublisher=Zelo Contributors
DefaultDirName={autopf}\Zelo
DefaultGroupName=Zelo
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Zelo-Setup-x64
SetupIconFile=..\..\assets\zelo.ico
UninstallDisplayIcon={app}\zelo.exe
UninstallDisplayName=Zelo
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\..\target\release\zelo.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\zelo.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\zelo.png"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\Zelo-windows-x64\bin\ffmpeg.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\Zelo-windows-x64\bin\ffprobe.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\Zelo-windows-x64\bin\FFMPEG-LICENSE.txt"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Zelo"; Filename: "{app}\zelo.exe"; IconFilename: "{app}\zelo.ico"; AppUserModelID: "io.zelo.desktop"
Name: "{autodesktop}\Zelo"; Filename: "{app}\zelo.exe"; IconFilename: "{app}\zelo.ico"; AppUserModelID: "io.zelo.desktop"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\io.zelo.desktop"; ValueType: string; ValueName: "DisplayName"; ValueData: "Zelo"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\io.zelo.desktop"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\zelo.png"; Flags: uninsdeletekey

[Run]
Filename: "{app}\zelo.exe"; Description: "{cm:LaunchProgram,Zelo}"; Flags: nowait postinstall skipifsilent runasoriginaluser
