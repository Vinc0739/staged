; Inno-Setup-Skript. Bauen: iscc /DAppVersion=0.1.0 packaging\windows\staged.iss
;
; Updates: Ein neues Setup ersetzt die alte Version an Ort und Stelle (gleiche AppId).
; Notizen (Notizordner), Einstellungen (%APPDATA%\staged) und der Token
; (Windows-Anmeldeinformationsverwaltung) liegen außerhalb von {app} und bleiben
; bei Update und Deinstallation unberührt; eine neue Einrichtung ist nicht nötig.
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
[Setup]
; Die AppId nie ändern: an ihr erkennt Setup eine vorhandene Installation.
AppId={{6B1F2A52-3C0B-4C7B-9B5E-5D2E5C1A7A10}
AppName=Staged
AppVersion={#AppVersion}
AppVerName=Staged {#AppVersion}
AppComments=Stage your thoughts. Commit your work.
AppPublisher=Vinc0739
AppPublisherURL=https://github.com/Vinc0739/staged
AppUpdatesURL=https://github.com/Vinc0739/staged/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Staged
DefaultGroupName=Staged
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\staged.exe
OutputDir=..\..\dist
OutputBaseFilename=Staged-{#AppVersion}-windows-x86_64-setup
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Nur für den aktuellen Benutzer: keine Administratorrechte, und ein Update
; landet immer in derselben Installation.
PrivilegesRequired=lowest
; Läuft Staged noch, schließt Setup die App vor dem Ersetzen der Datei.
CloseApplications=force
RestartApplications=no
SetupIconFile=..\..\assets\icon\staged.ico
LicenseFile=..\..\LICENSE
[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
[Files]
Source: "..\..\target\release\staged.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{group}\Staged"; Filename: "{app}\staged.exe"
Name: "{autodesktop}\Staged"; Filename: "{app}\staged.exe"; Tasks: desktopicon
[Tasks]
Name: "desktopicon"; Description: "Verknüpfung auf dem Desktop anlegen"; Flags: unchecked
[Run]
Filename: "{app}\staged.exe"; Description: "Staged starten"; Flags: nowait postinstall skipifsilent
