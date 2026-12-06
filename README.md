<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

**Notes that commit.** <!-- provisional slogan -->

A fast, keyboard-driven desktop notes app with built-in Git sync.<br>
Written in Rust with [GPUI](https://www.gpui.rs).

[![CI](https://github.com/Vinc0739/staged/actions/workflows/ci.yml/badge.svg)](https://github.com/Vinc0739/staged/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue.svg)](LICENSE)
![Status: pre-release](https://img.shields.io/badge/status-pre--release-orange.svg)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-lightgrey.svg)

[Features](#features) · [Install](#install) · [Quick start](#quick-start) · [Git setup](#git-setup) · [Build](#build-from-source) · [Roadmap](docs/roadmap.md) · [Contributing](#contributing)

</div>

> [!NOTE]
> Staged is **pre-release software**. There are no stable releases yet, features are still moving and your notes folder deserves a backup. The interface is currently **German only**; an English UI is not planned yet. Eine deutsche Kurzfassung steht unten.

<!-- TODO: screenshots in assets/screenshot-light.png and assets/screenshot-dark.png -->
<p align="center"><em>Screenshot placeholder: editor, note tree and history (light and dark)</em></p>

## What it is

Notes are text, and text belongs in version control. Staged stores every note as a plain Markdown file in an ordinary Git repository and shows, per note, what changed, what is saved and what is pending. It uses the real Git vocabulary (commit, push, pull, branch, diff), explains it briefly, and lets you work with Git in the same folder at any time. Nothing is locked in.

## Features

- **Notes as plain files.** Markdown in a normal folder, readable by any editor.
- **Git sync.** Sign in with GitHub or GitLab (or paste a token), pick a repository name, done. Local use works without any account.
- **Automatic commits.** "Automatic" mode commits, pulls (merge, never rebase) and pushes in the background; "Manual" mode collects changes in a review view.
- **Branches, history and diff.** Per-note status, history, comparison of versions, conflict handling that never loses text.
- **Editor.** One continuous text: tables with spreadsheet formulas (`=SUMME(B2:B9)`), LaTeX formulas, code blocks, outline, find in all notes, tabs and split view.
- **Command palette.** Every action is searchable (`Ctrl K`).
- **Keyboard first.** Everything is reachable without a mouse; context menu on every object.
- **Trash and recovery.** Deleted notes can be restored; unsaved tabs are backed up when closed.
- **Page types.** Standard Markdown, PDF and PowerPoint documents; Canvas and Draw are planned.

## Install

No stable release yet. Pre-release builds (unsigned) appear on the [Releases](https://github.com/Vinc0739/staged/releases) page once the first tag is published:

| Platform | File | Notes |
| --- | --- | --- |
| Windows | `.zip` or `-setup.exe` | Unsigned: SmartScreen shows a warning ("More info" > "Run anyway"). |
| macOS | `.dmg` (universal) | Unsigned and not notarised yet: right-click > Open on first start. |
| Linux | `.AppImage` or `.tar.gz` | `chmod +x` and run. Needs Vulkan drivers. |

Verify downloads against `SHA256SUMS`. winget, Scoop and Homebrew are planned, see [docs/distribution.md](docs/distribution.md). Until then, [build from source](#build-from-source). Staged calls your system `git` (2.25 or newer), so install Git first.

## Quick start

1. Start Staged. Notes live in the folder set by `files.root` (default `~/Notizen`, override with `STAGED_NOTES_DIR`). It is only created when you write the first note.
2. `Ctrl K` opens the command palette, `Ctrl /` shows all shortcuts.
3. Create a note, write. Tabs, tree and search work as in any editor.
4. Optional: connect Git (next section). The app stays fully usable offline.

## Git setup

Menu **Git > Mit GitHub oder GitLab verbinden...** (also in the palette). Two ways to sign in:

1. **Browser (OAuth device flow).** No local server, no client secret. This needs the client ID of an OAuth app. There is **no registered Staged app yet**; a GitHub App with device flow is planned. Until then register your own OAuth app and set `STAGED_GITHUB_CLIENT_ID` / `STAGED_GITLAB_CLIENT_ID` (details in the German section below).
2. **Personal access token.** Paste a token (GitHub: classic, scope `repo`; GitLab: scope `api`). Works today.

Tokens are stored only in the OS keychain, never in settings files, remote URLs or process arguments. Staged never runs `reset --hard`, `clean` or force-push.

## Build from source

Requirements: [rustup](https://rustup.rs) (the pinned toolchain in `rust-toolchain.toml` installs itself), Git, and the GPUI system libraries.

```sh
git clone https://github.com/Vinc0739/staged.git
cd staged
cargo run --release
```

- **Windows:** Visual Studio Build Tools (MSVC, Windows SDK) and CMake.
- **macOS:** Xcode command line tools (`xcode-select --install`) and Xcode's Metal toolchain.
- **Linux (Debian/Ubuntu):**

```sh
sudo apt-get install -y gcc g++ clang cmake pkg-config libasound2-dev libfontconfig-dev \
  libwayland-dev libxkbcommon-x11-dev libxkbcommon-dev libssl-dev libzstd-dev libvulkan-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libdrm-dev libgbm-dev libglib2.0-dev libgit2-dev
```

GPUI is pinned to a Zed commit in `Cargo.toml`; its API changes often. Tests run without a window or GPU: `cargo test`.

## Configuration and shortcuts

Settings live in the app (Settings dialog) and in `.staged/settings.toml` in the notes folder. All shortcuts can be changed; defaults:

| Action | Key |
| --- | --- |
| Command palette | `Ctrl K` |
| All shortcuts | `Ctrl /` or `?` |
| Switch panes | `Ctrl 1` `Ctrl 2` `Ctrl 3`, `F6` |
| Close / reopen tab | `Ctrl W` / `Ctrl Shift T` |
| Search all notes | `Ctrl Shift F` |
| Commit changes | `Ctrl Shift C` |

On macOS `Ctrl` means `Cmd`. The full German list follows below.

## Roadmap

See [docs/roadmap.md](docs/roadmap.md). Distribution plans: [docs/distribution.md](docs/distribution.md).

## Contributing

Issues and pull requests are welcome, see [docs/CONTRIBUTING.md](docs/CONTRIBUTING.md). Before a PR: `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. The [design system](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C) describes components and tokens.

## License

[Apache License 2.0](LICENSE). Contributions are licensed the same way.

---

## Auf Deutsch

Staged ist eine Notiz-App für den Desktop: Notizen als Markdown-Dateien in einem Git-Repository, automatische Commits, Verlauf und Vergleich, Tabellen mit Formeln, Befehlspalette und volle Tastaturbedienung. Die Oberfläche ist deutsch. Das Projekt ist noch in früher Entwicklung (pre-release). Die folgenden Abschnitte enthalten die ausführliche deutsche Dokumentation.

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

## Papierkorb

Gelöschte Notizen und Ordner liegen im Papierkorb von Staged unter `<Notizordner>/.staged/trash/<Zeit>-<Name>/` (mit einer kleinen `meta.toml`: ursprünglicher Pfad, Löschzeit, Art, Titel, Icon). Das ist ein einfaches Verschieben auf demselben Datenträger und funktioniert auf Linux, macOS und Windows gleich. Wiederherstellen legt den Eintrag an den alten Ort zurück (fehlende Ordner werden neu angelegt, ein belegter Name bekommt eine Nummer, nichts wird überschrieben). Die Ansicht „Papierkorb“ öffnest du mit `Strg Umschalt Entf`, über die Seitenleiste oder die Befehlspalette; endgültiges Löschen fragt immer nach. Die Einstellung `files.trash_retention_days` (Standard 30, `0` = nie) räumt beim Start auf, `files.delete_mode` wählt zwischen „Intern“ und dem Papierkorb des Betriebssystems („System“).

`.staged/trash/` ist versteckt (nicht im Baum). Staged trägt ihn beim Abgleich in die `.gitignore` des Notizordners ein (`notes::trash::REPO_IGNORE`, ohne vorhandene Zeilen zu ändern); `.staged/settings.toml` wird nur mitgenommen, wenn `git.settings_in_repo` an ist.
