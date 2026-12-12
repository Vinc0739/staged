# Umsetzungsplan: ausführbarer Python-Block und Terminal-Block

Stand 2026-12-14. Dieser Plan ist so geschrieben, dass er ohne Rückfrage abgearbeitet werden kann. Er ersetzt die kurzen Abschnitte 17 und 19 in `2026-12-12-features-plan.md` (dort bleibt der Wunsch, hier steht die Umsetzung). Aufgaben zum Abhaken: `2026-12-13-checkliste.md`, Gruppen A und A2.

**Regeln (gelten weiter):** UI Deutsch, Code und Commit-Texte Englisch; Zugangsdaten nie ins Repo; nur Crates von crates.io (keine Git-Links in `Cargo.toml`); push nur auf `claude/…`; keine PRs ohne Auftrag; nach jedem Abschnitt `cargo fmt`, `cargo test`, `cargo clippy --all-targets`, dann committen und pushen. Nicht an Quellen ändern, solange im Hintergrund `cargo test` läuft.

**Wichtig vorab:** Nichts von dem, was hier entsteht, wurde je im Fenster gesehen. Jeder Abschnitt endet mit „Vinc prüft“; die Spikes für ConPTY und Pylance-Ersatz brauchen Windows 11.

---

## 0. Ergebnisse, die beide Blöcke teilen

### 0.1 Ausführungsdienst `src/exec/mod.rs` (neu, ohne GPUI)

Ein kleiner, getesteter Baustein, den Python-Block und später andere Blöcke nutzen.

```rust
pub struct RunSpec { pub program: PathBuf, pub args: Vec<String>, pub cwd: PathBuf,
                     pub stdin: Option<String>, pub timeout: Option<Duration>, pub env: Vec<(String,String)> }
pub enum RunEvent { Out(String), Err(String), Exit { code: Option<i32>, took: Duration, timed_out: bool } }
pub struct RunHandle { rx: Receiver<RunEvent>, kill: Arc<AtomicBool>, /* child in Thread */ }
impl RunHandle { pub fn spawn(spec: RunSpec) -> io::Result<RunHandle>; pub fn poll(&self) -> Vec<RunEvent>; pub fn stop(&self); }
```

- Umsetzung mit `std::process::Command`, je ein Thread für stdout und stderr (zeilenweise lesen, `Out`/`Err` senden), ein dritter wartet auf das Ende (Zeitlimit per `try_wait`-Schleife, bei Limit `kill`). Kein neues Crate nötig; kein tokio im Projekt, deshalb Kanal + Polling.
- Unter Windows `CREATE_NO_WINDOW` (`CommandExt::creation_flags(0x08000000)`), sonst blitzt ein Konsolenfenster auf.
- Ausgabe wird nach 200 000 Zeichen abgeschnitten (`… gekürzt`), damit ein Endlosdruck den Editor nicht frisst.
- **Tests** (laufen in CI und hier, `python3` ist vorhanden; sonst `#[ignore]`-frei mit `which`-Prüfung überspringen): Ausgabe in Reihenfolge, stderr getrennt, Exit-Code, Zeitlimit (`python -c "import time; time.sleep(5)"` mit 200 ms Limit), `stop()`, nicht vorhandenes Programm gibt `Err`, große Ausgabe wird gekürzt.

### 0.2 Zustimmung `src/exec/trust.rs`

Notizen kommen per Git aus fremder Hand. Ein Block darf nie von selbst laufen.

- Einstellung `exec.trusted_notes` (Liste relativer Notizpfade, `DeviceOnly`, wird nie exportiert oder per Git geteilt). Die Zustimmung gilt je Notiz einmalig und ist in den Einstellungen widerrufbar („Vertraute Notizen“, Liste mit Entfernen). Wird eine vertraute Notiz von außen verändert (Pull), bleibt die Zustimmung; der Dialogtext warnt davor.
- Rückfrage mit dem gemeinsamen `ConfirmDialog` (`src/ui/confirm.rs`): „Dieser Block führt Code auf deinem Rechner aus. Notizen aus Git können fremden Code enthalten. Nur ausführen, wenn du den Inhalt kennst.“ Knöpfe „Ausführen“ / „Immer für diese Notiz“ / „Abbrechen“.
- **Test:** Ohne Zustimmung startet `run_block` nie einen Prozess (Zähler im Test-Runner = 0); Öffnen einer Notiz mit Python-Block startet nie etwas.

### 0.3 Ausgabe unter dem Block (Anzeige im Fluss)

Vorbild: die Formelvorschau (`MathRow` mit `below: true` hängt an einer Zeile und vergrößert deren `height`). Gleiches Muster:

- `FlowLine` bekommt `output: Option<OutputRow>`; `OutputRow { lines: Vec<ShapedLine>, colors, area_h }`.
- Die Ausgabe hängt an der **schließenden Zaunzeile** des Blocks (in `build_flow`, dort wo die versteckte Zaunzeile mit `CODE_TAIL + CODE_MARGIN` Höhe entsteht): `height = CODE_TAIL + area_h + CODE_MARGIN`. `bottom_margin()`/`top_margin()` vergleichen Höhen exakt; dafür eine Hilfsfunktion `tail_height(line)` einführen, statt die Vergleiche zu streuen.
- Gezeichnet im Code-Zweig von `FlowElement::paint` (neben `paint_line_numbers`), im Kasten, Trennlinie `border_default`, Schrift `style.mono` klein, stderr in `theme.danger`, Kopfzeile „Ausgabe · 0,42 s · Exit 0“ in `fg_muted`.
- Zustand lebt im `EditorView`: `runs: HashMap<BlockKey, RunState>` mit `BlockKey = (Sprache, laufende Nummer des Blocks in der Notiz)`; bei Bearbeitung des Blocks wird die Ausgabe nicht gelöscht, aber als „veraltet“ gedimmt (Revision merken). Beim Schließen der Notiz verschwindet sie (nie in die Datei, solange „Ausgabe speichern“ aus ist).
- **Tests:** Höhe der Zaunzeile wächst um `area_h`; Kasten umschließt die Ausgabe (`block_bottom` stimmt); Klick in die Ausgabe setzt den Cursor ans Blockende; zwei aufeinanderfolgende Blöcke bleiben getrennt (Regel `opens`).

### 0.4 Blockleiste erweitern (vorhandenes Muster)

Datei `src/editor/view.rs`: `BlockKind` (Zeile ~2888), `block_kind()`, `block_bar_element()`. Neu: `BlockKind::Python` (Code-Block mit Sprache `python`/`py`) statt `Code` für diese Sprache, mit Gruppen: **Ausführen** (▶/■ Wechsel je nach Lauf, Tooltip „Ausführen (Strg+Enter)“), **Interpreter** (Dropdown mit Symbol, Name, Pfeil – gleiche Bauart wie das Sprach-Dropdown), danach die bestehenden Code-Knöpfe. Tooltips mit `ui::controls::tipped` (Kit-Tooltips zeigen sich nicht, siehe Plan 16).

Neue Aktionen (Muster: `CodeTabWidth`): `RunBlock`, `StopBlock`, `ChooseInterpreter`. Jeweils eintragen in `src/actions.rs` (zwei Stellen), `src/action_table.rs` (Kürzel; Label ≤ 28 Zeichen), `src/views/titlebar.rs` (Menü `CODE`), Handler in `EditorView::render`, und in `app.rs` die Testlisten, falls es Workspace-Aktionen sind (Editor-Aktionen brauchen das nicht). Kürzel: `ctrl-enter` im Kontext `Editor` nur wenn der Cursor in einem ausführbaren Block steht, sonst bleibt `ctrl-enter` frei (im Handler `cx.propagate()`).

---

## 1. Ausführbarer Python-Block

### 1.1 Interpreter finden `src/exec/python.rs`

- `pub fn discover(root: &Path) -> Vec<Interpreter>`, `Interpreter { label, path, version: Option<String>, source: Source }` mit `Source::{Venv, Path, Launcher, Conda, Custom}`.
- Suchreihenfolge: `<Notizordner>/.venv/{Scripts/python.exe|bin/python}`, `venv`, `PATH` (`python3`, `python`; Windows zusätzlich `py -0p` parsen, Zeilen `-V:3.12 *  C:\…\python.exe`), `CONDA_PREFIX`, `~/miniconda3/envs/*`. Kein eigenes `which`-Crate nötig (`std::env::split_paths` reicht), `which` 8 ist die Alternative.
- Version über `python --version` (mit 2 s Limit, im Hintergrund gesammelt, Ergebnis zwischengespeichert); **Windows-Falle:** `python.exe` im Store-Alias (`WindowsApps`) öffnet den Microsoft Store – solche Pfade erkennen (`\WindowsApps\python*.exe` mit Größe 0) und überspringen.
- Auswahl: Standard in den Einstellungen `exec.python.path` (Text, `DeviceOnly`, leer = erster Treffer). Je Notiz Abweichung im Zaun: ```` ```python py=venv ```` (Schalter `py=`, Wert Kurzname aus der Liste, nicht der Pfad – Pfade gehören nicht in geteilte Notizen). Parser: Erweiterung von `info_value` auf Textwerte (`info_text`), `language_range` ignoriert Wörter mit `=` bereits.
- **Tests:** `discover` mit gebautem Fake-Ordner (`.venv/bin/python` als Skript), Parsen der `py -0p`-Ausgabe (Text-Fixture), Store-Alias wird übersprungen, `info_text`/Zaunschalter-Roundtrip.

### 1.2 Lauf `RunBlock`

1. Zustimmung prüfen (0.2), sonst Dialog.
2. Code = Inhalt des Blocks (`code_block_at` liefert `body`), geschrieben in eine temporäre Datei `<tmp>/staged-run-<pid>-<n>.py` (nicht `-c`: Tracebacks zeigen dann Zeilen, und mehrzeiliger Code mit Anführungszeichen macht unter Windows keine Probleme). Zeilenversatz: Traceback-Zeilennummern beziehen sich auf den Block; in der Ausgabe `File "<Block>", line N` ersetzen.
3. `RunSpec { program: interpreter, args: ["-u", tmp], cwd: Ordner der Notiz, env: PYTHONIOENCODING=utf-8, PYTHONUTF8=1 }`.
4. `cx.spawn` mit Schleife: alle 50 ms `handle.poll()`, Ereignisse in `RunState` anhängen, `cx.notify()`; Ende bei `Exit`. Temp-Datei danach löschen (auch bei Stopp).
5. Zeitlimit aus `exec.timeout_s` (Int, Standard 60, 0 = keins).
6. Ein Block hat höchstens einen Lauf; erneutes Ausführen beendet den alten.

**Tests (Integration im `EditorView`, mit Fake-Interpreter = `sh`-Skript bzw. echtes `python3` wenn da):** Lauf liefert Ausgabe in `runs`; Stopp setzt Zustand; kein Lauf ohne Zustimmung; Notiz öffnen startet nichts; Zaun-Schalter `py=` wählt anderen Interpreter.

### 1.3 Einstellungen (Kategorie „Ausführen“)

`exec.python.path`, `exec.timeout_s`, `exec.keep_output` („Ausgabe speichern“, Bool, Standard aus), `exec.trusted_notes` (unsichtbar, Verwaltung als Liste), `exec.lsp.enabled` (Bool, Standard aus, bis stabil), `exec.lsp.ruff_path`, `exec.lsp.pyright_path` (leer = suchen). Registry-Einträge in `src/settings/schema.rs` (Muster: `editor.block_toolbar`), Kategorie-Konstante neu (`EXE`), Test `every_category_has_label` anpassen.

### 1.4 „Ausgabe speichern“

Optional: Ausgabe als Folge-Block ```` ```output ```` direkt hinter dem Python-Block in die Datei schreiben (Markdown bleibt gültig; fremde Editoren sehen normalen Code). Beim Neulauf wird derselbe Block ersetzt. Erst nach 1.2 und nur wenn Vinc es will (Schalter aus).

### 1.5 Vinc prüft

Block anlegen, ▶ drücken, Rückfrage erscheint, Ausgabe unten im Kasten, Stopp bei `while True: pass`, Interpreter-Dropdown listet `py -0p`-Einträge, Store-Alias taucht nicht auf.

---

## 2. LSP für Python (Ruff und basedpyright)

**Entscheidung zu Pylance:** Pylance ist Closed Source und nur für Microsoft-Produkte lizenziert; Staged darf es nicht ansprechen. Gleichwertig und offen: **basedpyright** (`basedpyright-langserver --stdio`, Pip/NPM-Paket), Typprüfer wie Pylance. **Ruff** (`ruff server`) für Lint und Formatieren. Beide sind Nutzerseitig zu installieren (`pip install ruff basedpyright`); Staged startet sie nur, wenn gefunden.

### 2.1 Client `src/lsp/` (neu, ohne GPUI)

- `framing.rs`: `Content-Length`-Rahmen lesen und schreiben (Tests mit zerstückelten Puffern, mehreren Nachrichten in einem Lesevorgang, UTF-8).
- `client.rs`: Prozess starten (`RunHandle`-ähnlich, aber mit stdin offen), ein Lese-Thread parst Nachrichten und sendet sie in einen Kanal; `request(method, params) -> id`, `notify(...)`, Antworten über Kanal + Tabelle `id → Callback/Slot`. Ablauf: `initialize` (rootUri = Notizordner, Capabilities minimal: `publishDiagnostics`, `completion`, `hover`), `initialized`, später `shutdown`/`exit`.
- Typen: Crate `lsp-types` 0.97 (crates.io) für `Diagnostic`, `CompletionItem`, `Hover`; Nachrichtenrahmen mit `serde_json` selbst (JSON-RPC ist klein).
- **Tests:** Gegen einen kleinen Fake-Server (Python-Skript im Test, das `initialize` beantwortet und eine Diagnose schickt) – läuft ohne Ruff. Optionaler Test mit echtem `ruff server`, übersprungen wenn nicht installiert.

### 2.2 Abbildung Block ↔ Notiz (der Kniff)

Statt je Block ein eigenes Dokument: **eine virtuelle Datei je Notiz**, in der jede Zeile **außerhalb** von Python-Blöcken durch eine leere Zeile ersetzt ist (Zaunzeilen ebenfalls leer). Dann sind **Zeilen- und Spaltenzahlen identisch zur Notiz**; Diagnosen lassen sich ohne Umrechnung auf die Notiz legen. Funktion `virtual_python(text) -> String` (rein, getestet: gleiche Zeilenzahl, Nicht-Python-Zeilen leer, mehrere Blöcke, unvollständiger Zaun, `py`/`python`-Alias). URI `file:///…/<Notiz>.virtual.py`; `didOpen` beim ersten Mal, danach `didChange` (Vollversion) mit Verzögerung 300 ms wie das Autosave-Muster.

### 2.3 Anzeige

- Diagnosen als Wellenlinie unter dem Text (`UnderlineStyle { wavy: true }`, Farbe `danger`/`git_modified`/`info` nach Schwere) im Code-Zweig von `build_flow` (Spans nach Bereich einmischen, ähnlich `code_tokens`), Meldung als App-Tooltip beim Zeiger (Hover-Logik von Links in `linkui.rs` als Vorbild: `hover_follow`/`link_hover_element`).
- Zähler „2 Fehler, 1 Hinweis“ in der Blockleiste (rechts), Klick springt zur ersten Meldung.
- **Danach** (eigene Stufe): Vervollständigung über das vorhandene `Completion`-Popup (`complete::Kind::Lsp`, Items aus `textDocument/completion`; `Offer.start` aus `textEdit`), Hover, „Formatieren mit Ruff“ (`textDocument/formatting` nur auf den Blockbereich anwenden).

### 2.4 Server-Verwaltung

`LspManager` im Workspace: höchstens je ein Prozess für Ruff und basedpyright, gestartet beim ersten Python-Block in einer geöffneten Notiz, beendet beim Schließen des Fensters; Absturz → Meldung in der Statusleiste („Ruff beendet“) und höchstens zwei Neustarts. Nicht gefunden → einmalige Info mit Installationshinweis, keine Fehlerflut.

### 2.5 Vinc prüft

`import os` ohne Nutzung → Ruff-Warnung (`F401`) unterstrichen; `x: int = "a"` → Typfehler von basedpyright; Meldung beim Zeiger lesbar; Zeilen stimmen auch bei zwei Blöcken und Text dazwischen.

---

## 3. Terminal-Block

Speicherform ```` ```terminal powershell ```` mit den Befehlen als Inhalt (fremde Editoren sehen normalen Code). Shells als Daten: `powershell` (`powershell.exe -NoLogo -NoProfile`), `cmd` (`cmd.exe /Q`), später `pwsh`, `gitbash`, `wsl`, `bash`, `zsh` – dieselbe Liste, nur Daten (`src/exec/shells.rs`: Name, Programm, Argumente, Symbol, Plattform, `available()` über Suche im `PATH`).

### 3.1 Spike (Windows 11, zuerst, Vinc muss „läuft/läuft nicht“ sagen)

Eigene kleine Binärdatei `examples/pty_spike.rs` (kein Teil der App): `portable-pty` 0.9 `native_pty_system().openpty(24×80)`, `powershell.exe` starten, `echo hallo` senden, Ausgabe 2 s lesen, als Text ausgeben. Prüft ConPTY, Zeichenkodierung, Rückgabe der Bytes. Danach `vt100` 0.18 (`Parser::process`, `screen().cell(r,c)`) auf denselben Bytes: Raster ausgeben. Ergebnis (läuft / Fehlermeldung) festhalten, bevor Block-Code entsteht.

### 3.2 Kernbausteine

- `src/exec/pty.rs`: `PtySession { writer, rx, master }` – Start mit Shell, Größe, Arbeitsordner; Lese-Thread schickt Bytes; `resize(rows, cols)`; `write(bytes)`; `kill()`.
- Emulation: `vt100::Parser` im UI-Zustand; Raster → Anzeige. **Entscheidung:** `vt100` (klein, reine Rust, kein GPU-Bezug) statt `alacritty_terminal` (mächtiger, schwerer). Vollbildprogramme (vim, less) sind Nicht-Ziel; Farben (16, 256, RGB), Fett, Unterstreichen, Cursorposition werden gezeichnet.
- Anzeige wie 0.3, aber Raster: feste Zeichenbreite aus `style.mono`, Zellen eines Zeilenstücks mit gleichem Stil zu einem `ShapedLine` zusammenfassen (Leistung); Höhe = `rows × Zeilenhöhe`, wächst bis `terminal.max_rows` (Standard 14), danach Rollen im Block.
- ANSI-Farben aus dem Theme ableiten: Schwarz = `bg`/`fg_disabled`, Rot = `danger`, Grün = `success`, Gelb = `git_modified`, Blau = `accent`, Magenta = `syntax_keyword`, Cyan = `info`, Weiß = `fg_default`; helle Varianten durch Mischen mit `fg_default` (`Theme::mix`).

### 3.3 Verhalten

- Ausführen: ▶ oder `Strg+Enter` sendet die Zeilen des Blocks an die Sitzung (nach Zustimmung 0.2); die Sitzung lebt, solange der Block offen ist, und wird bei Wechsel der Shell oder „Neu starten“ ersetzt.
- Tastatur: Klick in die Ausgabefläche fokussiert das Terminal; dann gehen Tasten (inkl. Pfeile, `Strg+C`) als Bytes an die Sitzung (`KeyDownEvent` → Escape-Folgen; Tabelle klein und getestet). `Esc` oder Klick daneben gibt den Fokus an den Editor zurück.
- Blockleiste: Shell-Dropdown (Symbol, Name, Pfeil), ▶/■, „Leeren“, „Arbeitsordner“, „Neu starten“.
- Einstellungen: `terminal.shell` (Standard: PowerShell unter Windows), `terminal.max_rows`, `terminal.font_size_scale`.

### 3.4 Tests

Pure Teile: Shell-Liste und `available()` (mit Fake-`PATH`), Tastaturtabelle (`Pfeil hoch` → `\x1b[A`), Farbabbildung, Zeilenzusammenfassung. Mit echtem `sh -c`/`cmd /c` in der PTY: nur auf der passenden Plattform (`#[cfg(unix)]` bzw. `#[cfg(windows)]`). Spike-Ergebnis in `docs/` festhalten.

### 3.5 Vinc prüft

PowerShell startet, `dir` zeigt Ausgabe, Farben stimmen, `Strg+C` bricht `ping -t localhost` ab, Wechsel auf cmd funktioniert, Fenstergröße ändern passt das Raster an.

---

## 4. Reihenfolge für morgen

1. **0.1 Ausführungsdienst** mit Tests (eine Stunde, unabhängig von der Oberfläche).
2. **0.2 Zustimmung** und Einstellungen (1.3) – Schema, Dialog, Test „startet nie von selbst“.
3. **0.3 Ausgabe im Fluss** mit festem Beispieltext (ohne Prozess), Tests für Höhe, Kasten, Trennung der Blöcke.
4. **0.4 + 1.2** Python-Block: Blockleiste, Aktionen, Lauf, Stopp. Danach 1.1 Interpreter-Suche, Dropdown, `py=`-Schalter.
5. **Commit, Push, Plan-Haken setzen**, Meldung an Vinc mit „Vinc prüft“-Liste aus 1.5.
6. **2.1/2.2** LSP-Client und virtuelle Datei (rein, mit Fake-Server), dann 2.3 Diagnose-Anzeige.
7. **3.1 Spike** vorbereiten (Datei liegt bereit), Vinc bitten, ihn unter Windows zu starten; erst nach „läuft“ 3.2 bis 3.5.

**Aufwandsschätzung:** 1 bis 4 ein Tag, 6 ein halber Tag, Terminal nach dem Spike ein bis zwei Tage.

## 5. Offene Entscheidungen (mit Vorschlag)

| Frage | Vorschlag |
| --- | --- |
| Sitzung (Variablen bleiben) statt Einmal-Lauf? | Später; erst Einmal-Lauf. REPL über `python -i` in der PTY wäre mit dem Terminal-Block fast geschenkt. |
| Ausgabe in die Datei? | Standard aus; wenn an, als ```` ```output ```` hinter dem Block. |
| Pylance? | Nicht erlaubt; basedpyright statt dessen. |
| Weitere Sprachen ausführbar? | Nach Python: JavaScript (`node`), Shell, SQL (sqlite) – gleiche Bausteine, nur `RunSpec` und Interpreter-Suche ändern sich. |
| Sandbox? | Keine. Schutz allein durch Zustimmung und deutliche Warnung; Zeitlimit und Ausgabegrenze gegen Endlosläufe. |

## 6. Risiken

- **Windows nur indirekt prüfbar.** ConPTY, Store-Alias, `py -0p`, Konsolenfenster-Flag: alles hier ungeprüft; deshalb Spikes und „Vinc prüft“.
- **Sicherheit.** Ein geteiltes Repo kann bösen Code enthalten; die Rückfrage ist die einzige Sperre. Keine automatische Ausführung, auch nicht „beim Öffnen wiederholen“.
- **Fluss-Höhen.** Neue Zeilenhöhen an der Zaunzeile berühren `top_margin`/`bottom_margin` und `block_bottom`; Tests für zwei Blöcke direkt hintereinander ausdrücklich schreiben (der Fehler „Blöcke verschmelzen“ war schon einmal da).
- **LSP-Ausfälle.** Server fehlen oder hängen: nie den Editor blockieren (alles im Hintergrund, Zeitlimit je Anfrage 3 s).
- **Menge.** Wenn die Zeit knapp ist: Reihenfolge einhalten, Abschnitt 2.3 „danach“ (Vervollständigung) und 1.4 streichen, nicht 0.2.
