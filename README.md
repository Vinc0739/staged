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

Notizen sind Text und Text gehört in die Versionsverwaltung. Staged speichert jede Notiz als Markdown-Datei in einem Git-Repository und zeigt dir zu jeder Notiz, was sich geändert hat, was gesichert ist und was noch aussteht. Du musst Git nicht kennen, kannst es aber jederzeit selbst benutzen.

- **Dateien bleiben deine.** Reines Markdown in einem normalen Repository, lesbar mit jedem Editor, nichts ist eingesperrt.
- **Ein durchgehender Text.** Kein Block-System: Tabellen, Formeln, Code und Listen sind Elemente im Fließtext.
- **Git ohne Hürden.** Anmelden mit GitHub oder GitLab, einen Repository-Namen wählen, fertig. Konto und Repository bleiben in den Einstellungen unter deiner Kontrolle, manuelle Änderungen am Repository sind erlaubt.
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

## Roadmap

- [x] Name, Logo und Design System
- [x] Design: Editor, Tabellen mit Formeln, Kontextmenüs, Hotkeys, Git-Integration
- [ ] Fenster, Seitenleiste als Baum und Eigenschaften
- [ ] Markdown-Editor mit eingefügten Elementen
- [ ] Tabellen-Element mit Formel-Engine
- [ ] Git: Anmeldung mit GitHub und GitLab, Repository wählen, automatisches Synchronisieren
- [ ] Notizstatus, Verlauf und Vergleich
- [ ] Befehlspalette, Kontextmenüs, Hotkeys
- [ ] Canvas- und Draw-Seiten
- [ ] Erste Releases für macOS, Linux und Windows

## Papierkorb

Gelöschte Notizen und Ordner liegen im Papierkorb von Staged unter `<Notizordner>/.staged/trash/<Zeit>-<Name>/` (mit einer kleinen `meta.toml`: ursprünglicher Pfad, Löschzeit, Art, Titel, Icon). Das ist ein einfaches Verschieben auf demselben Datenträger und funktioniert auf Linux, macOS und Windows gleich. Wiederherstellen legt den Eintrag an den alten Ort zurück (fehlende Ordner werden neu angelegt, ein belegter Name bekommt eine Nummer, nichts wird überschrieben). Die Ansicht „Papierkorb“ öffnest du mit `Strg Umschalt Entf`, über die Seitenleiste oder die Befehlspalette; endgültiges Löschen fragt immer nach. Die Einstellung `files.trash_retention_days` (Standard 30, `0` = nie) räumt beim Start auf, `files.delete_mode` wählt zwischen „Intern“ und dem Papierkorb des Betriebssystems („System“).

`.staged/trash/` ist versteckt (nicht im Baum) und gehört in die Ignorierliste der Git-Sicherung (`notes::trash::REPO_IGNORE`); `.staged/settings.toml` bleibt davon unberührt.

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
