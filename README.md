<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
  <img src="assets/logo-light.svg" alt="Staged" width="72" height="72">
</picture>

# Staged

**Notes that commit.**

Eine schnelle, tastaturgesteuerte Notiz-App für den Desktop mit eingebauter Git-Synchronisierung.<br>
Geschrieben in Rust mit [GPUI](https://www.gpui.rs).

<img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Rust/rust2.svg" alt="Rust"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Git/git2.svg" alt="Git"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Markdown/markdown2.svg" alt="Markdown"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Apache/apache2.svg" alt="Apache"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/macOS/macos2.svg" alt="macOS"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Linux/linux2.svg" alt="Linux"> <img height="30" src="https://ziadoua.github.io/m3-Markdown-Badges/badges/Windows/windows2.svg" alt="Windows">

[Konzept](#konzept) · [Funktionen](#funktionen) · [Tastatur](#tastatur) · [Bauen](#bauen) · [Roadmap](#roadmap) · [Mitwirken](#mitwirken)

</div>

> [!NOTE]
> Staged befindet sich in früher Entwicklung. Das Design steht, die App ist noch ein Gerüst. Es gibt noch keine Releases.

## Konzept

Notizen sind Text, und Text gehört in die Versionsverwaltung. Staged speichert jede Notiz als Markdown-Datei in einem Git-Repository. Die Oberfläche spricht echte Git-Begriffe: Branch, Commit, History und Diff.

- **Deine Dateien.** Reines Markdown in einem normalen Repository, mit jedem Editor lesbar.
- **Ein durchgehender Text.** Tabellen, Formeln, Code und Listen sind Elemente im Fließtext, kein Block-System.
- **Git ohne Hürden.** Mit GitHub oder GitLab anmelden, Repository-Namen wählen, fertig. Konto und Repository bleiben in den Einstellungen unter deiner Kontrolle, manuelle Änderungen am Repository sind erlaubt.
- **Tastatur zuerst.** Alles ist ohne Maus erreichbar.

## Funktionen

| Bereich | Was Staged kann |
| --- | --- |
| **Editor** | Markdown als Fließtext, Formeln (LaTeX), Python-Codeblöcke, einstellbarer Zeilenabstand |
| **Tabellen** | Excel-ähnlich mit Formeln (`=SUMME(B2:B9)`), Zellbezügen, Auswahl, Füllen und Rückgängig |
| **Knoten** | Seiten, Canvas (Karten frei anordnen), Draw (Diagramme), PDF und PowerPoint als gerenderte Knoten mit kopierbarem Text |
| **Git** | Branches, Commits, History und Diff, Notizstatus, automatisches Synchronisieren oder manueller Modus |
| **Fenster** | Eigene Titelleiste, Splitview, ein-/ausblendbare Seitenleiste |
| **Menüs** | Rechtsklick-Kontextmenü an jedem Objekt |
| **Gestaltung** | Geist Mono, neutral grau, keine Rundungen, helles und dunkles Thema |

## Tastatur

| Aktion | Taste |
| --- | --- |
| Befehlspalette | `Strg K` |
| Hotkey-Übersicht | `Strg /` oder `?` |
| Bereiche wechseln | `Strg 1` `Strg 2` `Strg 3`, `F6` |
| Kontextmenü | Rechtsklick oder `Menü` / `Umschalt F10` |
| Tabellenzelle bearbeiten | `Enter` oder `F2` |
| Änderungen committen | `Strg Umschalt C` |

Die vollständige Liste steht im [Design System](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C) im Kapitel „Tastatur und Hotkeys“.

## Bauen

Es gibt noch keine fertigen Pakete. Du brauchst [Rust](https://rustup.rs) (stable), Git und die [Systemabhängigkeiten von GPUI](https://zed.dev/docs/development).

```sh
git clone https://github.com/Vinc0739/staged.git
cd staged
cargo run --release
```

> [!WARNING]
> GPUI wird direkt aus dem Zed-Repository bezogen und ändert seine API häufig. Bei Build-Fehlern hilft ein Blick auf die aktuelle GPUI-Version. Später wird `gpui` in `Cargo.toml` auf einen festen Commit gelegt.

## Roadmap

- [x] Name, Logo und Design System
- [x] Design: Editor, Tabellen, Kontextmenüs, Hotkeys, Git
- [ ] Fenster mit eigener Titelleiste, Seitenleiste als Baum, Splitview
- [ ] Markdown-Editor mit eingefügten Elementen
- [ ] Tabellen mit Formel-Engine
- [ ] Git: Anmeldung mit GitHub und GitLab, Repository wählen, Branches, Commits, History, Diff
- [ ] PDF- und PowerPoint-Knoten
- [ ] Befehlspalette, Kontextmenüs, Hotkeys
- [ ] Canvas- und Draw-Seiten
- [ ] Erste Releases für macOS, Linux und Windows

## Mitwirken

Beiträge, Ideen und Fehlerberichte sind willkommen.

1. Eröffne zuerst ein Issue, wenn du etwas Größeres vorhast.
2. Forke das Repository und arbeite in einem Branch (`feature/mein-thema`).
3. Halte dich an das [Design System](https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C) und führe vor dem Pull Request `cargo fmt` und `cargo clippy` aus.
4. Beschreibe im Pull Request, was sich ändert und warum.

## Lizenz

[Apache-Lizenz 2.0](LICENSE). Mit deinem Beitrag stimmst du zu, dass er unter dieser Lizenz veröffentlicht wird.
