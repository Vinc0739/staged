Dieses System beschreibt eine native Notizen-App für den Desktop, gebaut mit gpui. Sie sieht ruhig aus wie GitHub oder Zed: flache Flächen, feine Linien, ein einziger blauer Akzent, überall rechtwinklige Ecken. Jede Regel hier gilt zuerst für die gpui-App; die HTML-Vorschauen zeigen nur, wie sie aussieht.

## Grundsätze

- Die Oberfläche tritt zurück. Inhalt ist `fg-default` auf `bg-canvas`, alles andere ist `fg-muted`.
- Struktur entsteht durch 1-px-Linien in `border-default` und durch Flächenwechsel (`bg-sidebar` gegen `bg-canvas`), nie durch Schatten. Nur Menüs, Picker und Dialoge tragen `shadow-popover`.
- Es gibt nirgends einen Border-Radius. Jede Ecke ist rechtwinklig: Zeilen, Buttons, Felder, Tags, Schalter, Menüs, Dialoge, Statusmarken. Die einzige runde Form ist der Kreis eines Nodes im Baum, und er ist ein gezeichneter SVG-Kreis, keine gerundete Box. Das Token `radius-none` ist 0 und der einzige Radius.
- Es gibt genau einen Akzent: `accent`. Er markiert die geöffnete Notiz, Auswahlzustände und Links. Kein zweiter Markenfarbton.
- Zustände aus Git (`git-modified`, `git-added`, `git-deleted`) sind Signalfarben. Sie tragen immer einen Buchstaben (M, A, D) oder ein Wort, nie nur einen farbigen Punkt, und `git-added` und `git-deleted` dürfen nie nur durch Rot gegen Grün unterschieden werden.
- Alle Übergänge dauern höchstens 100 ms und haben keine Bewegung außer Aufklappen. Bei aktivierter Systemeinstellung „Bewegung reduzieren“ entfallen sie ganz.

## Der Baum

Der Inhalt ist ein Baum unter einem Root (zum Beispiel „Studium“). Es gibt zwei Arten von Einträgen, und sie sehen verschieden aus:

- **Node** ist eine Notiz, also ein Blatt. Vor dem Titel steht ein SVG-Kreis (`node-d`, Rand `border-strong`). Die geöffnete Notiz hat einen gefüllten Kreis in `accent`. Ein Node hat Inhalt und keine Kinder.
- **Tree** ist ein Ordner. Vor dem Titel steht das Phosphor-Icon `git-branch` in `fg-muted`, am Zeilenende ein Pfeil (`caret-down` offen, `caret-right` zu) und bei zugeklappten Trees die Zahl der Nodes darunter in `ui-small`. Ein Tree hat **keinen eigenen Inhalt**, nur Kinder und Eigenschaften.
- Ein Klick auf einen Tree klappt ihn auf oder zu und öffnet nie eine Seite. Seine Eigenschaften erscheinen im Eigenschaften-Panel (`Metadata`).
- Kinder hängen eingerückt an einer Führungslinie: `margin-left: 13px`, `padding-left: 8px`, links 1 px `border-default`. Die Linie ist die einzige Verbindung, es gibt keine Kurven.
- Jeder Eintrag, Node und Tree, kann ein eigenes Icon oder Emoji tragen. Ohne Wahl zeigt ein Node `file-text` und ein Tree `folder-simple`.
- Der Baum liegt auf der Platte als Ordner (Tree) und Markdown-Dateien (Node). Das System legt die Dateiform nicht fest.

## Farbe

- Fläche: `bg-canvas` für Editor und Statusleiste, `bg-sidebar` für Sidebar und Codeblöcke, `bg-overlay` für alles, was darüber schwebt.
- Hover ist `bg-hover`, die geöffnete Zeile `bg-active` mit `fg-default` und Gewicht 500. Auf `bg-active` steht kein `fg-muted`.
- Ränder von Feldern, Checkboxen und Kreisen sind `border-strong`, damit sie 3:1 erreichen. Reine Trennlinien sind `border-default`.
- Der Fokus ist kein blauer Ring: Ein per Tastatur erreichtes Element bekommt einen anderen Hintergrundton (`bg-active`) und, wo ein Rand sinnvoll ist, 1 px `border-strong`. In Menüs und Listen ist die Zeile unter dem Zeiger oder die per Tastatur gewählte Zeile hervorgehoben, sonst keine; verlässt der Zeiger das Menü, verschwindet die Zeigerhervorhebung.
- Primäre Buttons sind `fg-default` als Fläche mit `bg-canvas` als Text. `accent` als Flächenfarbe ist Auswahlzuständen vorbehalten.
- Hell und Dunkel sind gleichwertige Themes. Die App folgt dem System, solange nichts anderes eingestellt ist.

## Schrift

Vier Familien, alle in den Einstellungen änderbar:

- `ui` (Standard Geist Mono) für Sidebar, Menüs, Buttons, Felder.
- `editor` (Standard Geist Mono) für Fließtext und `h3` der Notizen. Eigene Einstellung, damit der Text anders aussehen kann als die Oberfläche.
- `display` (Standard Geist Pixel, Gewicht 700) für Seitentitel, `h1` und `h2`. Setze `display` nie unter 21 px, darunter ist die Pixelschrift schlecht lesbar. `h3` bleibt deshalb in Geist Mono.
- `mono` (Standard Geist Mono, danach JetBrains Mono) für Codeblöcke, Inline-Code, Pfade, Branch-Namen und Tastenkürzel.

Regeln für Schrift:

- Der Text der App ist durchgehend eine Festbreitenschrift. Setze Fließtext in `body`, Seitentitel in `doc-title`, Überschriften in `h1` und `h2` (`display`) und `h3` (`editor`), Oberfläche in `ui`, `ui-strong` und `ui-small`, Code in `code`.
- Die Größen folgen als Richtlinie einer Skala mit Faktor 1,333 über 16 px: 12, 16, 21, 28, 38, 51, 67 px (small, Basis, h5 bis h1). Die App nutzt davon 21, 28 und 38 px für `h2`, `h1` und `doc-title`. Fließtext und Oberfläche sind dichter (15 und 13 px), weil eine Festbreitenschrift sonst zu breit läuft. Weiche von der Skala ab, wenn der Platz es verlangt.
- Lies Schrift nie fest aus dem Code. Jede Textfläche zieht ihre Familie aus der Einstellung (`ui_font_family`, `editor_font_family`, `display_font_family`, `mono_font_family`).
- Die Einstellung nimmt jede installierte Schrift an. Geist Sans, Geist Mono, Geist Pixel (mit den Stilen Square, Grid, Circle, Triangle, Line) und JetBrains Mono werden mit der App ausgeliefert, damit der erste Start ohne Installation gleich aussieht.
- Die Stapel in `tokens.json` enden auf Systemschriften, damit die App nie ohne Text dasteht, wenn eine gewählte Schrift fehlt.
- Eine Größenstufe wirkt nur auf Editor und Oberfläche gemeinsam (Einstellung „Schriftgröße“, 12 bis 18 px für `body`), alle anderen Größen folgen proportional.

## Abstände und Maße

- Das Raster ist 4 px (`space-1` bis `space-12`). Zeilenhöhe `row-h` 28 px, Felder und Buttons `control-h` 30 px.
- Sidebar `sidebar-w` 272 px, Textspalte höchstens `page-w` 720 px und zentriert.
- Alle Ecken sind rechtwinklig (`radius-none`, 0). Das gilt auch für Fokusring, Auswahl und Tooltips.

## Icons

- Alle Icons sind Phosphor, Gewicht Regular, als SVG mit `currentColor`. Größe `icon-sm` (14 px) im Baum, `icon-md` (16 px) in Menüs und Buttons.
- Die benutzten Icons stehen als echte Pfade in `assets/Icons/phosphor-regular.json`. Nimm keine nachgezeichneten Icons.
- Der Icon-Picker bietet das gesamte Phosphor-Set und zusätzlich Emoji. Ein Emoji ersetzt das Icon vollständig und wird in 14 px gesetzt. Emoji sind nur Nutzerwahl, nie Teil der Oberfläche selbst.

## Git

- Ein Root ist ein Git-Repository. Der Branch steht in der Kopfleiste als eckiger Kasten mit `git-branch`.
- Geänderte Nodes tragen am Zeilenende ein 6-px-Quadrat in `git-modified`. Er steht für M, und die Statusleiste nennt die Zahl in Worten („2 nicht committet“).
- Der Commit-Dialog listet jede Datei mit Buchstabe M, A oder D in der Statusfarbe vor dem Pfad. Die Statusfarbe ist nie das einzige Merkmal.
- Es gibt keinen Auto-Commit im System. Ein Commit entsteht nur durch den Button „Commit“.

## Einstellungen

- Einstellungen sind ein Dialog mit Zeilen aus Beschriftung links und Steuerung rechts. Jede Zeile zeigt, falls sinnvoll, eine Vorschau in der gewählten Schrift.
- Bei Schriftwahl zeigt die Liste jeden Namen in der eigenen Schrift. Die Standardwahl steht oben und heißt „Standard“.
- Eine Änderung wirkt sofort und ohne „Übernehmen“. Zurücksetzen steht pro Zeile als Ghost-Button.

## Umsetzung in gpui

- Die Tokens werden zu einem `Theme`-Struct mit je einem Feld pro Farbname und je einem Satz für Hell und Dunkel. Komponenten lesen nur dieses Struct, nie feste Farben.
- Schriftfamilien liegen in den Nutzereinstellungen und überschreiben die Standardwerte des Themes. Die Schrift wird zur Laufzeit gewechselt.
- Bundle die Phosphor-SVGs als Assets und färbe sie mit der Textfarbe der Umgebung.
- Die HTML-Vorschauen sind Referenz für Maße und Zustände, kein Code zum Wiederverwenden.
