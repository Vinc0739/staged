# Staged: Plan für die fehlenden Features

Stand 2026-12-12, geprüft gegen den Code (nicht nur die Roadmap). Reihenfolge nach Nutzen für Vinc. Jedes Feature wird in eigenen Commits mit Tests gebaut; nichts davon ist begonnen.

## Befund: Roadmap und Code stimmen nicht überein

`docs/roadmap.md` führt „Tabs, Splitview, Befehlspalette und Volltextsuche“ unter **Fertig**. Der Code sagt etwas anderes: `SplitRight`, `SplitDown`, `FocusNextPane` und `ClosePane` stehen in `src/app.rs` (`NOT_IN_WORKSPACE`) mit dem Grund „Splitview kommt mit Task 15“. `NoteBuffer` (`src/editor/view.rs`) ist für mehrere Ansichten schon vorbereitet. Auch `ImportDocument` ist „mit Task 16“ offen. Die Roadmap muss mit dem ersten Splitview-Commit korrigiert werden.

## 1. Splitview (wichtigste Lücke) — zum Teil umgesetzt: eine Teilung, Fokuswechsel, Schließen; offen: Tab-Leiste je Seite, Layout speichern, Notiz neben Dokument

Ziel: Zwei Seiten nebeneinander oder untereinander, auch Notiz neben Dokument.

- **Modell:** `Workspace` hält einen Baum aus Seiten (`Pane`: Tab-Leiste plus aktive Ansicht). Start: ein Blatt. `SplitRight` und `SplitDown` teilen das aktive Blatt, `ClosePane` entfernt es, `FocusNextPane` wechselt.
- **Puffer:** Beide Seiten dürfen dieselbe Notiz öffnen. `NoteBuffer::open` liefert den gemeinsamen Zustand, nur eine Stelle schreibt die Datei.
- **Layout speichern:** Teilung, Verhältnis und geöffnete Tabs je Seite in den Fenster-Einstellungen (nicht im Repo).
- **Tastatur:** die vier vorhandenen Aktionen, dazu Fokus nach Richtung. Esc und Tab bleiben wie bisher.
- **Tests:** reines Baummodell (Teilen, Schließen, Wiederherstellen), `#[gpui::test]` mit `simulate_keystrokes` für Fokuswechsel, Test, dass zwei Seiten auf derselben Notiz Text teilen.
- **Risiko:** Die Tab-Leiste, die Statusleiste und das Outline-Panel gehen heute von **einer** aktiven Ansicht aus. Das ist die eigentliche Arbeit.

## 2. Ansichtsmodi je Notiz — erledigt (Umschalter in der Statusleiste, Render blendet Syntax überall aus)

Abschließen, bevor Splitview fertig wird, weil jede Seite ihren eigenen Modus braucht. Modus je Ansicht, nicht je Notiz speichern.

## 3. Dokument-Import (`ImportDocument`) — umgesetzt (Strg+Umschalt+I)

Aktion ist angelegt, aber ohne Tastaturweg. Aufgabe: Dateiwahl, Kopie in den Notizordner, Knoten einfügen. Das Kopieren von Text aus PDF unter Windows prüfen (Vinc).

## 4. Rechtsklick-Menüs überall

Quellscan-Test: Jede Ansicht in `src/views/` hat ein Kontextmenü oder steht mit Begründung auf einer Ausnahmeliste. Vorhanden sind Editor und Baum.

## 5. Hotkeys

Einstellungen mit Kürzel-Tabelle, Import/Export und Konfliktanzeige sind „In Arbeit“. Offen: Tests der Keymap-Auflösung bei Konflikten, Zurücksetzen je Zeile (`settings.rs` hat Tests dazu).

## 6. Volle Tastaturbedienung

Durchgang je Ansicht (Tab-Reihenfolge, Esc, Enter) als Test. Nach der Kit-Migration neu bewerten, weil Kit-Bausteine eigene Tab-Stopps mitbringen.

## 7. Tabellen, Formeln, Code, LaTeX — umgesetzt (Block-Darstellung)

Formeln: `+ - * / ^`, Klammern, Zellbezüge, Bereiche, SUMME, MITTELWERT, MIN, MAX, ANZAHL (auch englisch). Offen: WENN, RUNDEN, Zellen im Gitter direkt bearbeiten, Spalten per Maus.
LaTeX: Formelblöcke `$$ … $$` mit Brüchen, Wurzeln, Hoch/Tief, Summen, Integralen, griechischen Buchstaben; offen: Fließtext-Formeln `$…$`, Matrizen. Code-Blöcke zeigen keine Zäune mehr (Sprache als Schild).

## 8. Seitenleiste ein/aus

Prüfen, ob Kürzel, Menü und Palette dieselbe Aktion nutzen; sonst angleichen.

## 9. Roadmap-Punkte „Geplant“

Mehrere Repositories und weitere Anbieter, GitLab-Anmeldung (bleibt ausgegraut mit „kommt später“), anpassbare Werkzeugleiste, Merge von Branches, Canvas, Rechtschreibprüfung, Vim-Bewegungen. Nicht vor 1 bis 6 anfangen.

## 10. Anmeldung und Verbindung

- GitHub-Anmeldung mit Rückleitung in die App (Spike zu PKCE ohne Client-Secret zuerst, siehe Plan Task 12).
- Fehler beim Verbinden eines zweiten Rechners: Meldung von Vinc fehlt noch, Reproduktion als Integrationstest.

## 11. Wünsche und Fehler von Vinc (gesammelt)

**Echte Blöcke (Notion-Art)** — vier Arten: Markdown, Tabelle, Mathe, Code. Darüber und darunter steht normales Markdown.
- Mathe und Code zeigen kein `$$` und keine Zäune, auch nicht beim Bearbeiten. Sie haben eine Titelleiste.
- Code-Titelleiste: Sprache (Auswahlliste), Zeilennummern, Tabulatorbreite, Umbruch, Kopieren. Einstellungen je Block, gespeichert in der Infozeile des Zauns (` ```rust ln tab=4 `), damit die Datei normales Markdown bleibt.
- Mathe-Titelleiste: Hilfe (Befehlsliste), Anzeige-/Inline-Größe, Kopieren des LaTeX-Quelltexts.
- Tabelle: Ausrichtung links, Mitte, rechts nicht nur je Spalte, sondern auch **je Zeile** (und je Zelle). Markdown kennt nur Spaltenausrichtung; Zeilen- und Zellenausrichtung braucht eine Zusatzangabe, z. B. ein Kommentar hinter der Zeile oder ein Präfix in der Zelle (`:--`/`--:`). Entscheidung vor dem Bau.
- Der Cursor überspringt ausgeblendete Zeilen (Zäune, `$$`).

**Tabelle**
- Erledigt: Enter in der letzten Zeile verlässt die Tabelle nach unten (löscht nichts, hängt nichts an); Formelzellen sehen aus wie andere Zellen, nur Fehler leuchten rot; Pfeile im Rechtsklick-Menü (Zeile oben/unten, Spalte links/rechts, Löschen).
- Offen: Schalter für A1-Beschriftung direkt an der Tabelle, Formelfehler mit Hinweis (Tooltip) statt nur `#NAME`.

**Formeln wie in Excel**
- Erledigt: Klick auf eine Zelle, solange der Cursor in einer Formel an einer Bezugsstelle steht (nach `=`, `(`, `,`, Operator), fügt `A2` ein.
- Offen: Ziehen über Zellen macht daraus den Bereich `A2:B4` (Logik steht, Test fehlt), farbige Rahmen um die gewählten Zellen, Pfeiltasten wählen Zellen.

**Werkzeugleiste und Suche**
- Suche (Strg+F) auf Kit-Bausteine umbauen (Eingabe, Umschalter, Knöpfe).
- Anpassbare, kontextabhängige Werkzeugleiste: sie wechselt mit dem Block unter dem Cursor. Code: Sprache, Zeilennummern, Tabulatorbreite, Umbruch, Kopieren. Tabelle: Zeilen-/Spaltenbeschriftung (A1), Ausrichtung, Zeile/Spalte einfügen und löschen. Mathe: Befehlshilfe. Text: Formatieren. Nutzer wählt, welche Einträge sichtbar sind (Einstellung). Erst nach den echten Blöcken (siehe oben), weil sie dieselben Block-Einstellungen nutzt.

**Menüs und Palette**
- Erledigt: F1 zeigt jede Einstellung einmal; Safe Triangle prüft jede Mausbewegung.
- Offen: in allen Kontextmenüs Icons (Editor-Menü hat nun Ausschneiden, Kopieren, Einfügen und die Tabellenbefehle), Fehlerbild der Untermenüs mit Debug-Modus nachprüfen.

**PDF**
- Erledigt: PDFs erscheinen im Baum, öffnen als Tab und werden mit `hayro` (reines Rust, keine DLL) gerendert; umbenennen, verschieben, duplizieren behalten die Endung.
- Offen: Seiten erst beim Scrollen rendern, Zoom, Text auswählen und kopieren (Aktionen `CopyPageText`/`CopyAllText`), Suche im PDF, Verlinken von Seiten, Papierkorb/Importbericht prüfen, PowerPoint.

**Bedienkomfort** (Maßstab: „für den Nutzer sehr angenehm“)
- Jede Aktion hat Menü, Kürzel und Palette; Menüs mit Icons; Hover und Fokus überall sichtbar; Fehlertexte nennen die nächste Handlung; nichts springt beim Laden.

## 12. Plan nach Vincs Anweisungen (Stand 2026-12-12, Reihenfolge)

Legende: ✅ fertig · 🔶 Teil fertig · ⬜ offen. Nichts davon wurde im Fenster gesehen; Vinc prüft mit `cargo run`.

**A. Fundament zuerst (Infrastruktur)**
1. ✅ Debug-Modus, Safe Triangle (jede Mausbewegung im Modell), F1 ohne Doppelte.
2. 🔶 Splitview: ✅ zwei verschiedene Notizen, ✅ ziehbare Trennlinie (Doppelklick: 50/50). ⬜ Tabs ziehen, um links/rechts/oben/unten zu teilen (Ziel-Zonen beim Ziehen, wie VS Code), ⬜ mehr als zwei Seiten (Baum aus Teilungen), ⬜ je Seite eigene Tab-Leiste, ⬜ Layout speichern.
3. ⬜ **Echte Blöcke** (Notion): Markdown, Tabelle, Mathe, Code. Mathe und Code ohne `$$`/Zäune, mit Titelleiste. Die Datei bleibt Markdown; Block-Einstellungen stehen in der Infozeile des Zauns.
4. ⬜ Cursor überspringt ausgeblendete Zeilen (Voraussetzung für 3).

**B. Blöcke und Tabellen**
5. ⬜ Code-Titelleiste: Sprache (Auswahl), Zeilennummern, Tab-Breite, Umbruch, Kopieren; später Syntaxfarben (`gpui-component` hat `highlighter`).
6. ⬜ Mathe-Titelleiste: Hilfe, Quelltext kopieren, Größe.
7. 🔶 Tabelle: ✅ Notion-Tasten, Knöpfe, Ziehen der Breite, Menü mit Pfeil-Icons, Formelzellen wie normale Zellen (Fehler rot), ✅ Enter in der letzten Zeile verlässt die Tabelle, ✅ Klick auf Zelle in Formel fügt Bezug ein. ⬜ Ziehen über Zellen gibt Bereich `A2:B4` (Logik fertig, Test fehlt), ⬜ Ausrichtung je Zeile/Zelle (Speicherform entscheiden), ⬜ Schalter A1-Beschriftung an der Tabelle.

**C. Kontext-Werkzeugleiste und Suche**
8. ⬜ Suche mit Kit-Bausteinen.
9. ⬜ Anpassbare Werkzeugleiste, die zum Block unter dem Cursor passt (Code: Sprache, Zeilen, Tab; Tabelle: A1, Ausrichtung, Zeile/Spalte; Mathe: Hilfe). Nutzer wählt sichtbare Einträge.

**D. Organisation**
10. 🔶 Eigene Eigenschaften (Raum, Lehrer, …) für Notizen und Ordner: ✅ Speicherung (Front-Matter `props:` bzw. `.tree.toml`), ✅ Liste und Bearbeiten über „Eigenschaften“. ⬜ Icon je Eigenschaft (Icon-Auswahl), ⬜ Anzeige als Chips im Notizkopf und am Ordner, ⬜ Typen (Text, Zahl, Datum, Auswahl), ⬜ Filtern und Sortieren nach Eigenschaft in Suche/Baum, ⬜ Vorlagen je Ordner („Kurs“ mit Raum, Lehrer).
11. 🔶 PDF: ✅ Baum, Öffnen, Rendern (`hayro`, ohne DLL). ⬜ Seiten beim Scrollen laden, Zoom, Text kopieren, Suche, Seitenlinks. PowerPoint offen.
12. ✅ „Im Dateimanager anzeigen“ nutzt jetzt Explorer mit Rückstrichen.

**E. Qualität**
13. 🔶 Titel im Notizkopf: Rahmen weg, Cursor so hoch wie der Text (prüfen). ⬜ Tastatur-Rundgang je Ansicht, Menüs mit Icons überall, Kit-Rest (Eingabefelder, Listen, Dialoge).
14. ⬜ Windows- und macOS-Build mit `gpui-pre`, CI auf PR wieder mit Tests (`PR_TESTS`), R2-Cache messen.

**Kit-Bausteine in Gebrauch:** `Button`, `ButtonGroup`, `Switch`, `Tag` (plus Theme). Weitere nutzbare Bausteine im Kit: `Input`, `Select`/`Combobox`, `Checkbox`, `Radio`, `Slider`, `Tab`, `Tree`, `List`, `VirtualList`, `Table`, `Dialog`, `Sheet`, `Popover`, `Menu`, `Tooltip`, `Kbd`, `Breadcrumb`, `Resizable` (Teilungen!), `Dock`, `Highlighter`, `Command` (Palette), `Notification`, `Progress`, `Skeleton`. Eigene bleiben: Menüs mit Safe Triangle, Icon-Auswahl, Farbwähler.

## 13. Frühere Wünsche, gesammelt (Stand 2026-12-12)

Aus allen bisherigen Nachrichten von Vinc, soweit nicht schon in Abschnitt 12. ✅ fertig · 🔶 Teil · ⬜ offen.

**Regeln, die bleiben**
- Zugangsdaten nur als GitHub-Secrets/-Variablen, nie im Repo oder Log; Pushes nur auf `claude/…`; keine PRs ohne Auftrag; UI Deutsch, Code und Commits Englisch; Crates nur von crates.io (keine Git-Links in `Cargo.toml`); R2-Cache höchstens 5 GB.
- Das Kit (`gpui-kit`) bleibt; Icon-Auswahl und Farbwähler werden **nicht** durch das Kit ersetzt, nur verbessert.
- Icons nicht in vielen Farben (✅ neutral außer Hauptaktion).

**Infrastruktur und CI**
- ✅ Runner auf dem Pi (Coolify), Leichtjobs dort; ✅ sccache auf R2 eingerichtet. ⬜ Trefferquote messen. ⬜ `PR_TESTS=true` wieder an, wenn Actions-Minuten zurück sind. ⬜ Windows- und macOS-Build mit `gpui-pre` und Kit prüfen.
- ✅ rtk ist installiert.

**Oberfläche**
- ✅ Ansichts-Umschalter unten in der Statusleiste (Vorschau / Markdown / Render); ✅ Render zeigt nie Markdown-Zeichen.
- ✅ Git-Menü ohne „letzte Commits“.
- ✅ Safe Triangle (jede Mausbewegung ins Modell, 350 ms Ruhe). ⬜ Auf echtem Bildschirm prüfen; Vinc meldet Fehler mit Debug-Modus-Bild.
- ✅ Debug-Modus (Umschalter, Overlay mit Dreiecken und Zeigerlage).
- ✅ F1 zeigt jede Einstellung einmal.
- ⬜ Layout mit VS Code vergleichen (`docs/layout-vs-vscode.md` ergänzen: Splitview, Tab-Ziehen, Statusleiste).
- ⬜ Kontextmenüs in jeder Ansicht mit Icons; Kürzel- und Tastatur-Tests je Ansicht.
- ⬜ Sidebar-Griff: Doppelklick setzt Breite zurück ✅; Seitenleiste ein/aus: Menü, Kürzel, Palette angleichen.

**Editor**
- ✅ Tabellen als Gitter, ✅ Formeln, ✅ LaTeX-Blöcke, ✅ Code-Kasten mit Kopieren.
- ⬜ Syntaxfarben, ⬜ Inline-Formeln `$…$`, ⬜ Matrizen, ⬜ WENN/RUNDEN in Formeln.
- ⬜ Dokument-Knoten: PDF (🔶 Anzeige da), PowerPoint (⬜), Text aus PDF kopieren.

**Anmeldung und Verbindung**
- ⬜ GitHub-Anmeldung mit Rückleitung in die App (PKCE ohne Client-Secret, Spike zuerst).
- ⬜ Fehler beim Verbinden eines zweiten Rechners: Fehlermeldung von Vinc fehlt, dann Integrationstest.
- ⬜ Remote Control zum Windows-PC (Ordner `staged` wurde immer „nicht verfügbar“); bis dahin prüft Vinc lokal mit `cargo run`.

**Später (Roadmap)**
- Mehrere Repositories und weitere Anbieter, GitLab (ausgegraut), anpassbare Werkzeugleiste (⬜ Abschnitt 12 C), Merge von Branches, Canvas, Rechtschreibprüfung, Vim-Bewegungen.

## 14. Zusammenfassung der Anweisungen von Vinc

1. **Arbeitsweise:** Infrastruktur zuerst, dann Styling und Features; alles in einem Zug, melden erst wenn fertig; immer weiterpushen; Antworten auf Deutsch.
2. **Blöcke wie Notion:** vier Arten (Markdown, Tabelle, Mathe, Code), mit normalem Markdown darüber und darunter. Mathe ohne `$$`, Code ohne Zäune. Beide mit Titelleiste: Code (Sprache, Zeilennummern, Tab-Breite …), Mathe (Hilfe, Vorschläge).
3. **Tabelle:** wie Notion bedienen (Pfeile, Enter unten verlässt die Tabelle, Backspace löscht leere Zeile, Knöpfe rechts/unten, Spaltenbreite ziehen, Menü mit Pfeil-Icons); Formelzellen wie normale Zellen, Fehler rot; Zellen in Formeln per Klick und Ziehen wählen wie in Excel; Ausrichtung je Zeile; A1-Beschriftung umschaltbar.
4. **Werkzeugleiste:** anpassbar und abhängig vom Block (Code: Sprache …; Tabelle: Zeilennamen …). Suche mit Kit-Bausteinen.
5. **Splitview:** zwei verschiedene Notizen, verschiebbare Trennlinie, Tabs an den Rand ziehen (links/rechts/oben/unten) wie in VS Code, mehrere Editoren.
6. **Eigenschaften:** eigene Tags und Eigenschaften mit optionalem Icon für Notizen und Ordner (z. B. Kurs: Raum, Lehrer).
7. **Fehler:** „Im Dateimanager anzeigen“, Titel-Bearbeitung im Notizkopf (kein Rahmen, normaler Cursor), Safe Triangle, F1 ohne Doppelte, Hover.
8. **Oberfläche:** Icons nicht bunt; mehr Icons in Menüs; Modus-Umschalter unten; Debug-Modus; Kit bleibt, aber Icon- und Farbwähler bleiben eigen; Layout mit VS Code vergleichen; Bedienung muss für Nutzer angenehm sein.
9. **Weitere Funktionen:** PDF-Anzeige (da), PowerPoint, LaTeX, GitHub-Anmeldung mit Rückleitung, zweiter Rechner, Windows/macOS-Builds.
10. **Regeln:** Zugangsdaten nur als Secrets, keine PRs ohne Auftrag, nur `claude/…`-Branches, Crates von crates.io, UI Deutsch / Code Englisch.

## 15. Stand nach der Umsetzung (2026-12-12)

✅ Syntaxfarben im Code (Wortlisten für Rust, C-Familie, Python, Shell, SQL, JSON), ✅ Code-Titelleiste (Sprache per Liste, Zeilennummern, Kopieren), ✅ Mathe-Titelleiste statt `$$`, ✅ Tabs an den Rand ziehen teilt (Zonen wie VS Code), ✅ ziehbare Trennlinie, ✅ Blockleiste je Block (Tabelle, Code, Formel; Einstellung `editor.block_toolbar`), ✅ Suche mit Icon-Knöpfen, ✅ Tabelle: Bereich ziehen, Spaltenausrichtung, A1-Schalter, ✅ Eigenschaften mit Icon (`Name = Wert @icon`) und Marken unter dem Titel (Ordnerwerte vererbt), ✅ PDF-Zoom (Strg + Mausrad).

Bewusst offen: Tab-Breite im Code, Ausrichtung je Zeile/Zelle (Markdown kennt nur Spalten), mehr als zwei Seiten in der Teilung, Blockleiste frei konfigurierbar (nur ein/aus), PDF-Text kopieren und Suche im PDF, Eigenschaften-Typen und Filter, Windows/macOS-Build, GitHub-Anmeldung.

## 16. Stand nach Runde 3

✅ Startseite nur noch Logo, Start und Zuletzt, senkrecht mittig, kein Tab; ✅ Splitview mit Titel je Seite, 1-px-Trennlinie, Tab-Markierung und Schließen je Seite; ✅ Code- und Formelblöcke nie verschmolzen, Cursor rastet auch zwischen Nachbarblöcken ein; ✅ obere Zeile der Blöcke entfällt (Sprache, Zeilen, Tabbreite, Kopieren in der Werkzeugleiste, Tooltips über den App-Tooltip); ✅ Marken-Icons der Sprachen (Simple Icons, CC0); ✅ Rücktaste löscht eine Tabstufe, Klammerpaare hervorgehoben, Einrückungslinien; ✅ LaTeX: Pfeile, Akzente, Matrizen, Umgebungen, Schriften; ✅ Farben für Code- und Formelhintergrund; ✅ Themes als Dateien (Export, Import) mit Night Owl, Catppuccin, Dracula, Nord; ✅ einheitlicher Rand der Menüs und verschiebbare Panels (Griff am oberen Rand).

Offen: echte Tab-Zeichen auf Tabbreite ziehen, Theme-Vorschau vor dem Übernehmen, Themes mit Syntaxfarben, freie Anordnung der Blockleiste, mehr als zwei Seiten in der Teilung, Kits `Root` für Kit-Tooltips, Ausrichtung je Tabellenzeile.

## 17. Neue Blockart: Terminal (Wunsch von Vinc, 2026-12-13)

**Ziel:** Ein fünfter Block neben Markdown, Tabelle, Mathe und Code: ein Terminal in der Notiz, mit wählbarer Shell. Start nur mit **PowerShell** und **cmd** (Vinc nutzt Windows 11); weitere Shells (Git Bash, WSL, bash, zsh) kommen später über dieselbe Liste.

**Speicherform (Markdown bleibt das Format):** ```` ```terminal powershell ```` mit den Befehlen als Inhalt, Schalter wie bei Code (`ln`, `tab=4` entfallen). Die Ausgabe gehört nicht in die Datei, solange „Ausgabe speichern“ aus ist; ein anderer Editor sieht den Block als gewöhnlichen Code.

**Verhalten**
- Kasten wie ein Code-Block, darunter eine Ausgabefläche. Werkzeugleiste (Kit-Toolbar, Tooltips der App): Shell-Dropdown mit Marken-Icon, Ausführen, Stopp, Leeren, Arbeitsordner, Ausgabe speichern an/aus.
- Ausführen nur auf ausdrücklichen Klick oder Strg+Enter, nie beim Öffnen. Beim ersten Ausführen je Notiz eine Rückfrage (Notizen kommen per Git aus fremder Hand; ein Block darf nie von selbst laufen).
- Arbeitsordner: der Ordner der Notiz; einstellbar. Eine Sitzung lebt, solange die App offen ist; ein Block hat höchstens eine laufende Sitzung.
- Eingabe: bei Fokus auf der Ausgabefläche geht die Tastatur an das Terminal (Pfeile, Strg+C), Esc oder Klick daneben gibt sie zurück.
- Einstellungen: Standard-Shell, Schrift (Editor-Mono), Farben aus den Theme-Token (`syntax_*`, `fg_*`); ANSI-Farben aus dem Theme abgeleitet.

**Technik (Entwurf)**
- PTY: Crate `portable-pty` (crates.io, ConPTY unter Windows 11). Emulation: `vt100` oder `alacritty_terminal` (crates.io, keine Git-Links), Zeichnen im Fluss wie die Tabellenraster (eigene Zeile mit festem Raster).
- Shell-Liste als Daten: Name, Programm, Argumente, Icon (`brands/…` oder Phosphor `terminal-window`); Windows: `powershell.exe -NoLogo`, `cmd.exe`; Prüfung beim Start, welche vorhanden sind.
- **Spike zuerst:** ConPTY starten, Ausgabe lesen, im Fenster als Raster zeichnen; erst danach Block, Werkzeugleiste, Speicherform.

**Risiken:** nur unter Windows prüfbar (Vinc testet lokal mit `cargo run`); Sicherheit (siehe Rückfrage); Emulation von Vollbild-Programmen (vim, less) bewusst später.

Die Aufgaben dazu stehen in der Checkliste `2026-12-13-checkliste.md`.

## 18. Wünsche vom 2026-12-13 (nach Wichtigkeit)

1. **Formel markieren:** Wird ein Formelblock ausgewählt, muss die Formel selbst markiert aussehen (heute liegt die Markierung auf den versteckten Quelltextzeilen darunter).
2. **Einrückungslinien** nur in dem Code-Block zeigen, in dem der Cursor steht.
3. **Formel ausrichten:** Werkzeugleiste des Formelblocks mit Links, Mitte, Rechts. Speicherform: `$$ left` / `$$ right` (Mitte ist der Standard `$$`).
4. **Seitenbreite je Notiz:** Schalter in der Statusleiste (unten): feste Breite oder bis zu den Rändern. Nur diese beiden Stufen, dazu die Einstellung `editor.full_width`.
5. **Notizen verlinken:** Befehl und Werkzeugleistenknopf „Notiz verlinken“ (Auswahl wird `[[Notiz]]`), Links als klickbarer Text mit eigenem Stil (Akzentfarbe, Unterstreichung bei Zeiger); fehlende Ziele anders gefärbt.

6. **Inline-Icons und Emojis mit Autocomplete:** Tippt man `:` und zwei Zeichen (nach Leerzeichen oder am Zeilenanfang), schlägt ein Menü Phosphor-Icons (Suche auch auf Deutsch, Einfügen als `:ph-name:`) und Emojis (Einfügen als Zeichen) vor; nicht in Code, Inline-Code, Tabellenformeln und bei Zeiten wie `12:30`.
7. **Panels verschiebbar und in der Größe änderbar:** Der Griff am oberen Rand (8 px) ist zu unauffällig; stattdessen die ganze Kopfzeile als Griff, dazu Ziehen an Rand und Ecke zum Ändern der Größe, mit Mindest- und Höchstgröße.
8. **Fehler Icon-Auswahl:** Der Platzhalter des Suchfelds ragt ohne Fokus über den Knopf rechts daneben; das Feld muss abschneiden.

## 19. Ausführbarer Python-Block (Wunsch von Vinc, 2026-12-14)

**Ziel:** Ein Code-Block mit Sprache `python` lässt sich in der Notiz ausführen, die Ausgabe erscheint darunter. Erst nur Python.

- **Interpreter wählen:** Dropdown in der Blockleiste und Standard in den Einstellungen. Die Liste sucht `python`, `python3`, `py -0` (Windows-Launcher), `.venv` im Notizordner und Conda-Umgebungen; ein eigener Pfad ist möglich. Gewählt wird je Notiz (Zaun-Schalter `py=…` nur, wenn vom Standard abweichend).
- **Ausführen:** Knopf und Strg+Enter im Block; Stopp-Knopf; nie beim Öffnen und nie von selbst (Rückfrage beim ersten Lauf je Notiz, wie beim Terminal-Block). Ausgabe (stdout, stderr rot) und Laufzeit unter dem Block; Ausgabe wird nicht in die Datei geschrieben, solange „Ausgabe speichern“ aus ist.
- **Technik:** Prozess über `std::process` mit Arbeitsordner = Ordner der Notiz, Code über `-c` oder eine temporäre Datei, Zeitlimit einstellbar, Ausgabe gestreamt. Ein späterer Ausbau auf eine laufende Sitzung (REPL, Variablen bleiben zwischen Blöcken) ist offen.
- **LSP:** Ruff (`ruff server`, Fehler, Hinweise, Formatieren) und Pylance. Pylance ist Microsofts Closed-Source-Erweiterung und nur in VS Code lizenziert; als offene Entsprechung kommt **Pyright** (`pyright-langserver`) oder `basedpyright` in Frage, die denselben Typprüfer nutzen. Vorschlag: Ruff und basedpyright, beide über stdio als Sprachserver.
- **LSP-Anbindung (Entwurf):** Der Block ist ein Ausschnitt einer Markdown-Datei; Server bekommen ein virtuelles Dokument je Block (oder je Notiz die Python-Blöcke hintereinander) mit Zeilenabbildung zurück in die Notiz. Zuerst Diagnose (Unterstreichen, Meldung beim Zeiger), dann Vervollständigung und Hover. Aufgaben: JSON-RPC über stdio, `textDocument/didOpen|didChange`, Abbildung der Positionen, Einstellung für den Pfad der Server, Fehlermeldung wenn nicht installiert.
- **Spike zuerst:** Prozess starten und Ausgabe in einem Block anzeigen (ohne LSP); danach Ruff-Diagnose.

## 20. Stand beim Mergen von PR #12 (2026-12-14)

Alle Wünsche aus den Abschnitten 11 bis 18 sind umgesetzt, soweit dort nicht „offen“ steht: Blöcke (Tabelle, Formel, Code) mit Werkzeugleiste und Tooltips, Splitview mit Titeln und Schließen je Seite, schlanke Startseite ohne Tab, Themes mit Import und Export, Farben für Code und Formeln, Notiz-Links mit eigenem Stil, Autocomplete für Icons und Emojis, verschiebbare und in der Größe änderbare Panels, Seitenbreite fest oder voll, LaTeX-Umgebungen aus Dokumenten.

Vor dem Merge geprüft: `cargo fmt`, `cargo test` (1300+ Tests) und `cargo clippy --all-targets` laufen lokal grün; `serde_json` auf 1.0.157 angehoben (RUSTSEC-2026-0649, 0650, 0659). Nichts davon wurde im Fenster angesehen, nur unter Linux getestet; Windows-Pfade (Notiz-Links und „Verlinkt von“ auf Vincs Rechner) sind offen.

Weiter geht es mit `2026-12-14-python-und-terminal-block.md` und der Checkliste `2026-12-13-checkliste.md`.

## Reihenfolge

2 → 1 → 3 → 4 → 5 → 6 → 7 → 8 → 10 → 9.

## 21. Weitere Debug-Funktionen

Alle hängen am bestehenden Umschalter (Strg+Alt+Umschalt+D), kosten im Aus-Zustand nichts und gelten nur für die Sitzung.

1. **Etikett der Menüzone** wandert nach oben, wenn der Zeiger in der unteren Fensterhälfte ist (verdeckte vorher den untersten Menüeintrag). ✅
2. ✅ **Link-Spur:** bei Klick auf einen Notiz-Link eine Zeile in der Statusleiste: Linktext, aufgelöster Pfad, Pfad im Notizbaum (gefunden ja/nein), Ergebnis von `open_path_as`. Gedacht für den Fehler „Klick öffnet nichts“ unter Windows.
3. ✅ **Pfad-Vergleich:** für „Verlinkt von“ die Schlüssel (`path_key`) von Ziel und Index-Einträgen auflisten, damit Pfadformen sichtbar sind.
4. ✅ **Hit-Test-Rahmen:** alle Klickflächen (Tabs, Griffe, Blockleisten, Panels) als farbige Umrisse mit Namen; zeigt verdeckte und überlappende Flächen.
5. ✅ **Aktionsprotokoll:** die letzten 20 ausgelösten Aktionen samt Tastenkürzel und Fokusziel (Tippfehler im Kürzel, Aktion kommt nicht an).
6. ✅ **Fokus-Anzeige:** Umriss um das fokussierte Element und Name des Fokus-Handles.
7. ✅ **Layout-Messung:** Größe unter dem Zeiger (Breite × Höhe, Abstand zum Rand), nützlich für Panels und Fußleisten.
8. ✅ **Editor-Zustand:** Cursor, Auswahl, Zeilentyp (`FlowLine`: Fence, Math, Tabelle), Block unter dem Cursor und `touches()`-Ergebnis.
9. ✅ **Frame-Zeit:** letzte Renderdauer und Zeilenzahl von `build_flow`; zeigt langsame Notizen.
10. ✅ **Protokoll in Datei:** schaltbar, schreibt die Debug-Zeilen nach `debug.log` im Konfigurationsordner (keine Notizinhalte, keine Zugangsdaten).

Stand: alle zehn umgesetzt, im echten Fenster noch nicht angesehen. Die Werte stehen im Debug-Feld am rechten Rand, dort auch der Dateischalter (`debug.log` neben `settings.toml`). Das Aktionsprotokoll erfasst Kürzel, Menü und Palette, keine Mausklicks auf Knöpfe.
