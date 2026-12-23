; Installer for Windows (Inno Setup 6). Installs for the current user, so it
; asks for no administrator rights.
;   ISCC.exe /DVersion=3.0.0 packaging\windows\cognet.iss
; Expects target\release\cognet.exe (signed first, for a public release).

#ifndef Version
  #error Pass the version: /DVersion=x.y.z
#endif

[Setup]
AppId={{7E0C5B0B-3C1B-4B0C-9A64-5C0D6E2C0F11}
AppName=Cognet
AppVersion={#Version}
AppVerName=Cognet {#Version}
AppPublisher=The Cognet authors
AppPublisherURL=https://github.com/theraghavraman/cognet
AppSupportURL=https://github.com/theraghavraman/cognet/issues
VersionInfoVersion={#Version}
DefaultDirName={autopf}\Cognet
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile=..\..\LICENSE-MIT
SetupIconFile=..\..\assets\icon\cognet.ico
UninstallDisplayIcon={app}\cognet.exe
OutputDir=..\..\dist
OutputBaseFilename=cognet-{#Version}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Tasks]
Name: desktopicon; Description: "Put an icon on the desktop"; Flags: unchecked

[Files]
Source: "..\..\target\release\cognet.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Cognet"; Filename: "{app}\cognet.exe"
Name: "{autodesktop}\Cognet"; Filename: "{app}\cognet.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\cognet.exe"; Description: "Open Cognet"; Flags: nowait postinstall skipifsilent
