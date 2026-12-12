; Inno Setup script. Build: iscc /DAppVersion=0.1.0 packaging\windows\staged.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
[Setup]
AppId={{6B1F2A52-3C0B-4C7B-9B5E-5D2E5C1A7A10}
AppName=Staged
AppVersion={#AppVersion}
AppComments=Stage your thoughts. Commit your work.
AppPublisher=Vinc0739
AppPublisherURL=https://github.com/Vinc0739/staged
DefaultDirName={autopf}\Staged
DefaultGroupName=Staged
UninstallDisplayIcon={app}\staged.exe
OutputDir=..\..\dist
OutputBaseFilename=Staged-{#AppVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
SetupIconFile=..\..\assets\icon\staged.ico
LicenseFile=..\..\LICENSE
[Files]
Source: "..\..\target\release\staged.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{group}\Staged"; Filename: "{app}\staged.exe"
Name: "{autodesktop}\Staged"; Filename: "{app}\staged.exe"; Tasks: desktopicon
[Tasks]
Name: "desktopicon"; Description: "Create a desktop icon"; Flags: unchecked
[Run]
Filename: "{app}\staged.exe"; Description: "Start Staged"; Flags: nowait postinstall skipifsilent
