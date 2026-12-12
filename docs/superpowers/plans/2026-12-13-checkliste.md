# Checkliste: alles, was noch fehlt (Stand 2026-12-13)

Von oben nach unten abarbeiten. `[ ]` offen, `[x]` fertig. Nichts davon wurde bisher im echten Fenster angesehen; Punkte mit **(Fenster)** brauchen Vincs Blick unter Windows 11 (`cargo run`).

## 0. Zuerst (Wünsche vom 2026-12-13)
- [ ] Formel markieren: Markierung liegt auf der gesetzten Formel
- [ ] Einrückungslinien nur im Code-Block mit dem Cursor
- [ ] Formel ausrichten (Links, Mitte, Rechts) in der Werkzeugleiste, Speicherform `$$ left`
- [ ] Seitenbreite je Notiz: fest oder voll, Schalter in der Statusleiste
- [ ] Notizen verlinken: Befehl, Werkzeugleiste, klickbarer Link mit eigenem Stil
- [ ] Inline-Icons und Emojis: `:`-Autocomplete (Phosphor mit deutscher Suche, Emojis)
- [ ] Panels: ganze Kopfzeile als Griff, Größe änderbar (Rand und Ecke)
- [ ] Icon-Auswahl: Platzhalter des Suchfelds läuft nicht mehr über den Knopf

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
