<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

**Stage your thoughts. Commit your work.**

Eine schnelle Notiz-App für den Desktop, per Tastatur bedienbar, mit eingebauter Git-Sicherung.<br>
Geschrieben in Rust mit [GPUI](https://www.gpui.rs).

[![CI](https://github.com/Vinc0739/staged/actions/workflows/ci.yml/badge.svg)](https://github.com/Vinc0739/staged/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Vinc0739/staged)](https://github.com/Vinc0739/staged/releases/latest)
[![Lizenz: Apache 2.0](https://img.shields.io/badge/Lizenz-Apache%202.0-blue.svg)](LICENSE)
![Plattform: Windows](https://img.shields.io/badge/Plattform-Windows-lightgrey.svg)

[Funktionen](#funktionen) · [Installation](#installation) · [Erste Schritte](#erste-schritte) · [Selbst bauen](#selbst-bauen) · [Roadmap](docs/roadmap.md) · [Mitmachen](CONTRIBUTING.md)

</div>

<img src="docs/images/screenshot.png" alt="Staged mit einer Notiz aus Tabelle, LaTeX-Formel und Codeblock neben dem Notizbaum" width="900">

> [!NOTE]
> Staged ist eine frühe Version (0.x). Releases gibt es vorerst nur für Windows, die Oberfläche ist deutsch. Sichere deinen Notizordner zusätzlich, etwa über das verbundene Git-Repository.

## Worum es geht

Notizen sind Text, und Text gehört in eine Versionsverwaltung. Staged speichert jede Notiz als Markdown-Datei in einem gewöhnlichen Git-Repository und zeigt pro Notiz, was sich geändert hat, was gesichert ist und was noch aussteht. Die App benutzt die Begriffe von Git (Commit, Push, Pull, Branch, Diff), erklärt sie kurz und lässt dich jederzeit im selben Ordner auch direkt mit Git arbeiten. Nichts ist eingeschlossen.

## Funktionen

- **Notizen als Dateien.** Markdown in einem normalen Ordner, lesbar mit jedem Editor.
- **Git-Sicherung.** Bei GitHub anmelden (oder einen Token einfügen), Namen für das Repository wählen, fertig. Ohne Konto funktioniert alles lokal.
- **Automatische Commits.** Im Modus „Automatisch“ committet, pullt (Merge, nie Rebase) und pusht Staged im Hintergrund; im Modus „Manuell“ sammeln sich Änderungen in einer Übersicht.
- **Branches, Verlauf und Diff.** Zustand pro Notiz, Verlauf, Vergleich von Versionen, Konfliktbehandlung ohne Textverlust.
- **Editor mit Blöcken.** Ein durchgehender Text mit echten Blöcken:
  - **Tabellen** als Raster mit Formeln wie in einer Tabellenkalkulation (`=SUMME(B2:B9)`), Ausrichtung pro Spalte, A1-Beschriftung auf Wunsch.
  - **Formeln** in LaTeX (`$$ … $$`, `\begin{equation}`, `align`, `\[ … \]`): Brüche, Wurzeln, Matrizen, `cases`, Akzente, Pfeile, `\mathbb`.
  - **Code** mit Syntaxfarben, Sprach-Icons, Zeilennummern, Tabbreite, Einrückungslinien und passenden Klammern.
  - Eine Werkzeugleiste mit den Werkzeugen des Blocks; `/` und „+“ fügen Blöcke ein.
  - Gliederung, Suche in allen Notizen, Tabs und zwei Seiten nebeneinander (Tab an eine Kante ziehen).
- **Links und Icons.** `[[Notiz]]`-Links mit Rückverweisen; `:` vervollständigt Phosphor-Icons und Emoji.
- **Eigenschaften.** Eigene Eigenschaften (Raum, Lehrkraft …) mit Icons für Notizen und Ordner, von Ordnern geerbt.
- **Themes.** Als Dateien importieren und exportieren; Night Owl, Catppuccin, Dracula und Nord sind dabei.
- **Textfarben.** Farbe und Hintergrund für markierten Text, gespeichert als schlichtes HTML im Markdown: `<span style="color:#RRGGBB">Text</span>`.
- **Befehlspalette.** Jede Aktion ist auffindbar (`Strg K`).
- **Tastatur zuerst.** Alles ohne Maus erreichbar; Kontextmenü an jedem Objekt.
- **Papierkorb.** Gelöschte Notizen lassen sich wiederherstellen; ungesicherte Tabs werden beim Schließen aufbewahrt.
- **Dokumente.** PDF-Dateien liegen neben den Notizen im Baum und öffnen mit Zoom.

## Installation

Windows 10 oder 11 (x64). Staged benutzt das installierte `git` (2.25 oder neuer); installiere zuerst [Git für Windows](https://git-scm.com/download/win).

1. Unter [Releases](https://github.com/Vinc0739/staged/releases/latest) `Staged-<version>-windows-x86_64-setup.exe` herunterladen.
2. Installieren. Administratorrechte sind nicht nötig.
3. Die Builds sind noch nicht signiert. Windows SmartScreen warnt deshalb beim ersten Start; weiter über „Weitere Informationen“ > „Trotzdem ausführen“.

Ohne Installation: das Zip derselben Release entpacken und `staged.exe` starten.

**Updates.** Staged sieht einmal am Tag nach, ob es eine neue Version gibt, und weist darauf hin (abschaltbar unter Einstellungen > Allgemein > „Nach Updates suchen“). Die neue Version einfach über die alte installieren: Notizen, Einstellungen und Git-Anmeldung bleiben erhalten.

## Erste Schritte

1. Staged starten und den Notizordner wählen (Einstellung `files.root`, überschreibbar mit `STAGED_NOTES_DIR`). Vorhandene Markdown-Ordner funktionieren unverändert.
2. `Strg K` öffnet die Befehlspalette, `Strg /` zeigt alle Tastenkürzel.
3. Notiz anlegen und schreiben.
4. Optional Git verbinden (nächster Abschnitt). Die App bleibt auch ohne Netz voll nutzbar.

## Git verbinden

Menü **Git > Mit GitHub oder GitLab verbinden…** (auch in der Palette). Zwei Wege:

1. **Im Browser.** Anmeldung über die GitHub App „Staged“. Sie bekommt nur Zugriff auf die Repositories, die du bei der Installation auswählst.
2. **Token einfügen.** GitHub: ein Token mit Zugriff auf das Notiz-Repository.

Tokens liegen nur im Schlüsselbund des Betriebssystems, nie in Einstellungsdateien, Remote-URLs oder Prozessargumenten. Staged führt nie `reset --hard`, `clean` oder einen Force-Push aus.

## Datenschutz

Keine Telemetrie, keine Analyse, kein eigenes Konto. Netzwerkverkehr entsteht nur durch Git mit deinem eigenen Anbieter, durch die Anmeldung und durch den Update-Check (eine Anfrage am Tag an `api.github.com`, abschaltbar). Notizen verlassen den Rechner nur über dein eigenes Git-Remote.

## Selbst bauen

Voraussetzungen: [rustup](https://rustup.rs) (die Toolchain aus `rust-toolchain.toml` installiert sich selbst), Git und die Systembibliotheken von GPUI.

```sh
git clone https://github.com/Vinc0739/staged.git
cd staged
cargo run --release
```

- **Windows:** Visual Studio Build Tools (MSVC, Windows SDK) und CMake.
- **macOS:** Xcode Command Line Tools (`xcode-select --install`) und die Metal-Toolchain von Xcode.
- **Linux (Debian/Ubuntu):**

```sh
sudo apt-get install -y gcc g++ clang cmake pkg-config libasound2-dev libfontconfig-dev \
  libwayland-dev libxkbcommon-x11-dev libxkbcommon-dev libssl-dev libzstd-dev libvulkan-dev \
  libx11-xcb-dev libxcb1-dev libxcb-xkb-dev libdrm-dev libgbm-dev libglib2.0-dev libgit2-dev
```

Unter macOS und Linux lässt sich Staged bauen, ist dort aber noch nicht getestet.

## Einstellungen und Tastenkürzel

Einstellungen liegen in der App (`Strg ,`) und in `.staged/settings.toml` im Notizordner. Alle Kürzel lassen sich ändern; die Standards:

| Aktion | Taste |
| --- | --- |
| Befehlspalette | `Strg K` |
| Alle Tastenkürzel | `Strg /` |
| Seitenleiste / Editor / nächster Bereich | `Strg 0` / `Strg 1` / `F6` |
| Tab schließen / wieder öffnen | `Strg W` / `Strg Umschalt T` |
| In allen Notizen suchen | `Strg Umschalt F` |
| Verlauf zeigen | `Strg Umschalt H` |

## Mitmachen

Fehlerberichte, Ideen und Pull Requests sind willkommen. Wie das abläuft, steht in [CONTRIBUTING.md](CONTRIBUTING.md). Sicherheitslücken bitte nicht öffentlich melden, sondern wie in [SECURITY.md](.github/SECURITY.md) beschrieben.

## Lizenz

[Apache License 2.0](LICENSE). Beiträge stehen unter derselben Lizenz.

### Danksagung

Mitgelieferte Schriften, alle unter der SIL Open Font License 1.1 (Texte in `assets/fonts` und in der App unter Über Staged > Lizenzen):

- [Geist Sans, Geist Mono und Geist Pixel](https://github.com/vercel/geist-font): Copyright (c) 2023 Vercel, in Zusammenarbeit mit basement.studio
- [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono): Copyright (c) JetBrains s.r.o.

Icons: [Phosphor Icons](https://phosphoricons.com) (MIT).
