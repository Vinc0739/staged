# Staged: CI, UI-Kit, Bugs, Features (Plan)

> **Für Ausführende:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (Vorgabe von Vinc: subagent-gesteuert). Schritte nutzen Checkboxen (`- [ ]`). **Nichts umsetzen, bevor Vinc diesen Plan freigibt.** Die Phasen sind in Vincs Reihenfolge nummeriert; jede Phase wird einzeln freigegeben.

**Ziel:** Staged (GPUI-Notiz-App mit Git-Sync) bekommt zuerst eine schnelle, billige CI (sccache auf Cloudflare R2, selbstgehosteter Runner), danach ein einheitliches UI-Kit, dann die offenen Bugs, dann die fehlenden Features.

**Architektur:** Reine Logik bleibt in GPUI-freien Modulen mit Unit-Tests, Views bleiben dünn und werden mit `#[gpui::test]` geprüft (wie im Ursprungsplan). Jeder Bug bekommt zuerst einen Test, der ihn reproduziert. Jede Phase endet mit grüner CI auf allen drei Betriebssystemen.

**Tech Stack:** Rust 1.100.0 (`rust-toolchain.toml`), `gpui` (Zed-Commit `9ad6cc9…`), GitHub Actions, sccache, Cloudflare R2 (S3-API), cargo-nextest, mold / rust-lld.

**Spec:** Handoff vom 2026-12-12 (Vorgaben von Vinc, 2026-12-11), `docs/superpowers/plans/2026-12-05-staged-app.md` (Ursprungsplan, 915 Zeilen), `docs/design/{README.md,tokens.md,tokens.json}`, `guides/staged-github-app-anleitung.md`.

## Ausgangslage (geprüft am 2026-12-12)

- `main` (`5fd33d1`) enthält nur Gerüst, README und Plan. Die App liegt auf **PR #11** (Draft, Branch `claude/project-thread-bsop2s`, Kopf `4c1695d`, 124 Dateien, +24 919 / −2 914). **Splitview ist nicht implementiert** (Klarstellung von Vinc 2026-12-12: nur geplant, der Handoff-Satz „fertig“ war falsch). Sie wandert in Phase 4.
- CI des PR-Kopfs: **nur `test (windows-latest)` ist rot**, alles andere grün (macOS, Linux, fmt, deny, audit). Ursache gefunden: `src/folders.rs:52` prüft den XDG-Pfad mit `Path::new(&v).is_absolute()`. Unter Windows ist `/h/Dokumente` nicht absolut, der Test `default_folder_is_documents_staged_per_platform` bekommt `/h/Documents/Staged` statt `/h/Dokumente/Staged`. Das ist ein Test-/Logikfehler der plattformfremden Berechnung, kein Produktfehler.
- Die jetzige CI nutzt `Swatinem/rust-cache` (pro Betriebssystem ein Cache, GitHub-Limit 10 GB je Repo) und läuft komplett auf GitHub-Runnern. Der Windows-Lauf dauerte ca. 14 Minuten (Start 07:58, Ende ca. 08:12), davon der größte Teil Kompilieren der Zed-/GPUI-Abhängigkeiten.
- Das Repo hat mit `src/ui/*` bereits ein eigenes Kit (20 Dateien: menu, select_popup, text_field, confirm, tooltip, …). Der Branch `gpui-kit` ist ein eigenständiges Katalog-Programm für die Fremdbibliothek „GPUI Kit“ (82 Einträge); laut Entscheidung vom 2026-12-12 wird diese Bibliothek die Grundlage der App-Bausteine.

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

0. **Freigaben (2026-12-12):** Bucket `staged-sccache`; Vinc trägt die R2-Secrets selbst ein.
1. **Backend:** sccache mit S3-API gegen R2. Pflichtvariablen laut sccache-Doku: `SCCACHE_BUCKET`, `SCCACHE_ENDPOINT=https://<ACCOUNT_ID>.r2.cloudflarestorage.com`, `SCCACHE_REGION=auto`, dazu `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` und `SCCACHE_S3_KEY_PREFIX=ci/<os>/` (Präfix pro Betriebssystem, damit sich Aufräumen und Auswertung trennen lassen).
2. **Die 5-GB-Grenze lässt sich nicht über `SCCACHE_CACHE_SIZE` erzwingen.** Diese Variable gilt nur für den lokalen Plattencache; der S3-Speicher meldet keine Größe, sccache löscht dort nie etwas (sccache-Quelltext `storage.rs`, `max_size() = None`). Ebenso kann eine R2-Lifecycle-Regel nur nach **Alter** löschen, nicht nach Größe. Deshalb drei Schichten:
   - **R2-Lifecycle-Regel:** Objekte nach 14 Tagen ablaufen lassen (billige Grundhygiene).
   - **Prune-Job** (neuer Workflow, nachts, nur `main`): summiert die Bucket-Größe und löscht die ältesten Objekte, bis höchstens 4,5 GB übrig sind (Puffer unter 5 GB). Läuft mit `aws s3api` gegen R2 oder `rclone`.
   - **Selbstschutz:** Der Prune-Job schlägt mit Fehler fehl, wenn nach dem Aufräumen noch mehr als 5 GB belegt sind; das Ergebnis erscheint als Zusammenfassung im Job.
   - Zusätzlich lokaler Deckel auf dem Runner (`SCCACHE_CACHE_SIZE=5G` gilt dort nur, falls der Runner einen lokalen Fallback-Cache nutzt).
3. **Schreibrechte nur auf `main`:** PR-Läufe lesen den Cache, schreiben nicht (R2-Schlüssel nur lesend für PRs, zweiter Schlüssel mit Schreibrecht nur für `main`; technisch: zwei Token-Paare, Auswahl über `github.ref`). Das hält den Cache klein und sauber.
4. **Runner:** `coolify-runner` (selbstgehostet, **noch ohne Labels**: Vinc registriert ihn neu, wir vergeben `self-hosted, linux, x64, coolify-runner`) übernimmt die Linux-Jobs (fmt, clippy+test Linux, deny, audit, Docs-Filter). **Windows und macOS bleiben auf GitHub-Runnern**, weil ein Coolify-Server Linux ist; auch dort greift sccache auf R2 zu (R2 hat keine Egress-Gebühren). Sicherheit: das Repo ist privat; der Runner nimmt nur Läufe vom Repo selbst an, keine Fork-PRs.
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
- [ ] **Step 2:** Zwei R2-API-Token, jeweils nur auf diesen Bucket: „Object Read only“ und „Object Read & Write“. GitHub → Settings → Secrets and variables → Actions. **Secrets:** `R2_READ_KEY_ID`, `R2_READ_SECRET`, `R2_WRITE_KEY_ID`, `R2_WRITE_SECRET`. **Variables:** `R2_ACCOUNT_ID`, `R2_BUCKET` (=`staged-sccache`), später `LINUX_RUNNER`. Der Prune-Job nutzt das Schreib-Token (Löschen gehört zu „Read & Write“; der Trockenlauf in Task 5 bestätigt das). Dependabot bekommt absichtlich keine R2-Secrets (eigener Secrets-Bereich).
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

## Phase 2: UI auf GPUI Kit umstellen (App-Theme darüber)

**Entscheidung von Vinc (2026-12-12):** Statt eigener Bausteine, die immer wieder Probleme machen, wird die Bibliothek **GPUI Kit** benutzt und von uns im App-Theme gestylt. Eigene Bausteine in `src/ui/` bleiben nur, wo das Kit nichts bietet (z. B. Baum, Editor, Notizkopf).

**GPUI ist seit 2026-12-09 ein eigenes Repo (`zed-industries/gpui`) und auf crates.io** (`gpui` 0.3.0, dazu `gpui_platform` 0.3.0; geprüft über die crates.io-API). Das Kit (`longbridge/gpui-kit`, crates.io 0.13.0) löst im Showcase-Lockfile bereits `gpui 0.3.0` aus der Registry auf. Damit entfällt der Zed-Git-Pin der App (Zed-Commit `9ad6cc9…`), und ein gemeinsamer Stand mit dem Kit ist sehr wahrscheinlich. Zusätzlicher Gewinn für die CI: kein Klonen des riesigen Zed-Repos mehr, kleinerer Cache, `deny.toml` braucht keine Git-Ausnahme mehr. Außerdem verlangt unser Design System: kein Radius, nur `shadow-popover`, ein Akzent. Das Kit muss sich darauf stylen lassen (Theme-Schicht), sonst wird der betroffene Baustein umhüllt statt übernommen.

### Task 7: Machbarkeit und Theme-Brücke (read-only plus Spike)
- [ ] **Zuerst:** `Cargo.toml` von Git-Pin auf `gpui = "0.3"` und `gpui_platform = "0.3"` umstellen (auch `[dev-dependencies]`, Feature `test-support`), Kompilierfehler durch API-Änderungen beheben, alle Tests grün auf allen drei Betriebssystemen. Eigener Task, eigener Commit, vor jeder Kit-Arbeit. Nach dem Wechsel `deny.toml` bereinigen.
- [ ] `docs/ui-kit.md`: Kit-Version, GPUI-Pin, Lizenz, Liste der 82 Bausteine gegen `src/ui/*` (ersetzen / behalten / fehlt). Ergebnis ist die Migrationsreihenfolge.
- [ ] Spike auf einem Branch: ein Baustein (Button) aus dem Kit, über `Theme` gestylt. Test `kit_button_uses_app_tokens_in_light_and_dark` (liest nur `Theme`, keine festen Farben).
- [ ] Entscheidung dokumentieren: Kit 0.13 aus crates.io oder Git `main`, jeweils mit `gpui 0.3`. Bei Versionskonflikt wird Vinc gefragt.

### Task 8: Theme-Schicht
- **Files:** Create `src/ui/kit_theme.rs`
- [ ] Eine Funktion übersetzt `Theme` in das Kit-Theme (`fn kit_theme(theme: &Theme) -> ...`, Typ aus dem Kit). Tests: alle Token vorhanden, Radius 0, Schatten nur Popover, Fokusring 2 px Akzent.

### Task 9: Migration, ein Baustein-Typ je Task
- [ ] Reihenfolge nach Häufigkeit (Button, Eingabefeld, Auswahl, Menü, Dialog, Tooltip, Tabs, Schalter …). Je Task: Test der Zustände (normal, Hover, Fokus, deaktiviert), Umstellung der Aufrufer, Löschen des alten Bausteins, Quellscan-Test, der Eigenbauten in `views/` verbietet.
- [ ] Katalog-Fenster: Der Kit-Showcase (Branch `gpui-kit`) wird für den App-Theme-Stand weitergeführt (`cargo run --bin kit`).
- [ ] Bestehende Menü-/Hover-Logik (`ui::pointer`, Safe-Triangle) wird beim Austausch nicht verloren: Tests vorher auf das neue Bauteil portieren.

---

## Phase 3: Bugs

Jeder Bug: zuerst fehlschlagender Test, dann Korrektur, dann Commit. Windows-Verhalten, das sich nur auf echter Hardware zeigt, bekommt zusätzlich einen Prüfschritt für Vinc (kurze Checkliste).

### Task 0 (vor allen Bugs): App lokal laufen lassen und selbst Screenshots machen
Vinc will, dass ich die App selbst starte und prüfe. In diesem Container: `Xvfb` ist da, ein Vulkan-Treiber nicht.
- [ ] Machbarkeit: `apt-get install mesa-vulkan-drivers` (lavapipe, Software-Vulkan) plus Systembibliotheken der CI-Liste; `xvfb-run cargo run`; Screenshot per `import`/`xwd` oder Playwright-fremd über `xdotool`+`scrot`. Wenn GPUI ohne GPU nicht startet, Fallback: die vorhandenen `#[gpui::test]`-Tests und eine Offscreen-Render-Probe. **Ergebnis ehrlich melden**, auch wenn es nicht geht. Windows-Eigenheiten (Hover-Verhalten von GPUI unter Windows) lassen sich auf Linux nur teilweise nachstellen; was nur unter Windows sichtbar ist, bekommt einen Prüfschritt für Vinc.
- [ ] Ablage der Bilder: `docs/screenshots/` (nur gewollte), sonst Scratchpad.

### Task 10: Hover bleibt nach Verlassen eines Buttons hängen (Startscreen u. a.)
- **Befund:** `c89aca2` behandelte nur Menüs und Auswahllisten (`MouseExited`). Die Buttons auf `views/start.rs` und anderen Seiten nutzen `.hover()` direkt und sind davon nicht betroffen. GPUI wertet `.hover()` gegen die letzte gemeldete Mausposition aus; nach dem Verlassen bleibt der Zustand, bis eine neue Bewegung kommt.
- [ ] Test `button_hover_clears_when_pointer_moves_off_it` (`#[gpui::test]`, `simulate_mouse_move` auf den Button, dann daneben und aus dem Fenster) für Startscreen-Buttons.
- [ ] Ursachen-Korrektur an **einer** Stelle (gemeinsamer Hover-Baustein, nicht pro View). Dieser Baustein entsteht ohnehin mit der Kit-Migration (Phase 2); deshalb wird der Fix dort verankert und per Quellscan abgesichert: kein rohes `.hover(` in `views/`.
- [ ] Prüfschritt für Vinc unter Windows.

### Task 11: Farbauswahl: Hell-Vorschau ist hell, der Rest bleibt dunkel
- **Befund (Vinc):** Wählt man in den Einstellungen „Hell“, wird die Vorschau komplett hell, die übrigen Elemente der Seite (Rand, Beschriftung, Felder) bleiben im aktiven Dunkel-Theme. Das ergibt eine unlesbare Mischung.
- **Files:** `src/views/settings.rs`, `src/ui/color_picker.rs`
- [ ] Test `light_preview_is_a_self_contained_panel_with_matching_text_and_border` (Vorschau-Container zeichnet Hintergrund, Text, Rand und Kontrastfarben aus dem Theme der gewählten Seite; Kontrast mindestens 4,5:1 für Text).
- [ ] Korrektur: Vorschau als abgeschlossene Fläche mit eigenem Theme (kein Mischen von Vorschau-Hintergrund und aktivem Text); Screenshot vorher/nachher.

### Task 12: GitHub-Anmeldung wie in VS Code (Rückleitung in die App) und aufgeräumtes Ordner-/Konto-Menü
- **Entscheidung (Vinc):** Nach der Freigabe im Browser landet man wieder in der App, ohne Code abzutippen.
- **Technik:** Eigenes URL-Schema `staged://auth/callback` (Windows: Registry-Eintrag im Installer `packaging/windows/staged.iss`; macOS: `Info.plist`; Linux: `.desktop`-Datei) und ein Einzelinstanz-Mechanismus, der den Aufruf an das laufende Fenster weitergibt. Alternative ohne Schema: kurzlebiger lokaler Server auf `127.0.0.1` mit Zufallsport (wie die VS-Code-Anmeldung). Zu klären (Spike, vor dem Bau): Ein GitHub-App-Web-Flow braucht normalerweise ein Client-Secret, das **nicht** in die App darf. Zu prüfen, ob GitHub für GitHub Apps PKCE ohne Secret erlaubt; sonst bleibt der Device Flow als Sicherung und die Rückleitung holt nur das Fenster nach vorn und schließt den Wartedialog (Browser sagt „Zurück zu Staged“).
- [ ] Test (reine Logik): `parse_callback_url_accepts_state_and_code_and_rejects_foreign_state` und `callback_with_wrong_state_never_stores_a_token`.
- [ ] Test `signed_in_event_focuses_window_and_closes_wait_dialog`.
- [ ] Menü Ordner/Konto: ein Popover mit Konto, Repository, Ordner wechseln, Abmelden. Test: Reihenfolge und Tastaturerreichbarkeit.

### Task 13: Fehler beim Verbinden eines zweiten Rechners
- **Stand:** `c349a50` (Task 46) behandelt „Verbinden mit gefülltem Repo“. Der Fehler selbst ist mir nicht beschrieben.
- [ ] Vinc nennt die Fehlermeldung (noch offen); Reproduktion als Integrationstest in `tests/git_sync.rs` (zweiter Klon in `tempfile`-Ordner, Remote mit bestehenden Notizen, lokal andere Notizen) mit allen Fällen: leer/leer, gefüllt/leer, gefüllt/gefüllt mit gleichem Namen.
- [ ] Regel bleibt: nie Text verlieren, nie `reset --hard`/force-push.

### Task 14: PR #11 abschließen
- [ ] Nach Phase 1 Task 1: CI grün, PR #11 aus dem Draft nehmen (nur auf Vincs Wunsch), danach Rebase der Phasen-Branches.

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
| Splitview | **nicht implementiert** | eigener Detailplan: zwei Seiten (auch Notiz neben Dokument), Fokuswechsel per Tastatur, je Seite eigene Tab-Leiste, Layout wird gespeichert; Tests mit `simulate_keystrokes` |
| Seitenleiste ein/aus | prüfen | Tastenkürzel, Menü, Palette |
| Ansichtsmodi je Notiz (Vorschau/Markdown) | „In Arbeit“ | abschließen |
| GitLab | ausgegraut | bleibt, nur Beschriftung „kommt später“ |

Jedes Feature wird erst als eigener kurzer Plan ausgearbeitet, wenn Phase 3 abgeschlossen ist.

---

## Antworten von Vinc (2026-12-12) und was noch offen ist

Beantwortet: Bucket-Name `staged-sccache` (ja), R2-Secrets trägt Vinc ein (ja), Runner hat noch keine Labels, Kit = GPUI Kit mit App-Theme, Rückleitung wie bei VS Code, Splitview nicht implementiert, App soll ich selbst starten und Screenshots machen, Hover- und Hell-Vorschau-Symptom beschrieben.

Noch offen:
1. Runner `coolify-runner`: Vinc registriert ihn mit den Labels `self-hosted, linux, x64, coolify-runner`; sind die Build-Pakete im Image?
2. Fehlermeldung beim Verbinden des zweiten Rechners.
3. Kit-Version (crates.io oder Git `main`), siehe Task 7.

## Selbstprüfung

- **Abdeckung:** Reihenfolge CI → Kit → Bugs → Features eingehalten; Windows-Test = Task 1, Hover = 10, Hell-Vorschau = 11, Rückleitung/Menü = 12, zweiter Rechner = 13, PR #11 = 14, Splitview = Phase 4.
- **Bewusste Lücken:** Task 9 (Migration) und Phase 4 sind nur auf Aufgabenebene beschrieben; ich schreibe sie nach Task 7 bzw. nach Phase 3 aus.
- **Annahmen, die du prüfen solltest:** Runner ist Linux; PRs bekommen nur Lesezugriff auf R2; 14 Tage Lifecycle; GPUI Kit lässt sich auf unseren Zed-Pin bringen (Task 7).
