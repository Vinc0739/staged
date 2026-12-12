# Roadmap

## In Arbeit

- Ausführbarer Python-Block mit Interpreter-Wahl, Ruff und basedpyright
- Terminal-Block mit wählbarer Shell (zuerst PowerShell und cmd)

## Geplant

- Mehrere Repositories und weitere Anbieter
- Frei konfigurierbare Werkzeugleiste (heute je Block fest, nur ein oder aus)
- Zusammenführen (Merge) von Branches
- GitLab-Anmeldung und GitHub-Anmeldung mit Rückleitung in die App
- Canvas für freie Anordnung von Notizen
- LaTeX-Formeln im Fließtext (`$…$`) und Formelnummern
- Mehr als zwei Seiten in der Teilung, eigene Tab-Leiste je Seite
- Eigenschaften mit Typen, Filtern und Sortierung
- Text markieren und suchen im PDF
- Rechtschreibprüfung
- Vim-Bewegungen im Editor

## Fertig

- Notizbaum mit Ordnern, Icons und Farben; eigene Eigenschaften (Raum, Lehrer …) für Notizen und Ordner
- Echte Blöcke: Tabelle (Gitter wie in Notion, Formeln, Ausrichtung), Formel (LaTeX mit Brüchen, Matrizen, `equation`, `align`, Akzenten, Schriften; links, Mitte, rechts) und Code (Syntaxfarben, Zeilennummern, Tabbreite, Einrückungslinien, Klammerpaare, Sprach-Icons)
- Werkzeugleiste je Block mit Tooltips; „+“ unter dem letzten Block wählt die Blockart
- Splitview mit zwei Notizen, ziehbare Trennlinie, Tabs an den Rand ziehen, Titel und Schließen je Seite
- Startseite nur ohne offene Notiz, schlicht und mittig
- Themes als Dateien (Import, Export) mit Night Owl, Catppuccin, Dracula und Nord; eigene Farben für Code, Formeln und Syntax
- Notiz-Links `[[…]]` mit eigenem Stil, Link hinzufügen, `:`-Autocomplete für Icons und Emojis
- Verschiebbare und in der Größe änderbare Panels, einheitliche Menüs
- Seitenbreite fest oder voll (Statusleiste)
- PDF und PowerPoint als Dokument-Nodes, PDF mit Zoom
- Git-Sicherung mit History, Diff und Branches
- Tabs, Befehlspalette und Volltextsuche
- Ansichtsmodi je Notiz: Vorschau, Markdown und Render
- Debug-Modus (Strg+Alt+Umschalt+D): zeigt die Sicherheitszone der Untermenüs
- Papierkorb mit Wiederherstellung

## Bekannte Fehler

- **Notiz-Links `[[…]]` und „Verlinkt von“ unter Windows:** Der Klick auf einen Notiz-Link öffnet die Notiz noch nicht, und „Verlinkt von“ bleibt leer (der Tooltip löst den Link richtig auf). Unter Linux laufen die Tests; der Pfadvergleich ist vermutlich die Ursache, bisher unbestätigt. Wird als Nächstes untersucht.
