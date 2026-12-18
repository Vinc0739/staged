; Inno-Setup-Skript. Bauen: iscc /DAppVersion=0.2.0 /DAppNumVersion=0.2.0 packaging\windows\staged.iss
; AppNumVersion ist die Version nur aus Zahlen (ohne -rc.1, -test), für die Dateiversion.
;
; Updates: Ein neues Setup ersetzt die alte Version an Ort und Stelle (gleiche AppId).
; Notizen (Notizordner), Einstellungen (%APPDATA%\staged) und der Token
; (Windows-Anmeldeinformationsverwaltung) liegen außerhalb von {app} und bleiben
; bei Update und Deinstallation unberührt; eine neue Einrichtung ist nicht nötig.
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef AppNumVersion
  #define AppNumVersion "0.0.0"
#endif
[Setup]
; Die AppId nie ändern: an ihr erkennt Setup eine vorhandene Installation.
AppId={{6B1F2A52-3C0B-4C7B-9B5E-5D2E5C1A7A10}
AppName=Staged
AppVersion={#AppVersion}
AppVerName=Staged {#AppVersion}
AppComments=Notiz-App für den Desktop mit eingebauter Git-Sicherung
AppPublisher=Vinc0739
AppPublisherURL=https://github.com/Vinc0739/staged
AppUpdatesURL=https://github.com/Vinc0739/staged/releases
VersionInfoVersion={#AppNumVersion}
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
; Läuft Staged noch, bittet Setup die App, sich zu beenden; dabei sichert Staged
; offene Notizen. Beendet sie sich nicht, bittet Setup darum, sie von Hand zu schließen.
; Kein Erzwingen: ein hart beendeter Prozess könnte ungesicherten Text verlieren.
CloseApplications=yes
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
[Code]
// Eine ältere Installation für alle Benutzer (Administratorrechte) würde neben der
// neuen Installation pro Benutzer bestehen bleiben. Dann zuerst diese entfernen lassen.
const MachineUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B1F2A52-3C0B-4C7B-9B5E-5D2E5C1A7A10}_is1';

function InitializeSetup(): Boolean;
begin
  Result := True;
  if RegKeyExists(HKLM, MachineUninstallKey) then
  begin
    SuppressibleMsgBox('Staged ist auf diesem Rechner bereits für alle Benutzer installiert. ' +
      'Bitte diese Installation zuerst unter Einstellungen > Apps entfernen (dafür sind ' +
      'Administratorrechte nötig). Notizen und Einstellungen bleiben dabei erhalten.',
      mbError, MB_OK, IDOK);
    Result := False;
  end;
end;
[Run]
Filename: "{app}\staged.exe"; Description: "Staged starten"; Flags: nowait postinstall skipifsilent
