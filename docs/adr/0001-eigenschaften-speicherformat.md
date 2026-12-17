# Eigenschaften: eine Zeile je Wert, Definition am Ordner

Notizen speichern jede Eigenschaft als eigene Zeile im Front-Matter
(`prop: { k = "Raum", v = "204", t = "number" }`), Ordner als `[[props]]` in `.tree.toml`; die
Beschreibung eines Ordners ist die versteckte Notiz `.ordner.md`.

Echte YAML-Schlüssel (`raum: 204`) wären für andere Programme lesbarer, tragen aber weder Typ noch
Icon und Farbe und würden mit fremden Schlüsseln im Front-Matter kollidieren. Eine gemeinsame
`props:`-Zeile (bis 0.1.1) machte jede Änderung zum Konflikt im ganzen Block; sie wird nicht mehr
gelesen und bleibt unverändert in der Datei.

Die Beschreibung als Notiz bringt Editor, Speichern, Suche und Git-Verlauf ohne eigenen Code mit.
