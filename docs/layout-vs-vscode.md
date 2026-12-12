# Layout von Staged im Vergleich zu VS Code

Stand 2026-12-12. Grundlage sind der Code, die Tastenbelegung (`src/action_table.rs`) und die Maße im Quelltext. **Nicht** Grundlage: ein Blick auf die laufende App, denn sie lässt sich in dieser Umgebung nicht sichtbar starten. Aussagen zu Aussehen und Gefühl sind deshalb Vermutungen aus den Maßen und gehören auf einem echten Bildschirm gegengeprüft.

## Was gleich ist (und gut so)

| Bereich | VS Code | Staged |
|---|---|---|
| Titelleiste mit Menüs | eigene Titelleiste | `TITLEBAR_H` 36 px, Menüs Datei, Bearbeiten, Ansicht, Git, Hilfe, Alt-Kürzel, F10 |
| Seitenleiste links | Explorer, 300 px, mit Gliederung darunter | Notizbaum, 272 px (200 bis 480), Gliederung darunter (`OUTLINE_H` 220 px) |
| Tabs | Vorschau-Tab, Anheften, Kontextmenü | dasselbe, dazu „Alle Tabs“ (Alt+0) |
| Statusleiste unten | Branch, Sync, Meldungen, Modus | `STATUS_H` 28 px: Sync, Branch, Konto, Meldungen, Ansicht, Wortzahl |
| Befehlspalette | Strg+Shift+P, F1 | dieselben Kürzel (zusätzlich Strg+K) |
| Schnell öffnen, Einstellungen | Strg+P, Strg+, | dieselben |
| Teilen | Strg+\\ | dieselbe Belegung (Splitview) |
| Fokus-Wechsel | Strg+0 Seitenleiste, Strg+1 Editor, F6 | dieselben |
| Schließen, Wiederöffnen | Strg+W, Strg+Shift+T | dieselben |
| Zen-Modus, Vollbild | Strg+K Z, F11 | Shift+F11, F11 |

## Was anders ist und Nutzer überraschen kann

1. **Kein Aktivitätsbalken.** Es gibt keine Icon-Leiste links, nur den Baum. Für eine Notiz-App üblich (Obsidian, Notion). Suche, Git und Gliederung sind über Kürzel, Menüs und die Statusleiste erreichbar, aber nicht sichtbar „angepinnt“.
2. **Seitenleiste ein/aus ist Strg+Shift+B**, in VS Code Strg+B. Strg+B ist hier „Fett“, die Abweichung ist richtig. Sie sollte im Menü Ansicht mit dem Kürzel stehen (Menüeinträge kommen aus der Aktionstabelle, also ist das so).
3. **Text zentriert in 720 px Breite** (`appearance.page_width`, 480 bis 1200). Das ist Notion- und Obsidian-Verhalten, in VS Code füllt der Text die Breite. Gut zum Lesen, ungewohnt bei Tabellen und breitem Code. Einstellbar.
4. **Notizkopf über dem Text** (Icon und Titel). VS Code hat nur Tab und Breadcrumb. Der Titel ist bearbeitbar, das ist neu für VS-Code-Nutzer.
5. **Drei Ansichten statt Vorschau-Fenster:** Vorschau, Markdown, Render, jetzt als Umschalter in der Statusleiste (Strg+Alt+V). VS Code öffnet die Vorschau in einem zweiten Fenster. Render blendet die Syntaxzeichen überall aus, auch in der Cursorzeile. Zum Ändern der Zeichen in die Markdown-Ansicht wechseln.
6. **Tabellen** erscheinen als Gitter, solange der Cursor nicht darin steht. Klick oder Pfeiltaste hinein zeigt den Quelltext. Das ist der übliche Kompromiss (Typora).
7. **Strg+K öffnet die Befehlspalette.** In VS Code ist Strg+K der Anfang vieler Tastenfolgen. Wer Strg+K Z erwartet, bekommt die Palette.
8. **Strg+Shift+S ist „Jetzt abgleichen“.** In VS Code ist es „Speichern unter“. Strg+S speichert alle Notizen. Wer „Speichern unter“ erwartet, löst stattdessen einen Git-Abgleich aus.
9. **Git ist die Sicherung, nicht ein Quellcode-Panel.** Es gibt keine Quellcode-Ansicht links, dafür Branch und Sync unten und ein Änderungs-Panel rechts (an/aus). Für Nutzer ohne Git-Wissen richtig, für VS-Code-Nutzer anders benannt.

## Was besser gehen kann (nach Aufwand und Nutzen)

| Vorschlag | Nutzen | Aufwand | Stand |
|---|---|---|---|
| Seitenleisten-Griff: Doppelklick setzt Breite zurück, Hover-Akzent, Tooltip | Üblich in VS Code (Sash), und das Git-Panel kann es schon | klein | **umgesetzt** |
| Ansicht-Umschalter direkt sichtbar statt nur Zyklus | alle drei Modi auf einen Blick | klein | **umgesetzt** |
| Mehrere Teilungen, Tab-Leiste je Seite, Layout speichern | Splitview ist sonst eine Notlösung | mittel | offen |
| Aktivitätsbalken oder Seitenleisten-Reiter (Notizen, Suche, Änderungen) | Funktionen werden sichtbar, besonders für Neue | mittel | offen, Entscheidung für Vinc |
| Gliederung in eigenem Abschnitt mit ziehbarer Höhe statt fester 220 px | VS Code erlaubt das Ziehen zwischen Abschnitten | mittel | offen |
| Breadcrumb über dem Text (Ordner, Notiz, Überschrift) | Orientierung; `CopyBreadcrumb` gibt es schon | klein | offen |
| Zeile/Spalte oder Zeichenzahl in der Statusleiste, Klick öffnet „Gehe zu Zeile“ | bei langen Notizen praktisch | klein | offen |
| Willkommens-/Startseite mit zuletzt geöffneten Notizen | gibt es (`OpenStart`), nicht geprüft | – | – |
| Tab-Leiste: Überlauf-Menü am rechten Rand | bei vielen Tabs | klein | `Alle Tabs` per Alt+0 vorhanden |

## Bewährte Muster, die schon stimmen

- Kontextmenüs mit Tastenkürzel und Shift+F10.
- Fokusring und Tab-Reihenfolge, F6 zwischen Bereichen, F10 für die Menüleiste.
- Einstellungen mit Suche, Reitern, Import und Export.
- Tooltips mit Tastenkürzel, „Weniger Bewegung“ (Animationen aus).
- Zwei Zoom-Stufen: Editor (Strg+=) und Oberfläche (Strg+Alt+Bild).

## Nicht übernommen, weil kein Platz in einer Notiz-App

Minimap, Terminal, Debug-Leiste, Extensions-Ansicht, Problems-Panel.

## Unklar oder zu klären mit Vinc

- Aktivitätsbalken ja oder nein (ändert das Gefühl der ganzen App).
- Ob Strg+K als Palette bleibt (Konflikt mit VS-Code-Gewohnheit).
- README und Roadmap nennen LaTeX-Formeln; im Code gibt es keine. Entweder bauen oder aus den Texten streichen.
