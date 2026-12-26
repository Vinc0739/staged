# Website

Produktseite für Staged, auf Deutsch (`/`) und Englisch (`/en/`). Kein Framework; anime.js liegt bei.

```sh
node website/build.mjs   # baut nach website/dist/
```

- `src/page.html`: der Text, beide Sprachen nebeneinander als `{{Deutsch|English}}`.
- `src/style.css`: Farben wie in `src/theme.rs`.
- `src/themes.json`: Farben der Theme-Auswahl, abgeleitet aus `assets/themes/base16.txt`.
- `src/patterns.js`: die bewegten Hintergründe. `data-pattern` am Abschnitt wählt das Muster, `data-time` an `.clock` die Uhrzeit, die es schreibt.
- `src/vendor/`: anime.js 4.5.0 (MIT), selbst ausgeliefert.
- `src/img/`: Screenshots der echten App mit Beispielnotizen.

## Download

Der Server reicht unter `/release.json` die neueste Release von GitHub durch (zehn Minuten
zwischengespeichert). Die Knöpfe zeigen damit direkt auf den neuesten Installer. Fällt das aus,
führen sie auf die Seite der neuesten Release. Bei einer neuen Release ist nichts zu tun.

## Coolify

Neue Ressource aus diesem Repository, Build Pack **Dockerfile**, Base Directory `/website`, Port `80`.
Optional die Build-Variable `SITE_URL` (z. B. `https://example.com`) setzen, damit Suchmaschinen und
Link-Vorschauen die richtigen Adressen bekommen.
