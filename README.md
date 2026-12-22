<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

Eine schnelle Notiz-App für den Desktop, per Tastatur bedienbar, mit eingebauter Git-Sicherung.<br>
Geschrieben in Rust mit [GPUI](https://www.gpui.rs).

<p align="center">
  <a href="https://www.rust-lang.org"><img height="30" alt="Rust" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Rust/rust3.svg"></a>
  <a href="https://git-scm.com"><img height="30" alt="Git" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Git/git1.svg"></a>
  <a href="https://github.com/Vinc0739/staged/releases/latest"><img height="30" alt="Windows 11" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Windows11/windows111.svg"></a>
  <a href="LICENSE"><img height="30" alt="Apache 2.0" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Apache/apache2.svg"></a>
  <a href="https://github.com/Vinc0739/staged/stargazers"><img height="30" alt="Sterne" src="https://m3-markdown-badges.vercel.app/stars/7/1/Vinc0739/staged"></a>
  <a href="https://github.com/Vinc0739/staged/issues"><img height="30" alt="Issues" src="https://m3-markdown-badges.vercel.app/issues/4/3/Vinc0739/staged"></a>
</p>

[Funktionen](#hauptfunktionen) · [Installation](#installation) · [Erste Schritte](#erste-schritte) · [Source bauen](#source-bauen) · [Roadmap](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

</div>

<img src="docs/images/screenshot.png" alt="Staged mit einer Notiz aus Tabelle, LaTeX-Formel und Codeblock neben dem Notizbaum" width="900">

> [!NOTE]
> Staged befindet sich in der frühen Entwicklung (vor v1.0.0). Releases gibt es vorerst nur für Windows, die Oberfläche ist deutsch. Sichere deinen Notizordner zusätzlich, etwa über das verbundene Git-Repository.

## Worum geht es

Notizen sind Text, und Text gehört in eine Versionsverwaltung. Staged speichert jede Notiz als Markdown-Datei in einem gewöhnlichen Git-Repository und zeigt pro Notiz, was sich geändert hat, was gesichert ist und was noch aussteht. Auch ohne die App hast du die volle Kontrolle über deine Notizen und bist nicht gezwungen, nur Staged zu nutzen.

## Hauptfunktionen

- **Notizen als Dateien.** Markdown in einem normalen Ordner, lesbar mit jedem Editor.
- **Git-Sicherung.** Bei GitHub anmelden (oder einen Token einfügen), Namen für das Repository wählen, fertig. Ohne Konto wird alles nur lokal gespeichert.
- **Automatische Commits.** Im Modus „Automatisch“ committet, pullt und pusht Staged im Hintergrund; im Modus „Manuell“ sammeln sich Änderungen in einer Übersicht.
- **Branches, Verlauf und Diff.** Zustand pro Notiz, Verlauf, Vergleich von Versionen, Konfliktbehandlung ohne Textverlust.
- **Editor mit Blöcken.** Ein durchgehender Text mit:
  - **Tabellen** als Raster mit Formeln (`=SUMME(A2:B9)`), Ausrichtung pro Spalte usw.
  - **Formeln** in LaTeX (`$$ … $$`, `\begin{equation}`, `align`, `\[ … \]`): Brüche, Wurzeln, Matrizen, `cases`, Akzente, Pfeile usw.
  - **Code** mit Syntaxfarben, Sprach-Icons, Zeilennummern, Tabbreite, Einrückungslinien und passenden Klammern.
- **Links und Icons.** `[[Notiz]]`- und `[[../Ordner/]]`-Links mit Rückverweisen und Pfad-Vervollständigung; `:` vervollständigt Phosphor-Icons und Emoji.
- **Eigenschaften.** Text, Zahl, Datum, Auswahl, Mehrfachauswahl und Checkbox, mit Icon und Farbe. Ordner vererben sie an ihre Notizen (je Notiz abschaltbar, über mehrere Ebenen, mit Herkunft); sie stehen aufklappbar unter dem Titel und bedienen sich per Tastatur wie eine Tabelle.
- **Ordnerseiten.** „Eigenschaften“ im Kontextmenü des Ordners (oder `Alt+Enter`) zeigt seine Eigenschaften und eine Beschreibung in Markdown.
- **Suche.** Wörter, `OR`, `-wort`, `"Phrase"`, `path:` und Eigenschaften (`raum:204`, `raum:`, `note<3`).
- **Themes.** Über 370 mitgelieferte (Dracula, Nord, Catppuccin, Solarized, Gruvbox …) mit Suche und Live-Vorschau, getrennt für Hell und Dunkel. Eigene Themes mit Namen anlegen, importieren und exportieren.
- **Textfarben.** Farbe und Hintergrund für markierten Text (`<span style="color:#RRGGBB">Text</span>`).
- **Befehlspalette.** Jede Aktion ist auffindbar (`Strg K / F1`).
- **Tastatur zuerst.** Alles ohne Maus erreichbar; Kontextmenü an jedem Objekt.
- **Papierkorb.** Gelöschte Notizen lassen sich wiederherstellen; ungesicherte Tabs werden beim Schließen aufbewahrt.
- **Dokumente.** PDF-Dateien liegen neben den Notizen im Baum und öffnen mit Zoom.

## Installation

Windows 10 oder 11 (x64). Staged benutzt das installierte `git` (2.25 oder neuer); installiere zuerst [Git für Windows](https://git-scm.com/download/win).

1. Unter [Releases](https://github.com/Vinc0739/staged/releases/latest) `Staged-<version>-windows-x86_64-setup.exe` herunterladen.
2. Installieren. Administratorrechte sind nicht nötig.

> [!WARNING]
> Die Builds sind noch nicht signiert. Windows SmartScreen warnt deshalb beim ersten Start; weiter über „Weitere Informationen“ > „Trotzdem ausführen“.

Ohne Installation: das Zip derselben Release entpacken und `staged.exe` starten.

**Updates.** Staged sieht einmal am Tag nach, ob es eine neue Version gibt, und weist darauf hin (abschaltbar unter Einstellungen > Allgemein > „Nach Updates suchen“). Die neue Version einfach über die alte installieren: Notizen, Einstellungen und Git-Anmeldung bleiben erhalten.

## Erste Schritte

1. Staged starten und den Notizordner wählen (Einstellung `files.root`, überschreibbar mit `STAGED_NOTES_DIR`). Vorhandene Markdown-Ordner funktionieren unverändert.
2. Notiz anlegen und schreiben.
3. Optional Git verbinden (nächster Abschnitt). Die App bleibt auch offline voll nutzbar.

## Git verbinden

Menü **Git > Mit GitHub oder GitLab verbinden…** (auch in der Palette). Zwei Wege:

1. **Im Browser.** Anmeldung über die GitHub App „Staged“. Sie bekommt nur Zugriff auf die Repositories, die du bei der Installation auswählst.
2. **Token einfügen.** Ein Token mit Zugriff auf das Notiz-Repository.

Tokens liegen nur im Schlüsselbund des Betriebssystems, nie in Einstellungsdateien, Remote-URLs oder Prozessargumenten. Staged führt nie `reset --hard`, `clean` oder einen Force-Push aus.

## Datenschutz

Keine Telemetrie, keine Analyse, kein eigenes Konto. Netzwerkverkehr entsteht nur durch Git mit deinem eigenen Anbieter, durch die Anmeldung und durch den Update-Check (eine Anfrage am Tag an `api.github.com`, abschaltbar). Notizen verlassen den Rechner nur über dein eigenes Git-Remote.

## Source bauen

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

## Contributing 

Fehlerberichte, Ideen und Pull Requests sind willkommen. Wie das abläuft, steht in [CONTRIBUTING.md](CONTRIBUTING.md). Sicherheitslücken bitte nicht öffentlich melden, sondern wie in [SECURITY.md](.github/SECURITY.md) beschrieben.

## Lizenzen

[Apache License 2.0](LICENSE). Beiträge stehen unter derselben Lizenz.

Mitgelieferte Schriften, alle unter der SIL Open Font License 1.1 (Texte in `assets/fonts` und in der App unter Über Staged > Lizenzen):

- [Geist Sans, Geist Mono und Geist Pixel](https://github.com/vercel/geist-font): Copyright (c) 2023 Vercel, in Zusammenarbeit mit basement.studio
- [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono): Copyright (c) JetBrains s.r.o.

Icons: [Phosphor Icons](https://phosphoricons.com) (MIT).
Themes: [Base16-Sammlung von Tinted Theming](https://github.com/tinted-theming/schemes) (MIT).
Badges oben: [m3-Markdown-Badges](https://github.com/ziadOUA/m3-Markdown-Badges) von ziadOUA (GPL-3.0), nur verlinkt und nicht mitgeliefert.
