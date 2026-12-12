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

## Reihenfolge

2 → 1 → 3 → 4 → 5 → 6 → 7 → 8 → 10 → 9.
