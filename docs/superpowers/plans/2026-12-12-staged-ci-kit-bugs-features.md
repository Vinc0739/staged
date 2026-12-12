# Staged: CI, UI-Kit, Bugs, Features (Plan)

> **Für Ausführende:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (Vorgabe von Vinc: subagent-gesteuert). Schritte nutzen Checkboxen (`- [ ]`). **Nichts umsetzen, bevor Vinc diesen Plan freigibt.** Die Phasen sind in Vincs Reihenfolge nummeriert; jede Phase wird einzeln freigegeben.

**Ziel:** Staged (GPUI-Notiz-App mit Git-Sync) bekommt zuerst eine schnelle, billige CI (sccache auf Cloudflare R2, selbstgehosteter Runner), danach ein einheitliches UI-Kit, dann die offenen Bugs, dann die fehlenden Features.

**Architektur:** Reine Logik bleibt in GPUI-freien Modulen mit Unit-Tests, Views bleiben dünn und werden mit `#[gpui::test]` geprüft (wie im Ursprungsplan). Jeder Bug bekommt zuerst einen Test, der ihn reproduziert. Jede Phase endet mit grüner CI auf allen drei Betriebssystemen.

**Tech Stack:** Rust 1.100.0 (`rust-toolchain.toml`), `gpui` (Zed-Commit `9ad6cc9…`), GitHub Actions, sccache, Cloudflare R2 (S3-API), cargo-nextest, mold / rust-lld.

**Spec:** Handoff vom 2026-12-12 (Vorgaben von Vinc, 2026-12-11), `docs/superpowers/plans/2026-12-05-staged-app.md` (Ursprungsplan, 915 Zeilen), `docs/design/{README.md,tokens.md,tokens.json}`, `guides/staged-github-app-anleitung.md`.

## Ausgangslage (geprüft am 2026-12-12)

- `main` (`5fd33d1`) enthält nur Gerüst, README und Plan. Die App liegt auf **PR #11** (Draft, Branch `claude/project-thread-bsop2s`, Kopf `4c1695d`, 124 Dateien, +24 919 / −2 914). Splitview ist laut Handoff fertig, aber nicht gepusht; ich habe sie auf keinem Remote-Branch gefunden (Branch `claude/project-thread-5cetkm` enthält nur Plan-Texte, `gpui-kit` nur `gpui-kit-showcase/`).
- CI des PR-Kopfs: **nur `test (windows-latest)` ist rot**, alles andere grün (macOS, Linux, fmt, deny, audit). Ursache gefunden: `src/folders.rs:52` prüft den XDG-Pfad mit `Path::new(&v).is_absolute()`. Unter Windows ist `/h/Dokumente` nicht absolut, der Test `default_folder_is_documents_staged_per_platform` bekommt `/h/Documents/Staged` statt `/h/Dokumente/Staged`. Das ist ein Test-/Logikfehler der plattformfremden Berechnung, kein Produktfehler.
- Die jetzige CI nutzt `Swatinem/rust-cache` (pro Betriebssystem ein Cache, GitHub-Limit 10 GB je Repo) und läuft komplett auf GitHub-Runnern. Der Windows-Lauf dauerte ca. 14 Minuten (Start 07:58, Ende ca. 08:12), davon der größte Teil Kompilieren der Zed-/GPUI-Abhängigkeiten.
- Das Repo hat mit `src/ui/*` bereits ein eigenes Kit (20 Dateien: menu, select_popup, text_field, confirm, tooltip, …). Der Branch `gpui-kit` ist ein eigenständiges Katalog-Programm für die Fremdbibliothek „GPUI Kit“ (82 Einträge), kein Teil der App.

## Global Constraints

- Alle Vorgaben aus dem Ursprungsplan gelten weiter: kein Border-Radius, ein Akzent, nur `shadow-popover`, UI deutsch, Code und Commit-Messages englisch, Animationen über `ui::motion` (120–200 ms, bei „Bewegung reduzieren“ keine).
- Zugangsdaten (R2-Schlüssel, Runner-Token) liegen **nur** als GitHub-Secrets/-Variablen, nie im Repo, nie in Logs.
- R2-Cache höchstens **5 GB**.
- Slogan: „Stage your thoughts. Commit your work.“ Repo privat, Apache 2.0.
- GitHub über GitHub App (nur gewählte Repos, minimale Rechte): Client-ID `Iv23liKIdmEm0Yg9umh6`, Slug `staged-notes`, App-ID `6085453`. GitLab bleibt ausgegraut („kommt später“).
- Vinc testet auf Windows 11; Linux und macOS sind nur per CI abgesichert.
- Pro Phase ein eigener Branch von der aktuellen PR-Spitze; Push nur auf `claude/…`-Branches; kein neuer PR ohne Auftrag.

## Review Focus

- Cache-Vergiftung: ein kaputter Build darf keinen Cache schreiben, der spätere Läufe rot macht (Gegenmittel: `SCCACHE_RECACHE=1` per `workflow_dispatch`-Eingabe).
- Fremd-PRs und Dependabot dürfen R2-Schreibrechte nie sehen (Secrets sind dort leer): der Lauf muss ohne Secrets grün bleiben (Fallback ohne sccache).
- Runner offline: Jobs dürfen nicht ewig auf „queued“ hängen (Fallback auf `ubuntu-latest`).
- R2 wächst unbemerkt über 5 GB, weil sccache selbst nie aufräumt.
- Windows-Pfade: jede Funktion, die für ein anderes Betriebssystem rechnet (`folders.rs`), darf nicht `Path::is_absolute` des Host-Systems benutzen.

---

## Phase 1: CI-Redesign mit sccache auf Cloudflare R2

### Entscheidungen

1. **Backend:** sccache mit S3-API gegen R2. Pflichtvariablen laut sccache-Doku: `SCCACHE_BUCKET`, `SCCACHE_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com`, `SCCACHE_REGION=auto`, dazu `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` und `SCCACHE_S3_KEY_PREFIX=ci/<os>/` (Präfix pro Betriebssystem, damit sich Aufräumen und Auswertung trennen lassen).
2. **Die 5-GB-Grenze lässt sich nicht über `SCCACHE_CACHE_SIZE` erzwingen.** Diese Variable gilt nur für den lokalen Plattencache; der S3-Speicher meldet keine Größe, sccache löscht dort nie etwas (sccache-Quelltext `storage.rs`, `max_size() = None`). Ebenso kann eine R2-Lifecycle-Regel nur nach **Alter** löschen, nicht nach Größe. Deshalb drei Schichten:
   - **R2-Lifecycle-Regel:** Objekte nach 14 Tagen ablaufen lassen (billige Grundhygiene).
   - **Prune-Job** (neuer Workflow, nachts, nur `main`): summiert die Bucket-Größe und löscht die ältesten Objekte, bis höchstens 4,5 GB übrig sind (Puffer unter 5 GB). Läuft mit `aws s3api` gegen R2 oder `rclone`.
   - **Selbstschutz:** Der Prune-Job schlägt mit Fehler fehl, wenn nach dem Aufräumen noch mehr als 5 GB belegt sind; das Ergebnis erscheint als Zusammenfassung im Job.
   - Zusätzlich lokaler Deckel auf dem Runner (`SCCACHE_CACHE_SIZE=5G` gilt dort nur, falls der Runner einen lokalen Fallback-Cache nutzt).
3. **Schreibrechte nur auf `main`:** PR-Läufe lesen den Cache, schreiben nicht (R2-Schlüssel nur lesend für PRs, zweiter Schlüssel mit Schreibrecht nur für `main`; technisch: zwei Token-Paare, Auswahl über `github.ref`). Das hält den Cache klein und sauber.
4. **Runner:** `coolify-runner` (selbstgehostet) übernimmt die Linux-Jobs (fmt, clippy+test Linux, deny, audit, Docs-Filter). **Windows und macOS bleiben auf GitHub-Runnern**, weil ein Coolify-Server Linux ist; auch dort greift sccache auf R2 zu (R2 hat keine Egress-Gebühren). Sicherheit: das Repo ist privat; der Runner nimmt nur Läufe vom Repo selbst an, keine Fork-PRs.
5. **`Swatinem/rust-cache` entfällt für `target/`**, weil sccache die Kompilate hält. Es bleibt nur für Cargo-Registry/Git-Checkouts (Zed als Git-Abhängigkeit ist groß) mit `cache-targets: "false"`. Auf dem Runner liegen `~/.cargo` und `target/` dauerhaft auf der Platte und brauchen keinen Cache.
6. **Inkrementell:** `CARGO_INCREMENTAL=0` bleibt (sonst verweigert sccache das Cachen).

### Task 1: Windows-Testfehler beheben (Voraussetzung für grüne CI)

**Files:**
- Modify: `src/folders.rs` (Zeile 52, `documents_dir`)
- Test: `src/folders.rs` (bestehender Test `default_folder_is_documents_staged_per_platform`)

**Interfaces:** Produces: `documents_dir(os, env, user_dirs)` rechnet für `Os::Linux` unabhängig vom Host.

- [ ] **Step 1:** Test ist schon vorhanden und unter Windows rot. Ergänzen: `xdg_documents_dir_with_unix_absolute_path_is_accepted_on_every_host` (Eingabe `XDG_DOCUMENTS_DIR="$HOME/Dokumente"`, `HOME=/h`, erwartet `/h/Dokumente`) und `xdg_relative_path_falls_back_to_documents` (erwartet `/h/Documents`).
- [ ] **Step 2:** Ersetze `Path::new(&v).is_absolute()` durch `v.starts_with('/')` im Linux-Zweig.
- [ ] **Step 3:** `cargo nextest run folders::` auf Linux grün; Windows prüft die CI.
- [ ] **Step 4:** Commit `fix: evaluate XDG documents dir with unix rules on every host`.

### Task 2: R2-Bucket, Zugangsdaten und Lebenszyklus (manuell durch Vinc, Anleitung von mir)

**Files:** Create: `docs/ci.md` (Einrichtung, ohne Geheimnisse).

- [ ] **Step 1:** Vinc legt in Cloudflare einen privaten Bucket an. **Offene Frage 1: Bucket-Name** (Vorschlag `staged-sccache`).
- [ ] **Step 2:** Zwei R2-API-Token (Objekt-Lesen, Objekt-Lesen+Schreiben, jeweils nur auf diesen Bucket). Als GitHub-Secrets: `R2_READ_KEY_ID`, `R2_READ_SECRET`, `R2_WRITE_KEY_ID`, `R2_WRITE_SECRET`; als Repository-Variablen: `R2_ACCOUNT_ID`, `R2_BUCKET`. **Offene Frage 2: Zugangsdaten** (nur über Secrets-Maske, ich sehe sie nie; für Prune zusätzlich ein Token mit Löschrecht als `R2_PRUNE_KEY_ID`/`R2_PRUNE_SECRET`).
- [ ] **Step 3:** Lifecycle-Regel „Löschen nach 14 Tagen“ im Bucket setzen.
- [ ] **Step 4:** `docs/ci.md` dokumentiert Variablennamen, Rotation und das Notfallverfahren (`SCCACHE_RECACHE`).

### Task 3: sccache-Einbau als wiederverwendbare Aktion

**Files:**
- Create: `.github/actions/setup-build/action.yml` (Composite: Linker, sccache, R2-Umgebung, Toolchain)
- Modify: `.github/workflows/ci.yml`, `.github/workflows/release.yml`

**Interfaces:** Produces: Aktion `./.github/actions/setup-build` mit Eingaben `os-key`, `write: true|false`. Setzt `RUSTC_WRAPPER=sccache`, `SCCACHE_*`, `CARGO_INCREMENTAL=0` und startet am Ende `sccache --show-stats` in die Job-Zusammenfassung.

- [ ] **Step 1:** Aktion schreiben: `mozilla-actions/sccache-action` installiert sccache; ohne gesetztes `R2_BUCKET` (Fremd-PR, Dependabot) lässt die Aktion `RUSTC_WRAPPER` leer, der Build läuft dann ohne Cache grün.
- [ ] **Step 2:** Schlüsselauswahl: `write: ${{ github.ref == 'refs/heads/main' }}` wählt Schreib- oder Lese-Token.
- [ ] **Step 3:** In `ci.yml` die Rust-Jobs auf die Aktion umstellen, `rust-cache` auf `cache-targets: "false"` setzen. Eingabe `recache` (bool) in `workflow_dispatch` setzt `SCCACHE_RECACHE=1`.
- [ ] **Step 4:** Verifikation: zweimal denselben Commit laufen lassen. Erwartet: zweiter Lauf zeigt in der Zusammenfassung **Cache-Trefferquote ≥ 90 %** für Rust-Crates (`Cache hits rate`) und eine deutlich kürzere Laufzeit (Messwerte vorher/nachher in `docs/ci.md` festhalten).
- [ ] **Step 5:** Commit `ci: sccache on Cloudflare R2`.

### Task 4: Selbstgehosteter Runner `coolify-runner`

**Files:** Modify: `.github/workflows/ci.yml`; Create: `docs/ci.md` (Abschnitt Runner)

- [ ] **Step 1:** **Offene Frage 3: Labels des Runners** (Annahme: `self-hosted, linux, x64, coolify-runner`) und ob das Docker-Image des Runners Rust-Build-Pakete (gcc, clang, cmake, mold, GPUI-Systembibliotheken) schon enthält. Wenn nicht: Runner-Image um die Pakete aus der jetzigen `apt-get`-Liste erweitern (spart pro Lauf das `apt-get install`).
- [ ] **Step 2:** Linux-Jobs bekommen `runs-on: ${{ vars.LINUX_RUNNER || 'ubuntu-latest' }}`. Die Repository-Variable `LINUX_RUNNER` steuert den Wechsel (Wert `["self-hosted","coolify-runner"]` als JSON via `fromJSON`). Ist der Runner offline, setzt Vinc die Variable zurück und die Jobs laufen auf GitHub.
- [ ] **Step 3:** `timeout-minutes` bleibt gesetzt, damit ein toter Runner nicht stundenlang blockiert.
- [ ] **Step 4:** Sicherheit: Runner nur für dieses Repo registrieren, `Require approval for all outside collaborators` aktiv, Runner-Prozess ohne Root, `_work` wird je Lauf geleert.
- [ ] **Step 5:** Verifikation: Lauf auf PR-Branch; Linux-Jobs melden `Runner name: coolify-runner…`.

### Task 5: Cache-Deckel 5 GB (Prune-Workflow)

**Files:** Create: `.github/workflows/sccache-prune.yml`, `tools/prune-r2.sh`

**Interfaces:** `tools/prune-r2.sh <bucket> <max_bytes>` löscht die ältesten Objekte bis zum Ziel und gibt die verbleibende Größe aus (Exit 1, wenn weiter über `max_bytes`).

- [ ] **Step 1:** Test (`tools/test-prune.sh` mit einem lokalen S3-Mock, z. B. `minio` im Container oder einer Trockenlauf-Liste): 6 GB Fake-Objekte, Ziel 4,5 GB → es bleiben die jüngsten Objekte bis ≤ 4,5 GB; leerer Bucket → Exit 0.
- [ ] **Step 2:** Skript implementieren (`aws s3api list-objects-v2` seitenweise, nach `LastModified` sortieren, Stapel-Löschung).
- [ ] **Step 3:** Workflow: Cron täglich (außerhalb 6–9 Uhr Pazifik, Vorschlag 03:17 UTC) plus `workflow_dispatch`; Größe vor/nach in die Job-Zusammenfassung.
- [ ] **Step 4:** Verifikation: Trockenlauf (`DRY_RUN=1`) gegen den echten Bucket zeigt Größe und was gelöscht würde.

### Task 6: Aufräumen und Messen

- [ ] **Step 1:** README-Badge und `docs/CONTRIBUTING.md` (Abschnitt CI) anpassen.
- [ ] **Step 2:** `ci-ok` prüft weiter alle Jobs; ergänzen: Job-Zusammenfassung zeigt sccache-Statistik je Betriebssystem.
- [ ] **Step 3:** Zielwerte festhalten: Linux-Lauf bei warmem Cache unter 6 Minuten, Windows unter 10 Minuten (Messung vor Freigabe der Phase; Zahlen sind Ziele, keine Zusagen).

---

## Phase 2: GPUI-Kit-Redesign

**Befund:** `src/ui/` hat schon 20 Bausteine, aber `views/settings.rs` (laut Diff rund 1 900 Zeilen neu) und `views/start.rs` bauen vieles noch selbst. Der Branch `gpui-kit` ist nur ein Katalog der Fremdbibliothek; er dient als Referenz, nicht als Abhängigkeit. **Offene Frage 4 (vor Phase 2 klären): Was heißt „Redesign“ genau?** Vorschlag: (a) eigenes, vollständiges Kit in `src/ui/` mit Katalog-Fenster (`cargo run --bin kit`), (b) alle Views nutzen nur noch das Kit, (c) Fremdbibliothek GPUI Kit wird **nicht** eingebunden (zusätzlicher Zed-Pin-Konflikt, andere Gestaltungsregeln: Radius, Schatten).

### Task 7: Bestandsaufnahme (read-only)
- [ ] Liste aller Bausteine in `src/ui/*` gegen den Katalog (82 Einträge in `gpui-kit-showcase/src/main.rs`) in `docs/ui-kit.md`: vorhanden / fehlt / nicht gebraucht. Quellscan-Tests (existieren schon für Tooltip, Padding) als Muster.

### Task 8: Katalog-Fenster für das eigene Kit
- **Files:** Create `src/bin/kit.rs` (oder `examples/kit.rs`), `src/ui/catalog.rs`
- [ ] Test: `catalog_lists_every_public_component` (Quellscan: jedes `pub fn`-Bauteil in `ui/` hat einen Katalog-Eintrag).
- [ ] Implementierung: Seitenleiste mit Suche, Vorschau, Hell/Dunkel-Umschalter, Tastaturbedienung.

### Task 9: Fehlende Bausteine nachziehen und Views migrieren
- [ ] Je Baustein ein Task (Checkbox, Schalter, Tabs, Tabelle, Tag, Banner …), Reihenfolge nach Häufigkeit in den Views. Jeder Task: Test der Zustände (normal, Hover, Fokus, deaktiviert), Baustein, Umstellung der Aufrufer, **Quellscan-Test**, der selbstgebaute Duplikate in `views/` verbietet.
- [ ] Die Hell-Vorschau der Farb-Einstellungen (Bug, Phase 3) entsteht aus dem Kit-Baustein „Theme-Vorschau“, deshalb dort mitgebaut.

---

## Phase 3: Bugs

Jeder Bug: zuerst fehlschlagender Test, dann Korrektur, dann Commit. Windows-Verhalten, das sich nur auf echter Hardware zeigt, bekommt zusätzlich einen Prüfschritt für Vinc (kurze Checkliste).

### Task 10: Hover-Fehler unter Windows (GPUI)
- **Stand:** `c89aca2` parkt den Zeiger bei `MouseExited` (`ui/pointer.rs`, `menu.rs`, `select_popup.rs`). Ob das unter Windows reicht, ist offen.
- [ ] Vinc beschreibt das Symptom genau (wo, wann); ich ergänze den Test `hover_clears_when_pointer_leaves_<ort>` (`#[gpui::test]`, `simulate_mouse_move` nach außen).
- [ ] Wenn nur echtes Windows es zeigt: Diagnose-Schalter `STAGED_DEBUG_HOVER=1` schreibt Zeigerereignisse ins Log.

### Task 11: Falsch formatierte Hell-Vorschau in den Farb-Einstellungen
- **Files:** `src/views/settings.rs`, `src/ui/color_picker.rs` (Theme-Vorschau je Dunkel/Hell)
- [ ] Test: `light_preview_uses_light_tokens_regardless_of_active_theme` (Vorschau zeichnet mit dem Theme der gewählten Seite, nie mit dem aktiven).
- [ ] Repro vorab mit Screenshot von Vinc, damit klar ist, was „falsch formatiert“ heißt (Abstände, Farben, Schrift?).

### Task 12: GitHub-Rückleitung und aufgeräumtes Ordner-/Konto-Menü
- **Stand:** Device Flow (`src/git/auth.rs`) hat keine Weiterleitung; „Rückleitung“ heißt vermutlich: nach der Freigabe im Browser springt der Nutzer zurück zu Staged.
- [ ] Verhalten klären (Frage 5: Fenster nach erfolgreicher Anmeldung nach vorn holen? Hinweis „Du kannst den Browser schließen“?). Test für den Zustandsautomaten: `device_flow_success_focuses_window_and_shows_done`.
- [ ] Menü: Ordner und Konto in einem Popover mit klarer Gliederung (Konto, Repository, Ordner wechseln, Abmelden). Test: Reihenfolge und Tastatur-Erreichbarkeit jedes Eintrags.

### Task 13: Fehler beim Verbinden eines zweiten Rechners
- **Stand:** `c349a50` (Task 46) behandelt „Verbinden mit gefülltem Repo“. Der Fehler selbst ist mir nicht beschrieben.
- [ ] Vinc nennt die Fehlermeldung; Reproduktion als Integrationstest in `tests/git_sync.rs` (zweiter Klon in `tempfile`-Ordner, Remote mit bestehenden Notizen, lokal andere Notizen) mit allen Fällen: leer/leer, gefüllt/leer, gefüllt/gefüllt mit gleichem Namen.
- [ ] Regel bleibt: nie Text verlieren, nie `reset --hard`/force-push.

### Task 14: Zusammenführen und Freigabe von PR #11
- [ ] Splitview-Branch finden und pushen (Frage 6: wo liegt er? lokal bei Vinc?), Konflikte lösen, CI grün, PR #11 aus dem Draft nehmen. Erst nach Phase 1 Task 1.

---

## Phase 4: Features

Aus den festen Entscheidungen. Der Stand je Feature ist vor dem Bau zu prüfen, weil Tabellen mit Formeln, Splitview, PDF/PowerPoint-Nodes und Seitenleisten-Schalter laut README/Roadmap teils schon da sind.

| Feature | Stand laut Roadmap/PR | Aufgabe |
|---|---|---|
| Tabellen mit Formeln (Excel-ähnlich) | „Fertig“ (`=SUMME(B2:B9)`) | Lücken gegen Excel-Funktionsliste auflisten, fehlende Funktionen mit Tests nachziehen |
| Rechtsklick-Menüs überall | Editor, Baum vorhanden | Quellscan-Test: jede Ansicht hat ein Kontextmenü; Lücken schließen |
| Hotkeys | Einstellungen mit Kürzel-Tabelle „in Arbeit“ | Import/Export, Konfliktanzeige, Tests der Keymap |
| Volle Tastaturbedienung | Fokusring-Regel vorhanden | Durchgang je Ansicht (Tab-Reihenfolge, Esc, Enter) als Test |
| PDF/PowerPoint-Knoten | „Fertig“ | Kopierbarkeit des Texts unter Windows prüfen; PPTX ohne LibreOffice |
| Splitview, Seitenleiste ein/aus | Splitview fertig, nicht gemerged | siehe Task 14 |
| Ansichtsmodi je Notiz (Vorschau/Markdown) | „In Arbeit“ | abschließen |
| GitLab | ausgegraut | bleibt, nur Beschriftung „kommt später“ |

Jedes Feature wird erst als eigener kurzer Plan ausgearbeitet, wenn Phase 3 abgeschlossen ist.

---

## Offene Fragen an Vinc (blockieren die Umsetzung)

1. R2-Bucket-Name (Vorschlag `staged-sccache`).
2. R2-Zugangsdaten: als Secrets eintragen (Namen siehe Task 2); nie im Chat posten.
3. Labels des Runners `coolify-runner` und ob die Build-Pakete im Image sind.
4. Was meinst du mit „GPUI-Kit-Redesign“ (Vorschlag in Phase 2)?
5. Gewünschtes Verhalten der GitHub-Rückleitung.
6. Wo liegt der Splitview-Stand, der nicht gepusht ist?
7. Bei den Bugs: genaue Beschreibung/Screenshots für Hover, Hell-Vorschau und zweiten Rechner.

## Selbstprüfung

- **Abdeckung:** Reihenfolge CI → Kit → Bugs → Features eingehalten; alle sieben „bekannten offenen Punkte“ haben einen Task (Windows-Test = Task 1, Hover = 10, Hell-Vorschau = 11, Rückleitung/Menü = 12, zweiter Rechner = 13, Splitview = 14, PR #11 = 14).
- **Bewusste Lücken:** Phase 2 bis 4 sind nur auf Aufgabenebene beschrieben, weil Vorgaben fehlen (Fragen 4 bis 7); ich schreibe sie nach Freigabe von Phase 1 aus.
- **Annahmen, die du prüfen solltest:** Runner ist Linux; PRs bekommen nur Lesezugriff auf R2; 14 Tage Lifecycle; Kit-Redesign meint das eigene `src/ui`.
