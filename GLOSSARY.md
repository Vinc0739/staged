# Staged

Notiz-App für den Desktop: Notizen sind Markdown-Dateien in einem Git-Repository. Dieses Glossar
legt die Begriffe fest, die in Oberfläche, Code-Kommentaren und Dokumentation gelten.

## Notizen

**Notiz**:
Eine Markdown-Datei im Notizordner.
_Vermeiden_: Dokument, Seite, Datei

**Notizordner**:
Der Ordner auf dem Gerät, in dem alle Notizen liegen; meist zugleich ein Git-Repository.
_Vermeiden_: Vault, Workspace, Root

**Dokument**:
Eine Datei im Notizordner, die keine Notiz ist und nur angezeigt wird (PDF, PowerPoint).
_Vermeiden_: Anhang

**Block**:
Ein abgegrenzter Abschnitt einer Notiz mit eigenem Werkzeug: Tabelle, Formel oder Code.
_Vermeiden_: Widget, Zelle

**Kopfzeile**:
Die Leiste über einem Code- oder Formelblock mit Namen und Werkzeugen; sichtbar, solange der Cursor im Block ist.
_Vermeiden_: Titelleiste, Header, Toolbar

**Vorschau**:
Die gesetzte Formel unter dem Quelltext eines Formelblocks, vom Quelltext optisch getrennt.
_Vermeiden_: Preview, Render

**Vorschlag**:
Ein Eintrag der Liste, die beim Tippen erscheint (LaTeX-Befehl, Funktion, Sprache, Icon).
_Vermeiden_: Autovervollständigung, Completion

**Zeilennummern**:
Die Zählung der Quelltextzeilen links in einem Code- oder Formelblock, je Block ein- und ausschaltbar; absolut oder relativ zur aktuellen Zeile.
_Vermeiden_: Zeilenzähler

**Seite**:
Ein Bereich des Fensters, der eine Notiz zeigt; das Fenster lässt sich in Seiten teilen.
_Vermeiden_: Pane, Split, Panel

**Theme**:
Ein benannter Satz Farben für die ganze App, entweder hell oder dunkel.
_Vermeiden_: Farbschema, Skin

**Vorläufiger Tab**:
Ein Tab mit kursivem Titel, den die nächste geöffnete Notiz ersetzt; Bearbeiten oder Speichern macht ihn fest.
_Vermeiden_: Vorschau-Tab, Preview

## Eigenschaften

**Eigenschaft**:
Ein benannter, typisierter Wert an einer Notiz oder einem Ordner.
_Vermeiden_: Attribut, Feld, Tag, Property

**Typ**:
Die Art einer Eigenschaft: Text, Zahl, Datum, Auswahl, Mehrfachauswahl oder Checkbox.
_Vermeiden_: Format

**Vererbung**:
Notizen erhalten die Eigenschaften ihrer Ordner und können den Wert überschreiben; je Notiz
abschaltbar, standardmäßig an.

**Beschreibung**:
Der freie Text eines Ordners.
_Vermeiden_: Ordnernotiz

## Git

**Sicherung**:
Das Festhalten von Änderungen als Commit und, wenn ein Remote verbunden ist, deren Abgleich.
_Vermeiden_: Backup, Speichern

**Abgleich**:
Pull und Push mit dem verbundenen Remote.
_Vermeiden_: Sync, Synchronisation

**Verlauf**:
Die Commits des Repos oder einer einzelnen Notiz.
_Vermeiden_: History

## Einstieg

**Erste Schritte**:
Die Karte auf der Startseite mit den ersten Aufgaben (Ordner, Git, erste Notiz, Befehlspalette); sie hakt sich selbst ab und lässt sich ausblenden.
_Vermeiden_: Onboarding, Walkthrough, Tour

**Git-Einrichtung**:
Der Dialog, in dem man sich anmeldet und ein Repository mit dem Notizordner verbindet.
_Vermeiden_: Onboarding

## Verteilung

**Release**:
Eine veröffentlichte Version mit Installer, Zip und Prüfsummen auf GitHub.
_Vermeiden_: Build, Ausgabe

**Update-Check**:
Die tägliche Abfrage der neuesten Release mit einem Hinweis in der App; lädt nichts herunter.
_Vermeiden_: Auto-Update, Updater

**Nutzerdaten**:
Notizordner, Einstellungen und Git-Anmeldung. Installieren, Aktualisieren und Deinstallieren
lassen sie unverändert.
_Vermeiden_: App-Daten, Profil
