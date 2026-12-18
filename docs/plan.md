# Plan

Was nach 0.1.0 kommt, nach Themen. Welche Punkte in welche Version gehen, wird erst
entschieden, wenn sie fertig sind. Kurzfassung: [roadmap.md](roadmap.md).

Für jede Änderung gilt: Tests gehören dazu, `cargo fmt`, `cargo clippy` und `cargo test`
sind grün, und Änderungen an der Oberfläche wurden in einem echten Fenster ausprobiert.

## Editor

- Formeln im Fließtext (`$…$`).
- Gleichungsnummern für `equation` und `align` mit `\label` und `\ref`.
- `\newtheorem`, Theorem- und Beweisumgebungen als Blöcke.
- Sichtbarer Fehler in der Formelvorschau.
- Echte Tabulatoren im Code folgen der eingestellten Tabbreite.
- Klammerpaare ignorieren Zeichenketten und Kommentare.
- Ausrichtung pro Zeile und Zelle. Zuerst das Speicherformat klären: Markdown kennt nur Spalten.
- `Strg A` in einer Tabellenzelle wählt nur die Zelle.
- Block-Menü: Typ ändern, per Ziehen verschieben, duplizieren.
- Werkzeugleiste mit wählbaren Knöpfen und Reihenfolge.

### Python- und Terminal-Blöcke

Gemeinsame Grundlage, ohne Abhängigkeit zur Oberfläche:

- `src/exec/`: Prozess starten, stdout und stderr getrennt lesen, stoppen, Zeitlimit,
  Ausgabe begrenzen. `std::process` genügt.
- **Zustimmung.** Notizen kommen über Git und können von anderen stammen. Nichts läuft beim
  Öffnen, nur nach ausdrücklichem Klick oder `Strg Enter` und einer Bestätigung. Das Vertrauen
  wird nur auf dem Gerät gespeichert, pro Notiz **und Inhalts-Hash**: geänderter Code fragt erneut.
- Die Ausgabe erscheint unter dem Block und wird nur auf Wunsch in die Datei geschrieben.

Python-Block:

- Interpreter finden (`.venv`, `PATH`, `py -0p`, Conda), den Alias aus dem Windows Store
  überspringen, pro Notiz oder als Standard wählen. Geteilte Notizen enthalten nie Interpreter-Pfade.
- Ausführen, stoppen, Zeitlimit, Laufzeit und Exit-Code.
- Diagnosen von `ruff server`, Typfehler, Hover und Vervollständigung von `basedpyright`
  (Pylance ist nur für Microsoft-Produkte lizenziert). Beide optional, von der Nutzerin installiert.
  Eine virtuelle Datei pro Notiz, Nicht-Python-Zeilen geleert, damit die Zeilennummern stimmen.

Terminal-Block (```` ```terminal powershell ````):

- Mit einem Spike beginnen: ConPTY über `portable-pty`, Emulation über `vt100`.
- Shells als Daten: zuerst PowerShell und cmd, später Git Bash, WSL, bash und zsh.
- Die Tastatur gehört dem Terminal, solange es den Fokus hat; `Esc` gibt sie dem Editor zurück.
- ANSI-Farben kommen aus dem Theme.

## Arbeitsfläche

- Mehr als zwei Seiten, eine Tab-Leiste pro Seite, Tabs zwischen Seiten verschieben.
- Aufteilung speichern und wiederherstellen; vor dem Schließen einer Seite mit ungesichertem
  Text nachfragen.

## Dokumente und Eigenschaften

- PDF: Seiten beim Scrollen rendern, Text markieren und kopieren, Suche.
- PowerPoint-Dateien (`.pptx`) anzeigen; heute lassen sie sich nur importieren.
- Rechtschreibprüfung (die Einstellung `editor.spellcheck` gibt es schon, die Funktion nicht).
- Themes aus einem Ordner `themes/` im Notiz-Repository laden.

## Notiz-Graph

- Notizen als Knoten, `[[Links]]` als Kanten; die Daten liefert der vorhandene Link-Index.
- Klick auf einen Knoten öffnet die Notiz; Filter nach Ordner und Eigenschaften über die Syntax der Suche.
- Ordnerbeschreibungen gehören dazu; dafür muss der Link-Index die `.ordner.md` mitlesen.

## Plattformen und Verteilung

- macOS und Linux: `release.yml` baut beide bereits. Freigegeben werden sie erst, wenn die App
  auf dem jeweiligen System von Hand benutzt wurde; dann die Repo-Variable `RELEASE_ALL_OS`
  auf `true` setzen.
- Signierte Builds. Windows: Authenticode (SignPath Foundation, Certum oder Azure Artifact
  Signing). macOS: Developer ID und Notarisierung. Die Schritte in `release.yml` laufen,
  sobald die Secrets hinterlegt sind.
- Paketmanager: winget (PR an `microsoft/winget-pkgs`), Scoop (eigener Bucket),
  Homebrew-Cask (eigener Tap, braucht Notarisierung).
- In-App-Update, das den Installer selbst herunterlädt, prüft und startet. Setzt Signierung voraus.

## Git und Anmeldung

- GitHub-Anmeldung mit Rückkehr in die App: Redirect auf `127.0.0.1` mit PKCE ist gebaut
  (`src/git/loopback.rs`). GitHub verlangt dabei auch das Client-Secret, es wird beim Bauen
  eingebettet (ADR 0002). Offen: an der echten GitHub App prüfen, ob sie den Redirect mit
  freiem Port annimmt; dann das CI-Secret `STAGED_GITHUB_CLIENT_SECRET` hinterlegen. Ohne
  Secret bleibt der Device Flow, daneben der eingefügte Token.
- GitLab-Anmeldung und mehrere Repositories.
- Branches zusammenführen.

## Oberfläche

### Englische Oberfläche

Kommt nach den anderen Themen, damit neue Texte nur einmal übersetzt werden.

- Alle Texte der Oberfläche aus einer Tabelle pro Sprache, Deutsch und Englisch. Keine neue
  Abhängigkeit, solange die Tabelle reicht (Plural ist der wahrscheinliche Grund dagegen).
- Einstellung `appearance.language`: System (Standard), Englisch, Deutsch.
- Die Befehlspalette findet Aktionen mit Suchwörtern in beiden Sprachen.
- Ein Test schlägt fehl, wenn ein Schlüssel in einer Sprache fehlt.
- Die Roadmap in der App folgt der Sprache.

### Weitere

- Canvas zum freien Anordnen von Notizen.
- Vim-Bewegungen (die Einstellung `keys.vim_motions` gibt es, die Funktion nicht).

## Wie eine Version entsteht

1. Version in `Cargo.toml` erhöhen und `cargo update -p staged` ausführen, damit
   `Cargo.lock` dieselbe Version trägt (beide zusammen committen). `docs/releases/<version>.md`
   schreiben, Roadmap anpassen.
2. Lokal: `cargo fmt --all --check`, `cargo clippy --locked --all-targets -- -D warnings`,
   `cargo test --locked`.
3. Tag `v<version>` auf `main`. `release.yml` prüft, ob Tag und `Cargo.toml` übereinstimmen,
   baut die Pakete und `SHA256SUMS` und legt einen Entwurf der Release an.
4. Den Installer auf einem echten Windows über die vorige Version installieren: Notizen,
   Einstellungen und Git-Anmeldung bleiben erhalten, keine neue Einrichtung.
5. Entwurf veröffentlichen. Ab dann meldet der Update-Check die Version.

Versionierung nach SemVer. Solange `0.x`: Änderungen an Einstellungen oder Dateiformat, die
nicht rückwärtskompatibel sind, erhöhen die mittlere Stelle und stehen in den Release-Notizen.
