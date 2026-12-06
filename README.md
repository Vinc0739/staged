<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

**Notes that commit.**

Eine schnelle, tastaturgesteuerte Notiz-App für den Desktop mit eingebauter Git-Synchronisierung.<br>
Geschrieben in Rust mit [GPUI](https://www.gpui.rs).

[![Lizenz: Apache 2.0](https://img.shields.io/badge/Lizenz-Apache%202.0-blue.svg)](LICENSE)
![Status: Frühe Entwicklung](https://img.shields.io/badge/Status-fr%C3%BChe%20Entwicklung-orange.svg)
![Rust](https://img.shields.io/badge/Rust-stable-informational.svg?logo=rust)
![Plattformen](https://img.shields.io/badge/Plattformen-macOS%20%C2%B7%20Linux%20%C2%B7%20Windows-lightgrey.svg)

[Konzept](#konzept) · [Funktionen](#funktionen) · [Installation](#installation) · [Roadmap](#roadmap) · [Mitwirken](#mitwirken)

</div>

> [!NOTE]
> Staged befindet sich in früher Entwicklung. Das Design steht, die App selbst ist erst ein Gerüst. Es gibt noch keine Releases.

<!-- TODO: Screenshot der App (hell und dunkel) in assets/screenshot-*.png ablegen und hier einbinden -->

## Konzept

Notizen sind Text und Text gehört in die Versionsverwaltung. Staged speichert jede Notiz als Markdown-Datei in einem Git-Repository und zeigt dir zu jeder Notiz, was sich geändert hat, was gesichert ist und was noch aussteht. Staged benutzt die echten Git-Begriffe (Commit, Push, Pull, Branch, Diff), erklärt sie kurz auf Deutsch und lässt dich jederzeit selbst mit Git im Ordner arbeiten.

- **Dateien bleiben deine.** Reines Markdown in einem normalen Repository, lesbar mit jedem Editor, nichts ist eingesperrt.
- **Ein durchgehender Text.** Kein Block-System: Tabellen, Formeln, Code und Listen sind Elemente im Fließtext.
- **Git ohne Hürden.** Anmelden mit GitHub oder GitLab (oder mit einem eigenen Token), einen Repository-Namen wählen, fertig. „Automatisch“ committet und pusht im Hintergrund, „Manuell“ sammelt Änderungen in der Änderungsansicht. Konto und Repository bleiben in den Einstellungen unter deiner Kontrolle, manuelle Änderungen am Repository sind erlaubt.
- **Tastatur zuerst.** Alles ist ohne Maus erreichbar.

## Funktionen

| Bereich | Was Staged kann |
| --- | --- |
| **Editor** | Markdown als durchgehender Text, Formeln (LaTeX), Python-Codeblöcke, einstellbarer Zeilenabstand |
| **Tabellen** | Excel-ähnliche Tabellen mit Formeln (`=SUMME(B2:B9)`), Zellbezügen, Auswahl, Füllen und Rückgängig |
| **Seitentypen** | Standard (Markdown), Canvas (verbundene Karten frei anordnen), Draw (Diagramme) |
| **Git** | Automatisches Speichern und Synchronisieren, Notizstatus, Verlauf, Änderungen vergleichen, manueller Modus |
| **Tastatur** | Befehlspalette (`Strg K`), Hotkey-Übersicht (`Strg /`), Kontextmenü an jedem Objekt, vollständige Navigation |
| **Gestaltung** | Geist Mono, dunkel neutral grau, keine Rundungen, helles und dunkles Thema |

### Tastatur in Kürze

| Aktion | Taste |
| --- | --- |
| Befehlspalette | `Strg K` |
| Hotkey-Übersicht | `Strg /` oder `?` |
| Bereiche wechseln | `Strg 1` `Strg 2` `Strg 3`, `F6` |
| Kontextmenü | Rechtsklick oder `Menü` / `Umschalt F10` |
| Tabellenzelle bearbeiten | `Enter` oder `F2` |
| Änderungen committen | `Strg Umschalt C` |

### Tabs und Navigation

Notizen öffnen als Tabs: Ein Klick zeigt eine Vorschau (kursiv), die der nächste Klick ersetzt; Doppelklick, Bearbeiten oder Anheften machen sie fest. Die Tabs bleiben pro Fenster erhalten und kommen beim Start zurück (nur vorhandene Dateien). Ein ungespeicherter Tab zeigt einen Punkt; schließt du ihn, wird der Text vorher gesichert.

| Aktion | Taste |
| --- | --- |
| Tab schließen / wieder öffnen | `Strg W` / `Strg Umschalt T` |
| Zwischen Tabs wechseln (zuletzt benutzt zuerst) | `Strg Tab` / `Strg Umschalt Tab` (macOS: `Strg Alt →` / `Strg Alt ←`) |
| Nachbar-Tab | `Strg Bild↓` / `Strg Bild↑` |
| Zu Tab 1 bis 8, letzter Tab, Liste aller Tabs | `Alt 1` bis `Alt 8`, `Alt 9`, `Alt 0` |
| Tab anheften, verschieben | `Strg Alt P`, `Strg Umschalt Bild↑/↓` |
| Andere Tabs, Tabs rechts, alle Tabs schließen | `Strg Alt T`, `Strg Alt R`, `Strg Umschalt W` |
| In allen Notizen suchen | `Strg Umschalt F` (`Alt C` Groß-/Kleinschreibung, `Alt W` ganzes Wort, `Alt R` regulärer Ausdruck) |
| Gehe zu Zeile / zu Überschrift | `Strg G` / `Strg Umschalt O` (Palette mit `#`) |
| Gliederung ein-/ausblenden | `Strg Alt O` |
| Zuletzt geöffnete Notizen | `Strg R` |
| Notiz im Baum zeigen, Pfad kopieren | `Strg Umschalt E`, `Strg Umschalt C` |
| Link folgen, Verweise auf diese Seite | `F12` oder `Strg`-Klick, `Umschalt F12` |
| Alle Notizen speichern | `Strg Alt S` |
| Vollbild, Zen-Modus | `F11`, `Umschalt F11` |
| Zoom Editor / Oberfläche | Editor `Strg =` / `Strg +` (auch als `Strg Umschalt =` auf US-Tastaturen), `Strg -`; Oberfläche `Strg Alt Bild↑` / `Strg Alt Bild↓` (zurücksetzen: `Strg Alt Z`, `Strg Alt Umschalt Z`) |

Geändert gegenüber früheren Versionen: Der Papierkorb liegt jetzt auf `Strg Umschalt Entf` (vorher `Strg Umschalt T`, das nun den letzten Tab wieder öffnet); „Seite schließen“ liegt auf `Strg Alt W`. Die Tabs nutzen `Alt 1` bis `Alt 9`, weil `Strg 1` und `Strg 2` den Fokus wechseln.

Die vollständige Liste steht im [Design System](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C) im Kapitel „Tastatur und Hotkeys“.

## Installation

Es gibt noch keine fertigen Pakete. Bis dahin baust du Staged selbst.

**Voraussetzungen**

- Rust (stable) über [rustup](https://rustup.rs)
- Die Systemabhängigkeiten von GPUI, siehe die [Zed-Dokumentation zum Bauen](https://zed.dev/docs/development)
- Git

```sh
git clone https://github.com/Vinc0739/staged.git
cd staged
cargo run --release
```

> [!WARNING]
> Das Gerüst wurde noch nicht auf allen Plattformen gebaut. GPUI wird direkt aus dem Zed-Repository bezogen und seine API ändert sich häufig. Bei Build-Fehlern hilft ein Blick auf die aktuelle GPUI-Version, `gpui` ist in `Cargo.toml` auf einen festen Commit gepinnt.

## Entwicklung

GPUI ist auf einen festen Zed-Commit gepinnt (siehe `Cargo.toml`); die Toolchain steht in `rust-toolchain.toml` (1.100.0, wie im Zed-Repo). Tests laufen ohne Fenster und GPU: `cargo test`.

Linux-Systempakete (Debian/Ubuntu), so wie sie zum Bauen und Testen gebraucht wurden:

```sh
sudo apt-get install -y gcc g++ clang cmake pkg-config libasound2-dev libfontconfig-dev \
  libwayland-dev libxkbcommon-x11-dev libxkbcommon-dev libssl-dev libzstd-dev libvulkan-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libdrm-dev libgbm-dev libglib2.0-dev libgit2-dev
```

Vor dem Pull Request: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (das macht auch die CI).

### Notizordner

Staged liest die Notizen aus dem Ordner der Einstellung `files.root`. Ist sie leer, gilt die Umgebungsvariable `STAGED_NOTES_DIR` und sonst `~/Notizen`. Der Ordner wird erst angelegt, wenn du die erste Notiz oder den ersten Ordner erstellst; vorher bleibt die Platte unberührt.

## Git einrichten

Staged ruft das **System-`git`** auf (Version 2.25 oder neuer), es bringt kein eigenes mit. Unter Windows installierst du [Git for Windows](https://git-scm.com/download/win) (oder `winget install Git.Git`); Staged findet `git.exe` über `PATH` und an den üblichen Orten. Fehlt Git, sagt Staged das mit einem Installationshinweis. Mit der Umgebungsvariable `STAGED_GIT` kannst du ein bestimmtes `git` vorgeben.

Einrichten: Menü **Git → Mit GitHub oder GitLab verbinden…** (auch in der Befehlspalette, `Strg K`). Die Einrichtung hat drei Schritte: anmelden, Repo benennen (Vorschlag `notizen`, standardmäßig privat, der Name wird live gegen den Anbieter geprüft, „Vorhandenes Repo nehmen“ zeigt deine Repos), fertig. Abbrechen ist jederzeit möglich, die App bleibt lokal nutzbar. Ein Ordner, der noch kein Repo ist, wird initialisiert; ein vorhandenes Remote mit eigener Geschichte wird zusammengeführt (nichts geht verloren). Liegt der Notizordner in einem anderen Git-Repository, lehnt Staged ab und fasst nichts an. **Git → Von Git trennen und abmelden** entfernt den Zugang wieder.

### Anmelden: zwei Wege

**1. Im Browser (OAuth Device Flow).** Kein lokaler Server, kein Redirect: Staged zeigt einen Code, du bestätigst ihn im Browser. Dafür braucht Staged die Client-ID einer OAuth-App. Es gibt noch keine registrierte App; registriere eine eigene (die ID ist kein Geheimnis, ein Client-Secret braucht Staged nie) und trage die ID als Umgebungsvariable ein (oder fest in `src/git/auth.rs`, Konstanten `GITHUB_CLIENT_ID` und `GITLAB_CLIENT_ID`):

*GitHub OAuth App mit Device Flow*

1. github.com → Profilbild → **Settings → Developer settings → OAuth Apps → New OAuth App**.
2. **Application name** `Staged`, **Homepage URL** zum Beispiel `https://github.com/Vinc0739/staged`, **Authorization callback URL** irgendeine gültige URL (zum Beispiel dieselbe; der Device Flow benutzt sie nicht).
3. **Enable Device Flow** ankreuzen (steht auf der Seite „Register a new OAuth application“ und später in den App-Einstellungen). Dann **Register application**.
4. Die **Client ID** kopieren (`Ov23…`). Kein Client Secret erzeugen.
5. Windows (PowerShell): `setx STAGED_GITHUB_CLIENT_ID "Ov23…"`, danach Staged neu starten. Linux/macOS: `export STAGED_GITHUB_CLIENT_ID=Ov23…`.

Angefragt wird nur der Scope `repo` (nötig, um private Repos anzulegen und zu pushen). OAuth-Apps kennen keine feineren Rechte pro Repo; wer das will, nimmt den Weg 2 mit einem fein abgestuften Token.

*GitLab-Anwendung*

1. gitlab.com → Profilbild → **Preferences → Applications → Add new application**.
2. **Name** `Staged`, **Redirect URI** `http://127.0.0.1/` (Pflichtfeld, wird vom Device Flow nicht benutzt), **Confidential** abwählen (öffentlicher Client ohne Secret), **Scopes**: nur `api` (GitLab erlaubt das Anlegen von Projekten nur damit; derselbe Token dient dem Push).
3. **Save application**, die **Application ID** kopieren.
4. `setx STAGED_GITLAB_CLIENT_ID "<Application ID>"` (Windows) bzw. `export STAGED_GITLAB_CLIENT_ID=…`. Der Device Flow braucht GitLab 17.2 oder neuer (gitlab.com erfüllt das). Selbst gehostetes GitLab ist in dieser Version nicht eingebaut.

**2. Personal Access Token einfügen.** Ohne registrierte OAuth-App: in der Einrichtung „Personal Access Token einfügen“ wählen, den Anbieter und den Token einfügen (die Schaltfläche „Seite … öffnen“ führt zur Erzeugung mit vorausgefüllten Rechten). GitHub: **Settings → Developer settings → Personal access tokens → Tokens (classic)**, Recht `repo`. GitLab: **Preferences → Access tokens**, Recht `api`. Staged prüft den Token beim Anbieter, bevor es ihn ablegt.

### Wo der Token liegt

Nur im Schlüsselbund des Betriebssystems: Windows Anmeldeinformationsverwaltung, macOS Schlüsselbund, unter Linux der Kernel-Schlüsselring (`keyutils`; er überlebt keinen Neustart, dann meldest du dich neu an). Der Token steht nie in einer Einstellungsdatei, nie in der Remote-URL (`.git/config` enthält `https://github.com/…/notizen.git` ohne Zugangsdaten) und nie in Argumenten von Prozessen: Git bekommt ihn nur für den einzelnen Aufruf über einen konstanten Credential-Helper und Umgebungsvariablen, und nur, wenn das Remote per https auf dem Host des Anbieters liegt (der Helper prüft Protokoll und Host selbst). Netzwerk-Aufrufe laufen ohne Hooks und ohne Anmeldefenster. Läuft ein Token ab (GitLab immer, GitHub bei ablaufenden App-Tokens), erneuert Staged ihn vor dem Ablauf oder nach einer Ablehnung mit dem im Schlüsselbund abgelegten Erneuerungs-Token; ist auch der abgelaufen, bittet Staged um eine neue Anmeldung.

### Wie abgeglichen wird

- **Automatisch** (Standard): nach dem Schreiben einer Notiz (3 s Ruhe) und alle `git.auto_interval_s` Sekunden committet Staged geänderte Dateien (einheitliche Nachricht `Staged: N Notizen geändert (+a neu, ~m geändert, −d gelöscht) · ±W Wörter`, Dateiliste, Trailer `Staged-Auto: true`), holt Änderungen (Merge, nie Rebase) und pusht. **Manuell**: nur Abholen geschieht von selbst; Committen und Pushen löst du in der Änderungsansicht aus (Git → Änderungen ein-/ausblenden): Dateien wählen, Diff ansehen, Beschreibung schreiben, Commit, optional gleich Push; dazu Pull, Push und die letzten Commits.
- Alles läuft im Hintergrund und blockiert das Tippen nie; offene Notizen werden vor jedem Abgleich geschrieben. **Offline** ist ein Zustand der Statusleiste, kein Fehler; es wird nachgeholt, sobald das Netz wieder da ist.
- **Konflikte**: Standard „Beide behalten“. Haben beide Seiten dieselbe Datei geändert, bleibt deine Fassung unter dem Namen, die andere liegt daneben als `<Name> (Konflikt <Datum>).md`; beide werden committet und synchronisiert. Alternativ „Meine“, „Repo-Version“ oder „Nachfragen“ (`git.conflict`). Bei „Nachfragen“ bleibt die Zusammenführung stehen, dein Text unverändert; die Änderungsansicht (auch im Modus „Automatisch“, erreichbar über den Hinweis) zeigt pro Datei beide Fassungen mit „Meine“, „Repo“ oder „Beide behalten“. Bis zur Entscheidung committet und pusht Staged nichts und zeigt „N Commits nicht gepusht“. Ein Merge, Cherry-Pick, Rebase oder Konflikt, den du selbst im Terminal gestartet hast, wird von Staged nie angefasst oder abgeschlossen; Staged meldet es und wartet, bis du fertig bist. Lokale Dateien, die Staged nie sichert (zum Beispiel `.staged/settings.toml` bei ausgeschalteter Einstellung), blockieren das Abholen nicht: eine betroffene Datei wird erst als `<Name>.lokal` beiseite gelegt (Einstellungen kommen danach an ihren Platz zurück). Beim Verbinden zeigt Staged vorab, welche Dateien hochgeladen werden; `Thumbs.db`, `desktop.ini` und `.DS_Store` bleiben immer draußen. Ändert sich eine offene, ungesicherte Notiz durch einen Pull, erscheint der bekannte Konflikt-Hinweis des Editors.
- Nie destruktiv: kein `reset --hard`, kein `clean`, kein Force-Push. Ungesicherte lokale Änderungen an Dateien, die ein Pull überschreiben würde, bleiben unangetastet (der Abruf wartet). Bei losgelöstem HEAD (detached) tut Staged nichts. Dateien über 50 MB bleiben aus der automatischen Sicherung. Zeilenenden bleiben unverändert (`core.autocrlf=false` für Staged-Aufrufe).
- Von außen geholte oder per Hand gemachte Änderungen erscheinen im Baum; neu geholte Dateien meldet die Änderungsansicht.

## Roadmap

- [x] Name, Logo und Design System
- [x] Design: Editor, Tabellen mit Formeln, Kontextmenüs, Hotkeys, Git-Integration
- [ ] Fenster, Seitenleiste als Baum und Eigenschaften
- [ ] Markdown-Editor mit eingefügten Elementen
- [ ] Tabellen-Element mit Formel-Engine
- [x] Git: Anmeldung mit GitHub und GitLab, Repository wählen, automatisches Synchronisieren
- [ ] Notizstatus, Verlauf und Vergleich
- [ ] Befehlspalette, Kontextmenüs, Hotkeys
- [ ] Canvas- und Draw-Seiten
- [ ] Erste Releases für macOS, Linux und Windows

## Papierkorb

Gelöschte Notizen und Ordner liegen im Papierkorb von Staged unter `<Notizordner>/.staged/trash/<Zeit>-<Name>/` (mit einer kleinen `meta.toml`: ursprünglicher Pfad, Löschzeit, Art, Titel, Icon). Das ist ein einfaches Verschieben auf demselben Datenträger und funktioniert auf Linux, macOS und Windows gleich. Wiederherstellen legt den Eintrag an den alten Ort zurück (fehlende Ordner werden neu angelegt, ein belegter Name bekommt eine Nummer, nichts wird überschrieben). Die Ansicht „Papierkorb“ öffnest du mit `Strg Umschalt Entf`, über die Seitenleiste oder die Befehlspalette; endgültiges Löschen fragt immer nach. Die Einstellung `files.trash_retention_days` (Standard 30, `0` = nie) räumt beim Start auf, `files.delete_mode` wählt zwischen „Intern“ und dem Papierkorb des Betriebssystems („System“).

`.staged/trash/` ist versteckt (nicht im Baum). Staged trägt ihn beim Abgleich in die `.gitignore` des Notizordners ein (`notes::trash::REPO_IGNORE`, ohne vorhandene Zeilen zu ändern); `.staged/settings.toml` wird nur mitgenommen, wenn `git.settings_in_repo` an ist.

## Design System

Komponenten, Beispielseiten, Tokens und Richtlinien findest du im [Staged Design System](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C).

## Mitwirken

Beiträge sind willkommen, auch Ideen und Fehlerberichte.

1. Eröffne zuerst ein Issue, wenn du etwas Größeres vorhast.
2. Forke das Repository und arbeite in einem Branch (`feature/mein-thema`).
3. Halte dich an das Design System und führe vor dem Pull Request `cargo fmt` und `cargo clippy` aus.
4. Beschreibe im Pull Request, was sich ändert und warum.

Mit deinem Beitrag stimmst du zu, dass er unter der Apache-Lizenz 2.0 veröffentlicht wird.

## Lizenz

Staged steht unter der [Apache-Lizenz 2.0](LICENSE).
