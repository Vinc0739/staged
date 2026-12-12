# Checkliste: alles, was noch fehlt (Stand 2026-12-13)

Detailplan für Terminal- und Python-Block: `2026-12-14-python-und-terminal-block.md` (Reihenfolge in Abschnitt 4).

Von oben nach unten abarbeiten. `[ ]` offen, `[x]` fertig. Nichts davon wurde bisher im echten Fenster angesehen; Punkte mit **(Fenster)** brauchen Vincs Blick unter Windows 11 (`cargo run`).

## 0. Zuerst (Wünsche vom 2026-12-13)
- [x] Formel markieren: Markierung liegt auf der gesetzten Formel
- [x] Einrückungslinien nur im Code-Block mit dem Cursor
- [x] Formel ausrichten (Links, Mitte, Rechts) in der Werkzeugleiste, Speicherform `$$ left`
- [x] Seitenbreite je Notiz: fest oder voll, Schalter in der Statusleiste
- [x] Notizen verlinken: Befehl, Werkzeugleiste, klickbarer Link mit eigenem Stil
- [x] Inline-Icons und Emojis: `:`-Autocomplete (Phosphor mit deutscher Suche, Emojis)
- [x] Panels: ganze Kopfzeile als Griff, Größe änderbar (Rand und Ecke)
- [x] Icon-Auswahl: Platzhalter des Suchfelds läuft nicht mehr über den Knopf

## A. Neue Blockart Terminal (Abschnitt 17 im Plan)
- [ ] Spike: ConPTY mit `portable-pty` starten, Ausgabe lesen, in einem Testfenster als Raster zeichnen **(Fenster)**
- [ ] Wahl der Emulation (`vt100` oder `alacritty_terminal`) mit kurzer Begründung festhalten
- [ ] Shell-Liste als Daten (PowerShell, cmd), Erkennung der vorhandenen Programme, Test mit falschem Pfad
- [ ] Speicherform ```` ```terminal <shell> ````; Parser, Zaun-Schalter, Test: fremde Editoren sehen normalen Code
- [ ] Block im Fluss: Kasten, Ausgabefläche, Höhe, Cursor-Regeln wie bei Code (kein Cursor auf Zäunen), Tests
- [ ] Werkzeugleiste: Shell-Dropdown mit Icon, Ausführen, Stopp, Leeren, Arbeitsordner
- [ ] Ausführen nur auf Klick oder Strg+Enter; Rückfrage beim ersten Mal je Notiz; Test: Öffnen startet nie etwas
- [ ] Tastatureingabe an das Terminal bei Fokus, Esc gibt sie zurück; Strg+C beendet den Lauf
- [ ] Einstellungen: Standard-Shell, Arbeitsordner, „Ausgabe speichern“; ANSI-Farben aus dem Theme
- [ ] Spätere Shells: Git Bash, WSL, bash, zsh (gleiche Liste, nur Daten)

## A2. Ausführbarer Python-Block (Abschnitt 19 im Plan)
- [ ] Spike: Python-Prozess starten, stdout und stderr in einem Block darunter anzeigen
- [ ] Interpreter finden (`python`, `py -0`, `.venv`, Conda) und im Dropdown der Blockleiste wählen; Standard in den Einstellungen
- [ ] Ausführen, Stoppen, Zeitlimit; Rückfrage beim ersten Lauf je Notiz; Test: Öffnen führt nie etwas aus
- [ ] Ausgabe unter dem Block, Fehler rot, Laufzeit; „Ausgabe speichern“ aus/an
- [ ] Ruff als Sprachserver: Diagnose im Block (Unterstreichen, Meldung beim Zeiger)
- [ ] basedpyright/Pyright als Pylance-Ersatz (Pylance selbst ist nur für VS Code lizenziert): Typfehler, Hover, Vervollständigung
- [ ] Abbildung der Positionen zwischen Block und Notiz, Test mit mehreren Blöcken
- [ ] Spätere Option: laufende Sitzung, Variablen bleiben zwischen Blöcken

## B0. LaTeX aus Dokumenten
- [x] `\begin{equation}`, `equation*`, `align`, `gather` … und `\[ … \]` als Formelblock; `%`-Kommentare in Formeln werden ignoriert
- [ ] Inline-Formeln `$ … $` im Fließtext setzen (heute nur `$$`-Blöcke)
- [ ] Dokument-Befehle in Notizen: `\newtheorem`, `\begin{satz}`, `\begin{proof}` als Satz- und Beweisblöcke; `\documentclass` und `\usepackage` bewusst ignorieren
- [ ] Formelnummern für `equation` und `align` (Zähler, `\label`/`\ref`)

## B. Blöcke und Editor
- [ ] Echte Tab-Zeichen im Code auf die gewählte Tabbreite ziehen
- [ ] Tabelle: Ausrichtung je Zeile und Zelle (Speicherform festlegen, Markdown kennt nur Spalten)
- [ ] Klammerpaare: Klammern in Zeichenketten und Kommentaren ignorieren
- [ ] Blockleiste frei konfigurierbar (welche Knöpfe, Reihenfolge), nicht nur ein/aus
- [ ] Notion-Blockmenü: Blockart wechseln, Block verschieben (Ziehgriff), Block duplizieren
- [ ] Formelblock: Vorschau-Fehler anzeigen, LaTeX-Befehle weiter ausbauen (`\newcommand` bewusst nicht)
- [ ] Tabellenzellen: Strg+A markiert nur die Zelle

## C. Splitview und Tabs
- [ ] Mehr als zwei Seiten (Baum aus Teilungen), Seiten in beliebige Richtung
- [ ] Eigene Tab-Leiste je Seite wie in VS Code, Tabs zwischen Seiten ziehen
- [ ] Layout der Teilung in der Sitzung speichern und wiederherstellen
- [ ] Schließen einer Seite fragt nach, wenn ungespeicherte Änderungen darin liegen

## D. Aussehen und Themes
- [ ] Theme-Vorschau vor dem Übernehmen; Dropdown zeigt das aktuell geltende Theme (nicht immer „Standard“)
- [ ] Themes mit Namen speichern und aus einem Ordner laden (`themes/*.toml`), im Repo teilbar
- [ ] Kits `Root` einbauen oder dauerhaft beim App-Tooltip bleiben (Entscheidung festhalten)
- [ ] Alle Menüs und Kontextmenüs mit Icons; Prüfliste je Ansicht
- [ ] Übrige Kit-Umstellung: Textfeld, Rollbalken, Auswahllisten, Dialoge
- [ ] Layout mit VS Code vergleichen (`docs/layout-vs-vscode.md` ergänzen)

## E. Eigenschaften, Suche, Dokumente
- [ ] Eigenschaften: Typen (Text, Zahl, Datum, Auswahl), Filter und Sortierung im Baum
- [ ] PDF: Seiten erst beim Scrollen rendern, Text markieren und kopieren, Suche im PDF
- [ ] PowerPoint (.pptx) anzeigen
- [ ] Rechtschreibprüfung

## F. Anmeldung, Sync, Build
- [ ] GitHub-Anmeldung mit Rückleitung in die App (PKCE ohne Client-Secret), Spike zuerst
- [ ] Windows- und macOS-Build mit `gpui-pre` und Kit, CI auf Pull Requests wieder mit Tests (`PR_TESTS`)
- [ ] R2- und sccache-Nutzung messen, 5-GB-Grenze prüfen
- [ ] Remote Control zum Windows-PC einrichten (Ordner `staged` war „nicht verfügbar“)

## G. Prüfen (Fenster)
- [ ] Block-Werkzeugleiste: Lage, Breite, Tooltips, Umschalter im Darkmode
- [ ] Splitview: Titel je Seite, Trennlinie, Tab-Markierung, Schließen
- [ ] Startseite senkrecht und waagerecht mittig, ohne Tab
- [ ] Marken-Icons der Sprachen, Einrückungslinien, Klammerhervorhebung
- [ ] Formelblock mit Rahmen, Matrizen, Akzente
- [ ] Themes: Dropdown, Import und Export, Wechsel Hell/Dunkel
- [ ] Verschiebbare Panels (Griff oben), einheitlicher Rand der Menüs

## H. Später (Roadmap)
- [ ] Mehrere Repositories und weitere Anbieter (GitLab), Merge von Branches
- [ ] Canvas, Vim-Bewegungen
