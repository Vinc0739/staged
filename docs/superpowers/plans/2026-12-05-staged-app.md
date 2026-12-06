# Staged App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Die Notiz-Desktop-App Staged in Rust mit GPUI bauen: Baum und Editor, Git-Sync, überall erreichbare Menüs, vollständig per Tastatur bedienbar, mit sehr detaillierten Einstellungen, die optional im Nutzer-Repo liegen.

**Architecture:** Ein Cargo-Crate. Reine Logik (Menü-Zustandsmaschine, Overlay-Platzierung, Einstellungs-Schichten, Formel-Engine, Sync-Planer) steckt in Modulen ohne GPUI-Abhängigkeit und wird mit normalen Unit-Tests geprüft. Die GPUI-Views sind dünn und werden mit `#[gpui::test]` (`TestAppContext`, `simulate_keystrokes`) geprüft. Alles, was ein Nutzer tun kann, ist eine `Action`; Menüs, Tastenkürzel, Befehlspalette und Einstellungen lesen aus derselben Registry, deshalb gibt es für jedes Ziel mindestens drei Wege.

**Tech Stack:** Rust (stable), `gpui` (Zed-Repo, auf festen `rev` gepinnt, Feature `test-support` für Tests), `serde` + `toml` + `toml_edit` (Einstellungen), `notify` (Datei-Watcher), `ropey` (Textpuffer), `pulldown-cmark` (Markdown), `fuzzy-matcher` (Palette), `keyring` (Tokens), `ureq` (OAuth Device Flow), `pdfium-render` (PDF rendern und Text samt Zeichenpositionen), `zip` + `quick-xml` (PPTX lesen), optional LibreOffice `soffice --headless` (PPTX → PDF), System-`git` per `std::process::Command` (Sync).

**Spec:** `docs/design/README.md` (Design-System-Regeln für gpui, aus dem Design System kopiert), `docs/design/tokens.json`, `docs/design/tokens.md`, README.md (Konzept) und die Anforderung vom 2026-12-05 (siehe Global Constraints). Das Design System selbst: https://claude.ai/artifact/CZdWdpncJh15k2ofdrqa5C

## Global Constraints

- Die Nutzererfahrung ist wichtiger als alles andere; bei Zielkonflikten gewinnt, was einen Nutzer schneller sein Ziel erreichen lässt, auch wenn er vom Bereich abkommt.
- Kein Border-Radius, nirgends. Einzige runde Form: der 9-px-Kreis eines Nodes im Baum (`radius-none` = 0).
- Genau ein Akzent (`accent`). Keine Schatten außer `shadow-popover` auf Menüs, Pickern, Dialogen.
- Dunkles Theme neutral grau: `bg-canvas` #121212, `bg-sidebar` #181818, `fg-default` #e6e6e6, `border-default` #333333. Komponenten lesen nur das `Theme`-Struct, nie feste Farben.
- Bewegung (Änderung 2026-12-05 nach Feedback von Vinc): Dinge ploppen nie sofort auf oder verschwinden. Einblenden/Ausblenden 120–200 ms (Menüs, Paletten, Dialoge, Meldungen), Aufklappen 160 ms, ease-out, nie federnd, nie länger als 200 ms; bei „Bewegung reduzieren“ (System oder Einstellung) entfallen alle Animationen ganz. Alle Animationen laufen über das Modul `motion` (Task 20).
- Fokusring 2 px `accent` mit 1 px Abstand auf jedem per Tastatur erreichten Element.
- Schrift: vier Familien `ui`, `editor`, `display`, `mono`, alle in den Einstellungen änderbar; Standard Geist Mono, `display` Geist Pixel nur Gewicht 400 und nie unter 21 px; Stapel enden auf Systemschriften. `body` 15 px, `ui` 13 px, Schriftgröße 12 bis 18 px.
- Maße: Raster 4 px, `row-h` 28, `control-h` 30, `sidebar-w` 272, `page-w` 720.
- Git-Zustände tragen immer Buchstaben (M, A, D) oder Wort, nie nur Farbe; zusätzlich färbt sich der Eintragstext leicht in der Statusfarbe und ein kleiner Status-Kreis (Durchmesser 6 px, quadratische Kreisform nur hier und beim Node-Kreis erlaubt) sitzt am Zeilenende. Ordner zeigen immer ein Ordner-Symbol, nie das Git-Symbol.
- Titelleiste ist Teil der App: transparent, mit Logo, Menü-Dropdowns (Datei, Bearbeiten, Ansicht, Git, Hilfe) und eigenen Fensterknöpfen (Minimieren, Maximieren, Schließen); Fenster lässt sich an der Leiste ziehen und per Doppelklick maximieren (Task 19).
- Eigene Branches bestimmt der Nutzer selbst; die UI sagt „Branch“. Automatische Sicherungen schreiben immer eine einheitliche, aussagekräftige Commit-Nachricht (Task 21). Verlauf zeigt eigene und automatische Sicherungen mit Diff-Ansicht. Zusammenführen kommt später (Task 22, nicht Teil dieser Umsetzung). Git-Vokabular (Änderung 2026-12-05 nach Feedback von Vinc): Die UI nutzt echte Git-Begriffe und Git-Verhalten, damit sich Git-Nutzer zuhause fühlen: Commit, Push, Pull, Fetch, Branch, Merge (später), Diff, History, Stage, Checkout, Stash-ähnliche Abläufe wo sinnvoll; Tooltips und Einstellungen erklären sie kurz auf Deutsch. Der Standard „Automatisch“ bleibt, ersetzt aber nie die Git-Begriffe: Statusleiste und Verlauf sagen ehrlich „Commit“, „Push“, „Branch“.
- Git-Konzept: Login mit GitHub oder GitLab, Nutzer wählt den Repo-Namen (Vorschlag „notizen“, Standard privat), „Automatisch“ sichern ist Standard, Konflikt-Standard „Beide behalten“, manuelle Repo-Änderungen werden geholt und bleiben jederzeit erlaubt.
- Tokens und Passwörter liegen nur im Schlüsselbund des Betriebssystems, nie in Einstellungsdateien.
- Einstellungen: jede Änderung wirkt sofort ohne „Übernehmen“, Zurücksetzen pro Zeile, Standard heißt „Standard“.
- UI-Texte Deutsch; Code, Bezeichner und Commit-Messages Englisch.
- PDF und PowerPoint sind eigene Nodes (Typ Dokument) im Baum. Ein Klick rendert sie; der Text ist immer markier- und kopierbar (Strg C) und lässt sich in Notizen einfügen. Die Originaldatei bleibt unverändert.
- Splitview: zwei Seiten nebeneinander (auch Notiz neben Dokument), jede Seite fokussier- und per Tastatur steuerbar. Seitenleiste ein-/ausblenden per Tastenkürzel, Menü und Palette.
- Der Baum liegt auf der Platte als Ordner (Tree) und Markdown-Dateien (Node); manuelle Änderungen dort werden erkannt.

## Review Focus

- Menü öffnet nahe Fensterrand oder in einem kleinen Fenster: es klappt um, wird begrenzt und scrollt, statt abgeschnitten zu werden (Task 6, 7).
- Maus fährt diagonal vom Eintrag zum Untermenü über andere Einträge: das Untermenü bleibt offen (Safe-Triangle, Task 7).
- Maus verlässt ein Menü ganz: es bleibt offen, bis Esc, Klick daneben oder eine Aktion (Standard); wer „Beim Verlassen schließen“ einschaltet, bekommt 300 ms Gnadenfrist (Task 7).
- Repo-Einstellungsdatei ist kaputtes TOML, hat unbekannte Schlüssel oder Werte außerhalb des Bereichs: App startet, letzte gültige Werte bleiben, Hinweis erscheint, Unbekanntes bleibt beim Speichern erhalten, Werte werden begrenzt (Task 3).
- Einstellungsdatei ändert sich von außen (`git pull`, Editor) während die App offen ist: Neuladen ohne Absturz, ohne eigene Schreibschleife (Task 3).
- PDF ist passwortgeschützt, beschädigt, 500 Seiten groß oder ein reiner Scan ohne Text: Ansicht öffnet trotzdem, nennt den Grund in Worten, rendert Seiten lazy; bei Scan wird „Kein Text enthalten“ gezeigt statt leerer Kopie (Task 16).
- Splitview mit derselben Notiz links und rechts, Schließen einer Seite, sehr schmales Fenster: kein Datenverlust, keine zwei konkurrierenden Schreibvorgänge, ein Pane klappt unter Mindestbreite automatisch zu (Task 15).
- Gewählte Schrift ist nicht installiert: Stapel-Fallback greift, Einstellungen zeigen eine Warnung, kein leerer Text (Task 2, 12).

---

## Dateistruktur

```
Cargo.toml                       Abhängigkeiten, gepinnter gpui-rev
rust-toolchain.toml              Toolchain-Pin
src/main.rs                      Start: Assets, Einstellungen laden, Fenster öffnen
src/app.rs                       Staged-Root-View, Workspace-Layout
src/theme.rs                     Theme-Struct, hell/dunkel, aus tokens.json
src/assets.rs                    AssetSource: Schriften, Phosphor-Icons
src/icons.rs                     Icon-Element (currentColor)
src/actions.rs                   alle Actions + ActionRegistry (Name, Label, Standard-Kürzel, Kategorie)
src/keymap.rs                    Keymap aus Registry + Nutzer-Overrides, Konflikterkennung
src/settings/schema.rs           SettingDef, REGISTRY, Typen, Validierung
src/settings/store.rs            Schichten Standard < Nutzer < Repo, Lesen/Schreiben, Watcher
src/settings/repo_sync.rs        Repo-Schicht an/aus, Übernehmen/Hochladen
src/ui/overlay.rs                Platzierung (place), Overlay-Layer, Fokus-Rückgabe
src/ui/menu.rs                   MenuModel (Zustandsmaschine) + Menu-View
src/ui/context_menu.rs           ContextMenuProvider, Rechtsklick und Shift+F10
src/ui/palette.rs                Befehlspalette (Strg K)
src/ui/controls.rs               Button, Field, Switch, Segmented, Tag
src/notes/tree.rs                NoteTree (Node/Tree), Operationen
src/notes/storage.rs             Ordner/Markdown auf der Platte, Watcher
src/views/sidebar.rs             Baum-View, Tastaturnavigation
src/views/statusbar.rs           Sync-Status, Zähler
src/views/settings.rs            Einstellungsdialog
src/views/hotkeys.rs             Hotkey-Übersicht (Strg /)
src/views/changes.rs             Änderungs-Panel (Modus Manuell)
src/views/onboarding.rs          Git-Onboarding
src/editor/buffer.rs             Textpuffer, Auswahl, Undo
src/editor/view.rs               Editor-View, EntityInputHandler
src/editor/markdown.rs           Markdown → gestylte Spans
src/editor/formula.rs            Formel-Engine (rein)
src/editor/table.rs              Tabellen-Element im Text
src/workspace/panes.rs           Pane-Baum für Splitview (rein) + PaneGroup-View
src/documents/pdf.rs             PDF laden, Seiten rendern, Textebene
src/documents/pptx.rs            PPTX: Folientext lesen, Konvertierung nach PDF
src/views/document.rs            Dokument-Ansicht mit Auswahl und Kopieren
src/git/auth.rs                  OAuth Device Flow, Schlüsselbund
src/git/sync.rs                  SyncPlan (rein) + git-CLI-Ausführung
docs/design/                     Design-System-Kopie (nur lesen)
```

Reihenfolge: Phase A (Task 1–4) Fundament, Phase B (Task 5–8) Tastatur, Menüs, Palette, Phase C (Task 9–12) Inhalt und Einstellungen, Phase D (Task 13–17) Git, Tabellen, Splitview, Dokumente (PDF/PowerPoint), Feinschliff. Task 15 und 16 hängen von Task 11 und 9 ab und laufen vor Task 17. Nachträge nach Feedback (2026-12-05): Task 18 (Papierkorb-Fix, Ordner-Symbol, Git-Statusfarbe) läuft direkt nach Task 10; Task 19 (Titelleiste) und Task 20 (Bewegung) laufen direkt nach Task 11; Task 21 (Versionen, Verlauf, Diff, Commit-Nachrichten) läuft direkt nach Task 13; Task 27 (Git-Gutter und Sync-Auslöser: Intervall, Beim Schließen) läuft direkt nach Task 21. Task 22 (Zusammenführen) ist ausdrücklich später und wird nicht umgesetzt. Weitere Nachträge nach Feedback (2026-12-05, später am Tag): Task 23 (Editor-Reife) und Task 24 (Slash-Befehle, Einfügen-Menü, Icons im Text) laufen direkt nach Task 11 und haben Vorrang vor Task 19; danach Task 25 (Tabs und Navigation) und Task 26 (Drag & Drop, vollständige Phosphor-Icon-Auswahl); erst dann Task 19, 20, 12, 13, 21, 14–17. Jeder Task endet mit lauffähigem, getestetem Stand.

---

### Task 1: Gerüst baut, testet und startet

**Files:**
- Modify: `Cargo.toml`
- Create: `rust-toolchain.toml`, `.github/workflows/ci.yml`, `src/app.rs`, `src/assets.rs`
- Modify: `src/main.rs`

**Interfaces:**
- Produces: `pub struct Staged` (Root-View, `impl Render`), `pub fn open_main_window(cx: &mut App)`, `pub struct Assets` (`impl AssetSource`, lädt aus eingebettetem `assets/`).

- [ ] **Step 1: Linux-Systempakete und Toolchain prüfen.** GPUI braucht unter Linux u. a. `libxkbcommon-dev`, `libwayland-dev`, `libxcb`-Pakete, `libvulkan`; Liste aus dem Zed-Repo `docs/src/development/linux.md` übernehmen und in `README.md` unter „Entwicklung“ eintragen. Run: `cargo --version` Expected: stable ≥ der von `rust-toolchain.toml` gepinnten Version.
- [ ] **Step 2: gpui auf einen festen Commit pinnen.** Aktuellen `main`-Commit des Zed-Repos als `rev = "<sha>"` in `Cargo.toml` setzen, Feature `test-support` unter `[dev-dependencies]` (`gpui = { git, rev, features = ["test-support"] }`). Alle weiteren Abhängigkeiten aus dem Tech Stack mit aktuellen Versionen eintragen.
- [ ] **Step 3: Failing Test** in `src/app.rs`:

```rust
#[gpui::test]
fn root_view_renders_sidebar_and_page(cx: &mut gpui::TestAppContext) {
    let window = cx.add_window(|_, cx| Staged::new(cx));
    window.update(cx, |staged, _, _| assert!(staged.sidebar_visible())).unwrap();
}
```

- [ ] **Step 4: Run** `cargo test root_view_renders` Expected: FAIL (`Staged::new` fehlt) oder erster Kompilierfehler; Kompilierfehler aus dem Gerüst (GPUI-API driftet) hier beheben.
- [ ] **Step 5: Implement** `Staged::new(cx) -> Self`, `sidebar_visible(&self) -> bool`; `open_main_window` aus dem Gerüst `main.rs` verschieben (Fenster 1100×720, Titel „Staged“). `Assets` mit `rust-embed` oder `include_dir!`.
- [ ] **Step 6: Run** `cargo test && cargo build` Expected: PASS. CI-Workflow führt `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` auf Linux aus.
- [ ] **Step 7: Commit** `git add -A && git commit -m "chore: pin gpui, test harness, CI"`

---

### Task 2: Theme, Schriften, Icons

**Files:**
- Create: `src/theme.rs`, `src/icons.rs`, `assets/fonts/` (Geist Mono, Geist Pixel 400, JetBrains Mono), `assets/icons/*.svg` (die in `phosphor-regular.json` benutzten Pfade, einzeln als SVG)
- Test: Tests in den Modulen

**Interfaces:**
- Consumes: `docs/design/tokens.json`.
- Produces:
  - `pub struct Theme { pub bg_canvas: Hsla, pub bg_sidebar: Hsla, pub bg_overlay: Hsla, pub bg_hover: Hsla, pub bg_active: Hsla, pub fg_default: Hsla, pub fg_muted: Hsla, pub border_default: Hsla, pub border_strong: Hsla, pub accent: Hsla, pub git_modified: Hsla, pub git_added: Hsla, pub git_deleted: Hsla, … }` (ein Feld pro Token aus `tokens.json`)
  - `impl Theme { pub fn light() -> Theme; pub fn dark() -> Theme; pub fn from_mode(mode: ThemeMode, system_dark: bool) -> Theme }`, `pub enum ThemeMode { System, Light, Dark }`
  - `pub struct FontFamilies { pub ui: SharedString, pub editor: SharedString, pub display: SharedString, pub mono: SharedString }` mit `FontFamilies::resolve(&self, installed: &dyn Fn(&str) -> bool) -> (FontFamilies, Vec<MissingFont>)` (ersetzt fehlende durch Standardstapel)
  - `pub struct TypeScale { pub body: Pixels, pub ui: Pixels, pub ui_small: Pixels, pub h1: Pixels, pub h2: Pixels, pub doc_title: Pixels }` mit `TypeScale::for_font_size(base: f32) -> TypeScale` (Basis 12..=18, proportional; `h2` nie unter 21)
  - `pub fn icon(name: &'static str) -> Icon` (`Icon::size(Pixels)`, `Icon::color(Hsla)`, Standardgröße 16, Farbe erbt)
  - `impl Global for ActiveTheme`; `cx.theme() -> &Theme` über Trait `ThemeExt`.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn dark_tokens_match_design_system() {
    let t = Theme::dark();
    assert_eq!(t.bg_canvas, rgb(0x121212).into());
    assert_eq!(t.bg_sidebar, rgb(0x181818).into());
    assert_eq!(t.fg_default, rgb(0xe6e6e6).into());
    assert_eq!(t.border_default, rgb(0x333333).into());
}
#[test] fn light_and_dark_define_every_token() { /* tokens.json: jeder Name hat beide Werte; Theme::light/dark liefern dieselben Feldnamen */ }
#[test] fn type_scale_never_sets_display_below_21() {
    for base in 12..=18 { assert!(TypeScale::for_font_size(base as f32).h2 >= px(21.)); }
}
#[test] fn missing_font_falls_back_and_is_reported() {
    let f = FontFamilies { ui: "Nope Sans".into(), ..FontFamilies::default() };
    let (resolved, missing) = f.resolve(&|n| n != "Nope Sans");
    assert_eq!(resolved.ui, FontFamilies::default().ui);
    assert_eq!(missing.len(), 1);
}
```

- [ ] **Step 2: Run** `cargo test theme::` Expected: FAIL (nicht definiert).
- [ ] **Step 3: Implement** `Theme` mit Werten aus `tokens.json` (Test `light_and_dark_define_every_token` liest die JSON per `include_str!`, sodass Drift auffällt). Schriften per `cx.text_system().add_fonts` aus `Assets` registrieren. Geist Pixel nie mit Gewicht ≠ 400 anfordern.
- [ ] **Step 4: Run** `cargo test theme:: icons::` Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: theme tokens, fonts, icons"`

---

### Task 3: Einstellungs-Schema und Schichten-Speicher

**Files:**
- Create: `src/settings/schema.rs`, `src/settings/store.rs`, `src/settings/mod.rs`
- Test: `src/settings/store.rs` (`#[cfg(test)]`), `tests/settings_files.rs`

**Interfaces:**
- Produces:
  - `pub enum Kind { Bool, Choice(&'static [(&'static str, &'static str)]), Int { min: i64, max: i64 }, Float { min: f64, max: f64 }, Font, Text, Path, Keybinding(&'static str /* action */) }`
  - `pub enum Scope { Syncable, DeviceOnly }`
  - `pub struct SettingDef { pub key: &'static str, pub category: &'static str, pub label: &'static str, pub help: &'static str, pub kind: Kind, pub default: toml::Value, pub scope: Scope, pub keywords: &'static [&'static str] }`
  - `pub static REGISTRY: &[SettingDef]` – die vollständige Liste (siehe Step 3)
  - `pub struct SettingsStore` mit `pub fn load(user_path: PathBuf, repo_path: Option<PathBuf>) -> (SettingsStore, Vec<SettingsNotice>)`, `get(&self, key: &str) -> &toml::Value`, `get_bool/get_i64/get_f64/get_str(&self, key) -> …`, `set(&mut self, key: &str, v: toml::Value) -> Result<(), SetError>` (validiert, klemmt Zahlen in Bereich, schreibt in die richtige Schicht), `reset(&mut self, key: &str)`, `source(&self, key: &str) -> Source` (`Default | User | Repo`), `reload(&mut self) -> Vec<SettingsNotice>`, `set_repo_sync(&mut self, mode: RepoSyncMode)`.
  - `pub enum SettingsNotice { InvalidFile { path: PathBuf, line: Option<usize>, message: String }, ClampedValue { key: String }, UnknownKeysKept(Vec<String>) }`

Auflösung: Standard < Nutzerdatei (`<config_dir>/staged/settings.toml`) < Repo-Datei (`<repo>/.staged/settings.toml`, nur wenn `git.settings_in_repo = true`, nur `Scope::Syncable`-Schlüssel). Schreiben: DeviceOnly immer in die Nutzerdatei, Syncable in die Repo-Datei, solange die Repo-Schicht aktiv ist. Schreiben per `toml_edit`, damit Kommentare und unbekannte Schlüssel erhalten bleiben; atomar (temporäre Datei + `rename`).

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn repo_layer_overrides_user_only_for_syncable_keys() { /* repo setzt appearance.theme=light und window.width=1 → theme light, window.width bleibt Nutzerwert */ }
#[test] fn set_clamps_out_of_range_and_reports() {
    // appearance.font_size Bereich 12..=18
    store.set("appearance.font_size", 40.into()).unwrap();
    assert_eq!(store.get_i64("appearance.font_size"), 18);
}
#[test] fn broken_toml_keeps_last_good_values_and_reports_line() {
    // Datei mit "theme = " (ungültig) → Notice::InvalidFile{line: Some(_)}, get() liefert Standard bzw. letzten gültigen Wert
}
#[test] fn unknown_keys_and_comments_survive_a_write() { /* Datei mit "# mein Kommentar" und future.key = 1; nach set() beides noch da */ }
#[test] fn secrets_are_never_writable() { assert!(REGISTRY.iter().all(|d| !d.key.contains("token") && !d.key.contains("password"))); }
#[test] fn every_definition_default_passes_its_own_validation() { for d in REGISTRY { assert!(validate(d, &d.default).is_ok(), "{}", d.key); } }
#[test] fn reload_after_own_write_reports_no_change() { /* set(); reload() → keine Änderungsliste (verhindert Schreibschleife) */ }
#[test] fn source_reports_repo_when_repo_layer_wins() { /* Source::Repo */ }
```

- [ ] **Step 2: Run** `cargo test settings::` Expected: FAIL.
- [ ] **Step 3: Implement.** `REGISTRY` enthält mindestens diese Kategorien und Schlüssel (alle mit Standardwert, `help`-Text und Suchbegriffen):
  - **Darstellung** `appearance.theme` (System/Hell/Dunkel), `appearance.font_ui|editor|display|mono`, `appearance.font_size` (12–18, 15), `appearance.line_spacing` (1.0–2.4, 1.6), `appearance.page_width` (480–1200, 720), `appearance.sidebar_width` (200–480, 272), `appearance.reduce_motion` (System/An/Aus), `appearance.accent` (nur als Wahl aus Paletten-Rampen, Standard blau).
  - **Editor** `editor.autosave_ms` (200–5000, 800), `editor.wrap` (Bool), `editor.tab_width` (2–8), `editor.list_continue` (Bool), `editor.spellcheck` (Bool), `editor.decimal_comma` (Bool, Standard an), `editor.formula_separator` (`;`/`,`).
  - **Menüs und Navigation** `menus.close_on_leave` (Bool, Standard aus), `menus.leave_grace_ms` (0–1500, 300), `menus.submenu_open_delay_ms` (0–600, 120), `menus.safe_triangle` (Bool, an), `menus.show_shortcuts` (Bool, an), `menus.type_ahead` (Bool, an), `menus.size` (Klein/Normal/Groß).
  - **Tastatur** `keys.chord_timeout_ms` (300–3000, 1000), `keys.vim_motions` (Bool, aus), plus pro Action ein Eintrag `keymap.<action>` (Kind `Keybinding`, erzeugt aus `ACTIONS`, Task 5).
  - **Baum und Dateien** `tree.sort` (Name/Geändert/Manuell), `tree.show_counts` (Bool), `files.root` (Pfad, DeviceOnly), `tree.confirm_delete` (Bool).
  - **Git und Sichern** `git.mode` (Automatisch/Manuell), `git.auto_interval_s` (5–600, 30), `git.conflict` (Beide behalten/Meine/Repo-Version/Nachfragen), `git.provider`, `git.repo_name`, `git.remote_visibility` (alles DeviceOnly außer `git.mode`, `git.conflict`, `git.auto_interval_s`), `git.settings_in_repo` (Bool, aus, DeviceOnly).
  - **Fenster** `window.width|height|maximized` (DeviceOnly).
  Validierung klemmt Zahlen, lehnt unbekannte `Choice`-Werte ab (Notice, Standard bleibt). Datei-Watcher (`notify`) wird in `Task 12` an die UI gehängt; hier nur `reload()`.
- [ ] **Step 4: Run** `cargo test settings::` Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: layered settings store with schema"`

---

### Task 4: Repo-Schicht, Aktivieren/Deaktivieren, Datei-Watcher

**Files:**
- Create: `src/settings/repo_sync.rs`
- Test: `tests/settings_repo_sync.rs`

**Interfaces:**
- Consumes: `SettingsStore` (Task 3).
- Produces:
  - `pub enum RepoSyncMode { Off, On }`
  - `pub struct RepoSyncPlan { pub will_write: Vec<String> /* Schlüssel */, pub repo_file_exists: bool, pub differing: Vec<(String, toml::Value, toml::Value)> /* Schlüssel, Nutzer, Repo */ }`
  - `pub fn plan_enable(store: &SettingsStore) -> RepoSyncPlan`
  - `pub enum EnableChoice { UploadMine, AdoptRepo }`; `pub fn enable(store: &mut SettingsStore, choice: EnableChoice) -> Result<()>`; `pub fn disable(store: &mut SettingsStore, keep_copy: bool)`
  - `pub fn watch(paths: Vec<PathBuf>, on_change: impl Fn() + Send + 'static) -> Watcher` (entprellt 150 ms, ignoriert eigene Schreibvorgänge anhand Inhaltshash)

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn enable_with_existing_repo_file_lists_differences_first() { /* plan_enable.differing nicht leer, nichts geschrieben bevor enable() */ }
#[test] fn upload_mine_writes_only_syncable_keys() { /* Repo-Datei enthält kein window.* und kein files.root */ }
#[test] fn adopt_repo_keeps_device_only_values_local() { }
#[test] fn disable_keep_copy_leaves_values_in_user_file_and_removes_repo_layer() { }
#[test] fn external_change_to_repo_file_triggers_exactly_one_reload() { /* Datei zweimal schnell schreiben → ein Callback */ }
#[test] fn own_write_does_not_trigger_reload() { }
```

- [ ] **Step 2: Run** `cargo test --test settings_repo_sync` Expected: FAIL.
- [ ] **Step 3: Implement** wie in den Signaturen; `.staged/settings.toml` beginnt mit einem Kommentar „Von Staged verwaltet. Geräte-spezifisches steht hier nicht.“ Die Datei ist normaler Repo-Inhalt und wird vom Sync (Task 13) mitgenommen.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: optional settings storage in user repo"`

---

### Task 5: Actions, Registry, Keymap

**Files:**
- Create: `src/actions.rs`, `src/keymap.rs`
- Test: in den Modulen

**Interfaces:**
- Consumes: `SettingsStore` (Tastenkürzel-Overrides `keymap.<action>`).
- Produces:
  - `pub struct ActionInfo { pub id: &'static str, pub label: &'static str, pub category: &'static str, pub default_keys: &'static [&'static str] /* z. B. "ctrl-k" */, pub context: Option<&'static str>, pub in_palette: bool, pub keywords: &'static [&'static str] }`
  - `pub static ACTIONS: &[ActionInfo]` und GPUI-`actions!`-Definitionen; mindestens: `OpenPalette (ctrl-k)`, `ShowHotkeys (ctrl-/)`, `OpenSettings (ctrl-,)`, `QuickOpen (ctrl-p)`, `NewNote (ctrl-n)`, `NewTree (ctrl-shift-n)`, `ToggleSidebar (ctrl-b)`, `SplitRight (ctrl-\)`, `SplitDown (ctrl-shift-\)`, `FocusNextPane (ctrl-2)`, `ClosePane (ctrl-w)`, `ImportDocument (ctrl-shift-i)`, `CopyPageText`, `CopyAllText`, `ZoomIn/ZoomOut/FitWidth`, `FocusSidebar (ctrl-0)`, `FocusEditor (ctrl-1)`, `ShowContextMenu (shift-f10)`, `GoBack (alt-left)`, `GoForward (alt-right)`, `SyncNow (ctrl-shift-s)`, `ToggleChanges`, `Rename (f2)`, `Delete (delete)`, plus Menü-Actions `menu::SelectNext|SelectPrev|Open|Close|Confirm`.
  - `pub fn build_keymap(overrides: &dyn Fn(&str) -> Option<String>) -> (Vec<KeyBinding>, Vec<Conflict>)`
  - `pub struct Conflict { pub keys: String, pub actions: Vec<&'static str>, pub context: Option<&'static str> }`
  - `pub fn format_keys(keys: &str, mac: bool) -> String` (z. B. `ctrl-shift-s` → „Strg Umschalt S“ bzw. `⌘⇧S`)

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn default_keymap_has_no_conflicts() { assert!(build_keymap(&|_| None).1.is_empty()); }
#[test] fn override_replaces_default_and_reports_conflict_with_existing() {
    let (_, c) = build_keymap(&|a| (a == "NewNote").then(|| "ctrl-k".into()));
    assert_eq!(c[0].keys, "ctrl-k"); assert!(c[0].actions.contains(&"OpenPalette"));
}
#[test] fn every_action_is_reachable_via_palette_or_flagged() { /* in_palette=false nur für menu::* */ }
#[test] fn format_keys_german_labels() { assert_eq!(format_keys("ctrl-shift-s", false), "Strg Umschalt S"); }
```

- [ ] **Step 2: Run** `cargo test actions:: keymap::` Expected: FAIL.
- [ ] **Step 3: Implement.** Reine Zeichenkettenlogik für Konflikte (Kontext-bewusst: gleiche Tasten in verschiedenen Kontexten sind kein Konflikt). Tasten ohne Modifikator (z. B. `g s`) feuern nie in Textfeldern oder Tabellen (Kontext `!Editing`). Ein-Buchstaben-Folgen („Chords“) nutzen `keys.chord_timeout_ms`.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: action registry and keymap with conflict detection"`

---

### Task 6: Overlay-Platzierung und Fokus-Rückgabe

**Files:**
- Create: `src/ui/overlay.rs`, `src/ui/mod.rs`
- Test: `src/ui/overlay.rs`

**Interfaces:**
- Produces:
  - `pub struct Placement { pub origin: Point<Pixels>, pub size: Size<Pixels>, pub flipped_x: bool, pub flipped_y: bool, pub scrolls: bool }`
  - `pub fn place(anchor: Bounds<Pixels>, desired: Size<Pixels>, window: Bounds<Pixels>, side: Side, margin: Pixels) -> Placement` (bevorzugt `side`; klappt zur Gegenseite, wenn dort mehr Platz ist; begrenzt Größe auf `window − 2·margin` und setzt `scrolls`; Submenüs: `Side::Right` fällt auf links zurück)
  - `pub fn place_at_point(point: Point<Pixels>, desired: Size<Pixels>, window: Bounds<Pixels>, margin: Pixels) -> Placement` (Kontextmenü an Mauspunkt oder Textcursor)
  - `pub struct OverlayStack` (`push(entity, restore_focus: FocusHandle)`, `pop(window, cx)` gibt Fokus an `restore_focus` zurück; `Esc` schließt nur das oberste; Klick außerhalb schließt das oberste)

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn menu_flips_up_when_no_room_below() { /* Anker 20 px über Fensterunterkante → flipped_y */ }
#[test] fn menu_larger_than_window_is_clamped_and_scrolls() { /* desired 900 hoch, Fenster 300 → size.height == 300 - 2*margin, scrolls */ }
#[test] fn submenu_falls_back_to_left_at_right_edge() { }
#[test] fn point_menu_never_leaves_window_even_in_corner() { /* alle vier Ecken */ }
#[gpui::test] fn esc_closes_only_topmost_and_restores_focus(cx: &mut TestAppContext) { }
```

- [ ] **Step 2: Run** `cargo test ui::overlay` Expected: FAIL.
- [ ] **Step 3: Implement** reine Funktionen `place`/`place_at_point` (Geometrie, kein GPUI-Zustand); `OverlayStack` als Entity. Overlays rendern mit `deferred(anchored())`, `shadow-popover`, `bg-overlay`, 1 px `border-default`.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: overlay placement and focus restore"`

---

### Task 7: Menü, das man immer erreicht

Kern der Nutzererfahrung. Zustandsmaschine rein, View dünn.

**Files:**
- Create: `src/ui/menu.rs`
- Test: `src/ui/menu.rs`

**Interfaces:**
- Consumes: `place` (Task 6), `ACTIONS`, `format_keys` (Task 5), `SettingsStore` Schlüssel `menus.*` (Task 3).
- Produces:
  - `pub enum MenuItem { Action { action: &'static str, label: SharedString, icon: Option<&'static str>, keys: Option<String>, disabled: Option<SharedString> }, Submenu { label: SharedString, icon: Option<&'static str>, items: Vec<MenuItem> }, Separator, Heading(SharedString) }` (deaktivierte Einträge nennen immer den Grund als Text)
  - `pub struct MenuModel` mit `new(items: Vec<MenuItem>, opts: MenuOptions) -> Self`, `handle(&mut self, ev: MenuEvent, now: Instant) -> Vec<MenuEffect>`, `highlighted_path(&self) -> &[usize]`
  - `pub enum MenuEvent { Next, Prev, First, Last, OpenSubmenu, CloseSubmenu, Confirm, Escape, Char(char), PointerEnter(Vec<usize>), PointerMove(Point<Pixels>), PointerLeaveMenu, Tick }`
  - `pub enum MenuEffect { Highlight(Vec<usize>), OpenSub(Vec<usize>), CloseSub(usize), Run(&'static str), Dismiss, ScheduleTick(Duration) }`
  - `pub struct MenuOptions { pub close_on_leave: bool, pub leave_grace: Duration, pub submenu_delay: Duration, pub safe_triangle: bool, pub type_ahead: bool }`
  - `pub fn in_safe_triangle(pointer_prev: Point<Pixels>, pointer: Point<Pixels>, submenu: Bounds<Pixels>) -> bool` (Dreieck aus vorheriger Mausposition und den zwei nahen Ecken des Untermenüs)
  - `pub struct MenuView` (`Entity`, `impl Render`, `Focusable`; öffnet mit Fokus auf dem ersten aktiven Eintrag).

Verhalten (jede Zeile ein Test): Pfeil auf/ab überspringt Trenner, Überschriften und deaktivierte Einträge und läuft um; `→` öffnet Untermenü, `←` schließt es und fokussiert den Elterneintrag; `Home/End`; Buchstabe springt per Type-ahead (Puffer 800 ms); `Enter`/`Leertaste` führt aus; `Esc` schließt nur eine Ebene; Mausbewegung hebt hervor, Untermenü öffnet nach `submenu_delay`, öffnet sofort bei Klick oder `→`; solange der Zeiger im Safe-Triangle liegt, wird das offene Untermenü nicht gewechselt; `PointerLeaveMenu` tut nichts, wenn `close_on_leave` aus ist (Standard), sonst `Dismiss` nach `leave_grace`, und Rückkehr in die Grace-Zeit bricht das Schließen ab; Tastatur und Maus mischen sich ohne Springen (Hervorhebung folgt dem zuletzt benutzten Gerät); Klick daneben schließt (Overlay), Fokus kehrt zurück.

- [ ] **Step 1: Write failing tests** (Auszug, jede Verhaltenszeile oben bekommt einen):

```rust
#[test] fn down_skips_separators_headings_and_disabled_and_wraps() { }
#[test] fn right_opens_submenu_and_left_returns_focus_to_parent() { }
#[test] fn diagonal_move_through_safe_triangle_keeps_submenu_open() {
    let sub = Bounds::new(point(px(200.), px(0.)), size(px(150.), px(200.)));
    assert!(in_safe_triangle(point(px(100.), px(10.)), point(px(180.), px(40.)), sub));
    assert!(!in_safe_triangle(point(px(100.), px(10.)), point(px(100.), px(150.)), sub));
}
#[test] fn pointer_leaving_does_not_close_by_default() {
    let fx = m.handle(MenuEvent::PointerLeaveMenu, t0);
    assert!(!fx.contains(&MenuEffect::Dismiss));
}
#[test] fn pointer_leave_with_close_on_leave_dismisses_after_grace_and_cancels_on_return() { }
#[test] fn type_ahead_jumps_to_matching_label_and_ignores_disabled() { }
#[test] fn disabled_item_never_runs_and_has_reason() { }
#[gpui::test] fn menu_opens_with_focus_and_escape_restores_focus_to_opener(cx: &mut TestAppContext) { }
```

- [ ] **Step 2: Run** `cargo test ui::menu` Expected: FAIL.
- [ ] **Step 3: Implement** `MenuModel` als reine Zustandsmaschine (Zeit wird als Parameter hereingegeben, keine Uhr im Modell). View: Zeile `row-h` 28, Icon 16, Kürzel rechts in `mono`/`fg-muted`, Pfeil bei Untermenü; Hervorhebung `bg-hover`; Menüs sitzen in einem `OverlayStack`. Trefferzone jeder Zeile reicht über die volle Menübreite; zwischen Menü und Untermenü liegt ein unsichtbarer Hover-Steg (Brücke) in Spaltenbreite, damit kein Totraum entsteht.
- [ ] **Step 4: Run** `cargo test ui::menu` Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: menu with safe triangle, type-ahead, keyboard model"`

---

### Task 8: Kontextmenü überall und Befehlspalette

**Files:**
- Create: `src/ui/context_menu.rs`, `src/ui/palette.rs`, `src/ui/controls.rs`
- Test: in den Modulen

**Interfaces:**
- Consumes: `MenuView`, `MenuItem` (Task 7), `ACTIONS` (Task 5), `SettingsStore`/`REGISTRY` (Task 3).
- Produces:
  - `pub trait ContextMenuProvider { fn context_menu(&self, target: &dyn Any, cx: &App) -> Vec<MenuItem>; }`
  - `pub fn with_context_menu<E: InteractiveElement>(el: E, id: impl Into<ElementId>, provider: WeakEntity<impl ContextMenuProvider>, target: impl Fn() -> Box<dyn Any>) -> E` (Rechtsklick, `Shift+F10` und Menü-Taste öffnen am Mauspunkt bzw. an der fokussierten Zeile; jeder Provider hängt am Ende die Einträge „Befehle durchsuchen…“ (öffnet Palette, vorbefüllt mit dem Zielnamen) und „Einstellungen dazu…“ an)
  - `pub struct PaletteItem { pub id: String, pub kind: PaletteKind /* Action | Setting | Note | Heading */, pub label: String, pub detail: String, pub keys: Option<String> }`
  - `pub fn rank(query: &str, items: &[PaletteItem], recent: &[String]) -> Vec<(usize, Vec<usize> /* Trefferpositionen */)>` (Fuzzy; Präfixe `>` nur Befehle, `@` Einstellungen, `#` Überschriften der Notiz, `/` Notizen; ohne Präfix alles gemischt, zuletzt benutzte zuerst bei leerer Eingabe)
  - `pub struct Palette` View: öffnet mit `ctrl-k`, `Esc` schließt, `↑↓` wählt, `Enter` führt aus, `Tab` wechselt den Filter; zeigt das Kürzel jeder Aktion; Einstellungen springen direkt zur Zeile im Einstellungsdialog.
  - `controls.rs`: `button()`, `field()`, `switch()`, `segmented()`, `tag()` nach Design System (Höhe 30, Fokusring, `border-strong`).

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn rank_prefers_prefix_and_word_start_over_substring() { }
#[test] fn prefix_filters_limit_kind() { assert!(rank("@schrift", &items, &[]).iter().all(|(i,_)| items[*i].kind == PaletteKind::Setting)); }
#[test] fn empty_query_lists_recent_first() { }
#[test] fn every_registry_setting_and_palette_action_is_findable_by_label() { /* Schleife über REGISTRY und ACTIONS.in_palette */ }
#[gpui::test] fn shift_f10_opens_context_menu_on_focused_tree_row(cx: &mut TestAppContext) { }
#[gpui::test] fn context_menu_always_ends_with_search_commands_entry(cx: &mut TestAppContext) { }
#[gpui::test] fn ctrl_k_opens_palette_from_inside_settings_dialog(cx: &mut TestAppContext) { /* auch aus Dialog erreichbar, Esc kehrt in den Dialog zurück */ }
```

- [ ] **Step 2: Run** `cargo test ui::` Expected: FAIL.
- [ ] **Step 3: Implement.** `rank` per `fuzzy-matcher` (Skim), Treffer-Hervorhebung in `accent`. Die Palette ist der Rettungsanker: sie öffnet aus jedem Kontext (auch Dialoge, Texteingaben), `Esc` gibt den Fokus dorthin zurück, wo der Nutzer war.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: context menus everywhere and command palette"`

---

### Task 9: Notizbaum, Speicher, Seitenleiste

**Files:**
- Create: `src/notes/tree.rs`, `src/notes/storage.rs`, `src/views/sidebar.rs`
- Test: `src/notes/*`, `tests/storage.rs`

**Interfaces:**
- Produces:
  - `pub enum NodeKind { Node, Tree }`; `pub struct Entry { pub id: EntryId, pub kind: NodeKind, pub title: String, pub icon: Option<IconChoice>, pub children: Vec<EntryId>, pub path: PathBuf }`
  - `pub struct NoteTree` mit `load(root: &Path) -> Result<NoteTree>`, `create(&mut self, parent: EntryId, kind: NodeKind, title: &str) -> Result<EntryId>`, `rename`, `move_to(id, new_parent, index)`, `delete(id)` (Papierkorb des Betriebssystems, nie hartes Löschen), `children(id)`, `find(path)`.
  - `pub fn watch_root(root: PathBuf, on_change: impl Fn(Vec<FsChange>)) -> Watcher` (erkennt manuelle Änderungen)
  - `SidebarView`: Baum mit Führungslinien (13 px Einzug, 1 px `border-default`), Node mit 9-px-Kreis (gefüllt `accent` wenn offen), Tree mit `git-branch`-Icon, Pfeil und Anzahl; Klick auf Tree klappt nur auf/zu. Tastatur: `↑↓` bewegen, `→/←` auf-/zuklappen und in/aus Kinder, `Enter` öffnet, `F2` umbenennen, `Entf` löschen (mit Rückgängig statt Dialog, wenn `tree.confirm_delete` aus), `Strg+↑/↓` verschieben, Tippen springt per Type-ahead. Rechtsklick und `Shift+F10`: Menü mit Neu, Umbenennen, Icon wählen, Verschieben, Duplizieren, Im Dateimanager zeigen, Eigenschaften.
  - Breadcrumb im Kopf der Seite (jeder Pfadteil klickbar und öffnet dessen Geschwister als Menü): so kommt man von jeder Notiz aus zu jedem Ort, ohne die Seitenleiste zu benutzen.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn load_maps_folders_to_trees_and_md_files_to_nodes() { }
#[test] fn rename_moves_file_and_keeps_children() { }
#[test] fn delete_goes_to_trash_and_can_be_undone() { }
#[test] fn external_new_file_appears_in_tree_without_reload() { /* watcher */ }
#[test] fn title_collision_gets_numeric_suffix() { assert_eq!(unique_name("Notiz", &["Notiz"]), "Notiz 2"); }
#[test] fn non_utf8_and_hidden_dirs_are_skipped_not_fatal() { /* .git, .staged, Binärdateien */ }
#[gpui::test] fn arrow_right_on_closed_tree_opens_then_moves_to_first_child(cx: &mut TestAppContext) { }
#[gpui::test] fn click_on_tree_toggles_and_does_not_open_a_page(cx: &mut TestAppContext) { }
```

- [ ] **Step 2: Run** `cargo test notes:: storage` Expected: FAIL.
- [ ] **Step 3: Implement.** `.git` und `.staged` werden nie als Einträge gezeigt. Dateinamen: Titel ↔ Dateiname mit Normalisierung, Originaltitel in Front-Matter, wenn sie abweichen.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: note tree, storage and sidebar"`

---

### Task 10: Editor-Kern

**Files:**
- Create: `src/editor/buffer.rs`, `src/editor/view.rs`, `src/editor/markdown.rs`
- Test: in den Modulen

**Interfaces:**
- Produces:
  - `pub struct Buffer` (ropey) mit `insert(&mut self, at: usize, text: &str)`, `delete(&mut self, range: Range<usize>)`, `selection() -> Selection`, `undo()/redo()` (gruppiert nach Tippen-Pausen), `text() -> String`, `line_count()`.
  - `pub fn style_spans(text: &str) -> Vec<StyledSpan>` (Überschriften h1–h3, Fett, Kursiv, Inline-Code, Links, Listen, Codeblöcke, Zitate)
  - `pub fn continue_list(line: &str) -> Option<String>` (Enter in Listenzeile setzt Liste fort, leere Listenzeile beendet sie)
  - `EditorView` implementiert `EntityInputHandler` (IME, Zwischenablage, Mehrfachklick, Cursor-Bewegung wortweise `Strg+←/→`, `Strg+Z/Y`), eigener Text läuft in einem durchgehenden Fluss (keine Blöcke), Textspalte höchstens `appearance.page_width`, Zeilenabstand `appearance.line_spacing`, Autosave nach `editor.autosave_ms` Stille.
  - Ereignis `EditorEvent::Changed { path: PathBuf }` für den Sync (Task 13).

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn undo_groups_typing_and_restores_selection() { }
#[test] fn insert_handles_multibyte_and_emoji_boundaries() { /* "ä😀" Einfügen/Löschen in der Mitte */ }
#[test] fn style_spans_marks_heading_bold_and_code() { }
#[test] fn unterminated_code_fence_does_not_swallow_rest_as_panic() { /* offener ``` am Dateiende */ }
#[test] fn continue_list_numbers_and_ends_on_empty_item() { assert_eq!(continue_list("2. a").as_deref(), Some("3. ")); assert_eq!(continue_list("- "), None); }
#[test] fn very_long_line_and_empty_file_render_without_panic() { }
#[gpui::test] fn autosave_fires_once_after_quiet_period(cx: &mut TestAppContext) { }
```

- [ ] **Step 2: Run** `cargo test editor::` Expected: FAIL.
- [ ] **Step 3: Implement.** Für den Eingabe-Handler dem GPUI-Beispiel `examples/input.rs` im gepinnten Zed-Commit folgen. Datei-Schreiben atomar. Ungespeicherte Änderung bei externem Datei-Update: Konfliktbanner mit „Meine behalten / Neu laden / Beide behalten“ (kein stilles Überschreiben).
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: editor core with markdown styling"`

---

### Task 11: Workspace, Statusleiste, Navigation, Hotkey-Übersicht

**Files:**
- Modify: `src/app.rs`
- Create: `src/views/statusbar.rs`, `src/views/hotkeys.rs`
- Test: `src/app.rs`

**Interfaces:**
- Consumes: Tasks 5–10.
- Produces:
  - `Workspace` mit Verlauf (`GoBack/GoForward`), Zuletzt-offen, Fokus-Ringwechsel `F6` (Seitenleiste → Editor → Statusleiste), Seitenleiste ein/aus mit `ctrl-b` (merkt Breite), Fenstergröße und -zustand werden in `window.*` gespeichert.
  - `StatusBar`: links Sync-Status in Worten („Gesichert“, „Sichert…“, „3 nicht gesichert“, „Offline“, „Konflikt“, jeweils mit Klick → passende Aktion), rechts Wortzahl.
  - `HotkeySheet` (`ctrl-/`): durchsuchbare Liste aller `ACTIONS` mit aktuellem Kürzel (inkl. Overrides), gruppiert nach `category`; Klick auf ein Kürzel springt zur Einstellung `keymap.<action>`.
  - Jeder Fehler wird als Meldung am unteren Rand mit Handlung gezeigt („Notiz konnte nicht gespeichert werden. Erneut versuchen / Ordner öffnen“), nie nur im Log.

- [ ] **Step 1: Write failing tests**

```rust
#[gpui::test] fn f6_cycles_focus_sidebar_editor_statusbar(cx: &mut TestAppContext) { }
#[gpui::test] fn alt_left_returns_to_previous_note_and_cursor(cx: &mut TestAppContext) { }
#[gpui::test] fn hotkey_sheet_lists_every_action_with_override_applied(cx: &mut TestAppContext) { }
#[gpui::test] fn every_workspace_action_has_a_keyboard_path_without_mouse(cx: &mut TestAppContext) { /* simulate_keystrokes: Notiz anlegen, tippen, umbenennen, Einstellungen öffnen, Palette */ }
```

- [ ] **Step 2: Run** `cargo test app::` Expected: FAIL.
- [ ] **Step 3: Implement** gemäß Signaturen; `focus_next/focus_prev` über `FocusHandle`-Ring.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: workspace navigation, status bar, hotkey sheet"`

---

### Task 12: Einstellungsdialog

**Files:**
- Create: `src/views/settings.rs`
- Test: `src/views/settings.rs`

**Interfaces:**
- Consumes: `REGISTRY`, `SettingsStore` (Task 3), `RepoSyncPlan` (Task 4), Controls (Task 8).
- Produces:
  - `SettingsView` (Dialog, öffnet mit `ctrl-,`, Esc schließt; links Kategorien, oben ein Suchfeld das Label, Hilfetext und Suchbegriffe durchsucht und Treffer über alle Kategorien zeigt, rechts Zeilen aus Beschriftung und Steuerung).
  - `pub fn open_settings_at(key: &str, cx: &mut App)` (Deep-Link: Palette, Kontextmenü, Hotkey-Übersicht und Menü-Einträge springen direkt zur Zeile, die kurz hervorgehoben wird).
  - Jede Zeile: Steuerung nach `Kind`, Vorschau in der gewählten Schrift, Herkunftsmarke („Standard“, „Meine“, „Aus Repo“), Ghost-Button „Zurücksetzen“ (nur sichtbar wenn ≠ Standard), Warnung bei fehlender Schrift mit Handlung.
  - Schrift-Liste zeigt jeden Namen in der eigenen Schrift, „Standard“ oben.
  - Kategorie „Tastatur“: Tastenkürzel aufnehmen (Taste drücken), Konflikt sofort anzeigen mit Auswahl „Tauschen / Abbrechen“; „Alle zurücksetzen“ pro Kategorie.
  - Kategorie „Git und Sichern“: Schalter „Einstellungen im Repo speichern“ öffnet erst einen Dialog mit `RepoSyncPlan` (was geschrieben wird, Unterschiede) und die Wahl „Meine hochladen / Repo übernehmen“; Zeilen, die im Repo liegen, tragen die Marke „Im Repo“.
  - Kategorie „Erweitert“: Einstellungsdatei im Dateimanager zeigen, Datei neu laden, alles zurücksetzen (mit Bestätigung).
  - Fehlerbanner oben, wenn `SettingsNotice::InvalidFile` vorliegt, mit Zeilennummer und „Datei öffnen“.
  - Der Dialog verdeckt nie die Palette und lässt `ctrl-k` durch.

- [ ] **Step 1: Write failing tests**

```rust
#[gpui::test] fn change_applies_immediately_and_reset_restores_default(cx: &mut TestAppContext) { }
#[gpui::test] fn search_finds_setting_by_keyword_across_categories(cx: &mut TestAppContext) { /* "Hover" findet menus.submenu_open_delay_ms */ }
#[gpui::test] fn open_settings_at_scrolls_to_and_highlights_row(cx: &mut TestAppContext) { }
#[gpui::test] fn recording_a_conflicting_shortcut_offers_swap_without_applying(cx: &mut TestAppContext) { }
#[gpui::test] fn enabling_repo_storage_shows_plan_before_writing(cx: &mut TestAppContext) { }
#[gpui::test] fn missing_font_shows_warning_and_text_stays_visible(cx: &mut TestAppContext) { }
#[gpui::test] fn every_registry_entry_has_a_control_row(cx: &mut TestAppContext) { /* Dialog rendert alle Defs ohne Panic */ }
```

- [ ] **Step 2: Run** `cargo test views::settings` Expected: FAIL.
- [ ] **Step 3: Implement.** Datei-Watcher (Task 4) ruft `store.reload()` und aktualisiert offene Ansicht; Theme, Schriften, Seitenbreite und Menü-Optionen werden aus dem Store als `Global` verteilt, sodass Änderungen live wirken.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: detailed settings dialog with repo storage"`

---

### Task 13: Git-Anmeldung, Onboarding und Sync

**Files:**
- Create: `src/git/auth.rs`, `src/git/sync.rs`, `src/views/onboarding.rs`, `src/views/changes.rs`
- Test: `src/git/sync.rs`, `tests/git_sync.rs` (echtes Temp-Repo mit lokalem „Remote“)

**Interfaces:**
- Produces:
  - `pub enum Provider { GitHub, GitLab }`; `pub fn start_device_flow(p: Provider) -> Result<DeviceCode { user_code: String, verification_uri: String, interval: u64 }>`; `pub fn poll_device_flow(p: Provider, code: &DeviceCode) -> Result<Token>`; `pub fn store_token(p: Provider, t: &Token)`, `load_token`, `delete_token` (Schlüsselbund).
  - `pub fn create_repo(p: Provider, token: &Token, name: &str, private: bool) -> Result<RemoteRepo>`; `pub fn list_repos(...)`; `pub fn is_name_taken(...)`; `pub fn slug_repo_name(input: &str) -> String` („Mein Studium“ → `mein-studium`).
  - `pub enum SyncAction { Commit { paths: Vec<PathBuf> }, Pull, Push, KeepBothCopy { path: PathBuf }, AskUser { path: PathBuf }, UseMine(PathBuf), UseTheirs(PathBuf) }`; `pub fn plan_sync(local: &RepoState, remote: &RemoteState, mode: GitMode, conflict: ConflictPolicy) -> Vec<SyncAction>` (rein); `pub fn run(actions: &[SyncAction], repo: &Path) -> Result<SyncReport>` (git-CLI); `SyncReport { synced: usize, conflicts: Vec<PathBuf>, offline: bool }`.
  - Sync läuft im Hintergrund nach `git.auto_interval_s` und nach `EditorEvent::Changed` mit Entprellung, nie im UI-Thread, blockiert Tippen nie; Offline ist ein Zustand, kein Fehler, und holt nach.
  - `OnboardingView`: Schritte Anmelden → Repo (Vorschlag „notizen“, Namenskonflikt wird live gemeldet, Standard privat, „Vorhandenes Repo nehmen“) → Fertig; Abbrechen jederzeit, App bleibt lokal nutzbar.
  - `ChangesPanel` (nur Modus „Manuell“): Dateiliste mit M/A/D, Diff, Beschreibung, „Sichern“, Verlauf, von außen geholte Änderungen.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn default_policy_keeps_both_on_conflict() {
    let a = plan_sync(&state_with_conflict("a.md"), &remote(), GitMode::Auto, ConflictPolicy::KeepBoth);
    assert!(a.contains(&SyncAction::KeepBothCopy { path: "a.md".into() }));
}
#[test] fn manual_mode_never_commits_by_itself() { assert!(!plan_sync(&dirty(), &remote(), GitMode::Manual, ConflictPolicy::KeepBoth).iter().any(|a| matches!(a, SyncAction::Commit{..}))); }
#[test] fn repo_name_slug_handles_umlauts_and_spaces() { assert_eq!(slug_repo_name("Mein Größtes Studium"), "mein-groesstes-studium"); }
#[test] fn settings_file_in_repo_is_included_in_sync_paths() { /* .staged/settings.toml wird mitgenommen */ }
#[test] fn token_never_appears_in_any_file_under_repo_or_config() { }
#[test] fn two_clones_converge_after_edit_on_each_side(/* tests/git_sync.rs, lokales bare-Repo */) { }
#[test] fn offline_remote_yields_offline_report_not_error() { }
#[test] fn external_manual_commit_in_repo_is_pulled_into_tree() { }
```

- [ ] **Step 2: Run** `cargo test git:: --test git_sync` Expected: FAIL.
- [ ] **Step 3: Implement.** Device Flow braucht keinen lokalen Redirect-Server. OAuth-Client-IDs liegen als Konstanten, Scopes minimal (GitHub `repo`, GitLab `api`). Netzwerkaufrufe mit Zeitlimit 10 s. `git` fehlt → verständliche Meldung mit Installationshinweis.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: git login, onboarding and background sync"`

---

### Task 14: Tabellen mit Formeln

**Files:**
- Create: `src/editor/formula.rs`, `src/editor/table.rs`
- Test: `src/editor/formula.rs`

**Interfaces:**
- Produces:
  - `pub enum Value { Num(f64), Text(String), Bool(bool), Empty, Error(FormulaError) }`
  - `pub fn evaluate(cell: &str, sheet: &dyn Fn(CellRef) -> Value, opts: FormulaOpts) -> Value` (Operatoren `+ - * / ^ %`, Vergleiche, Zellen `A1`, Bereiche `A1:B5`, `$`-Anker; Funktionen mindestens `SUM AVG MIN MAX COUNT IF ROUND ABS CONCAT`; Argumenttrenner und Dezimalzeichen nach `editor.formula_separator` und `editor.decimal_comma`)
  - `pub struct Sheet { … }` mit `set(&mut self, cell: CellRef, raw: &str)`, `value(&self, cell: CellRef) -> Value`, Abhängigkeitsgraph, Zirkelbezug → `FormulaError::Circular` (kein Absturz, kein Hängen)
  - `table.rs`: Markdown-Pipe-Tabelle als Element im Fließtext; Zellbearbeitung per Tastatur (`Tab`, `Enter`, Pfeile, `F2`), Kontextmenü (Zeile/Spalte einfügen, löschen, sortieren), Formeln werden als `=…` im Markdown gespeichert.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn sum_range_with_semicolon_and_decimal_comma() { /* "=SUMME(A1:A3;2,5)" bzw. englisch SUM */ }
#[test] fn circular_reference_yields_error_not_hang() { /* A1 = B1, B1 = A1 */ }
#[test] fn division_by_zero_and_bad_ref_are_errors_not_panics() { }
#[test] fn editing_a_cell_recomputes_dependents_only() { }
#[test] fn empty_and_text_cells_in_sum_are_ignored() { }
#[test] fn table_roundtrips_through_markdown_with_formulas_intact() { }
#[test] fn huge_range_is_capped_without_freezing() { /* A1:ZZ99999 */ }
```

- [ ] **Step 2: Run** `cargo test editor::formula editor::table` Expected: FAIL.
- [ ] **Step 3: Implement.** Eigener kleiner Parser (Pratt), keine Evaluierung von Code. Vorlage für Verhalten: `components/lib/sheet.js` im Design System (Funktionsnamen deutsch und englisch).
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: formula engine and table element"`

---

### Task 15: Splitview und Seitenleiste ein-/ausblenden

**Files:**
- Create: `src/workspace/panes.rs`
- Modify: `src/app.rs`, `src/views/sidebar.rs`, `src/settings/schema.rs`
- Test: `src/workspace/panes.rs`, `src/app.rs`

**Interfaces:**
- Consumes: `Workspace` (Task 11), `OverlayStack` (Task 6), Actions (Task 5).
- Produces:
  - `pub enum PaneNode { Leaf(PaneId), Split { axis: Axis, ratio: f32, a: Box<PaneNode>, b: Box<PaneNode> } }`
  - `pub struct PaneTree` mit `split(&mut self, pane: PaneId, axis: Axis) -> PaneId` (neue Seite zeigt dieselbe Notiz), `close(&mut self, pane: PaneId) -> Option<PaneId>` (liefert die Seite, die den Fokus erbt), `resize(&mut self, split_path: &[bool], ratio: f32)` (klemmt auf 0,15..=0,85), `neighbors(&self, pane: PaneId, dir: Direction) -> Option<PaneId>`, `leaves(&self) -> Vec<PaneId>`, `fn collapse_below(&mut self, total: Pixels, min_pane: Pixels)`.
  - Drag einer Notiz aus der Seitenleiste auf den Rand einer Seite teilt dort; „In geteilter Ansicht öffnen“ steht in Kontextmenü, Palette und Pfadleiste.
  - Seitenleiste: `ToggleSidebar` (`ctrl-b`), Menü- und Palette-Eintrag, kleiner Schalter am Fensterrand der Kopfleiste; ausgeblendet erreicht man den Baum weiter über `ctrl-0` (blendet temporär als Overlay ein und schließt nach Auswahl) und `ctrl-p`. Zustand und Breite werden in `window.sidebar_visible|width` gespeichert (DeviceOnly), Einstellungen: `appearance.sidebar_autohide_overlay` (Bool, an), `panes.min_width` (240–600, 320), `panes.sync_scroll` (Bool, aus), `panes.open_in_split_by_default` (Bool, aus).
  - Dieselbe Notiz in zwei Seiten teilt sich einen `Buffer` (Entity); es gibt nur einen Schreibvorgang.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn split_creates_pane_with_same_note_and_focuses_it() { }
#[test] fn close_last_remaining_pane_is_ignored() { }
#[test] fn close_returns_sibling_as_new_focus() { }
#[test] fn resize_clamps_ratio() { assert_eq!(clamp_ratio(0.01), 0.15); assert_eq!(clamp_ratio(0.99), 0.85); }
#[test] fn narrow_window_collapses_pane_below_min_width_without_closing_it() { }
#[test] fn neighbors_follow_geometry_for_nested_splits() { }
#[gpui::test] fn same_note_in_two_panes_shares_one_buffer_and_one_write(cx: &mut TestAppContext) { /* tippen links erscheint rechts, ein Autosave */ }
#[gpui::test] fn ctrl_b_hides_and_shows_sidebar_and_keeps_width(cx: &mut TestAppContext) { }
#[gpui::test] fn hidden_sidebar_ctrl_0_shows_overlay_and_closes_after_open(cx: &mut TestAppContext) { }
#[gpui::test] fn split_and_pane_focus_work_by_keyboard_only(cx: &mut TestAppContext) { /* ctrl-\, ctrl-2, ctrl-w */ }
```

- [ ] **Step 2: Run** `cargo test workspace::panes app::` Expected: FAIL.
- [ ] **Step 3: Implement** `PaneTree` rein, `PaneGroup`-View mit 1-px-Trennlinie (4 px Greiffläche, per Tastatur `ctrl-alt-←/→` verschiebbar). Aktive Seite trägt `accent`-Linie oben statt Schatten. Verlauf (`GoBack`) gilt je Seite.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: split view and sidebar toggle"`

---

### Task 16: PDF und PowerPoint als eigene Nodes

**Files:**
- Create: `src/documents/pdf.rs`, `src/documents/pptx.rs`, `src/documents/mod.rs`, `src/views/document.rs`
- Modify: `src/notes/tree.rs` (`NodeKind::Document(DocKind)`), `src/notes/storage.rs`, `src/views/sidebar.rs`
- Test: `src/documents/*`, `tests/documents.rs` mit kleinen Beispieldateien in `tests/fixtures/` (`text.pdf`, `scan.pdf`, `encrypted.pdf`, `deck.pptx`, `broken.pdf`)

**Interfaces:**
- Consumes: `NoteTree` (Task 9), `Workspace`/`PaneTree` (Task 11, 15), Actions (Task 5), Menüs (Task 7).
- Produces:
  - `pub enum DocKind { Pdf, Pptx }`; `NodeKind::Document(DocKind)`; Baum zeigt `file-pdf` bzw. `file-ppt`, Datei bleibt original auf der Platte im Tree-Ordner (Git nimmt sie mit; über 50 MB Warnung vor dem Sichern).
  - `pub fn import_document(tree: &mut NoteTree, parent: EntryId, source: &Path) -> Result<EntryId, ImportError>` (kopiert, nie verschiebt; Namenskollision wie bei Notizen); Import per Menü/Palette `ImportDocument`, Kontextmenü „Dokument einfügen…“ und Drag & Drop aus dem Dateimanager.
  - `pub struct PdfDoc` mit `open(path: &Path) -> Result<PdfDoc, DocError>` (`DocError::{Encrypted, Corrupt, Unsupported}` jeweils mit deutscher Meldung), `page_count()`, `page_size(i) -> Size<f32>`, `render_page(i, scale: f32) -> RgbaImage`, `page_text(i) -> PageText`.
  - `pub struct PageText { pub chars: Vec<CharBox /* char, Rect in Seitenkoordinaten */>, pub lines: Vec<Range<usize>> }` mit `fn select(&self, from: Point<f32>, to: Point<f32>) -> Range<usize>` und `fn text_in(&self, r: Range<usize>) -> String` (Zeilenumbrüche an Zeilenenden, Silbentrennung bleibt unverändert).
  - `pub struct PptxDoc` mit `open(path) -> Result<PptxDoc, DocError>`, `slides() -> Vec<Slide { title: String, paragraphs: Vec<String>, notes: String, images: Vec<ImageRef> }>`, `to_pdf(&self, out: &Path) -> Result<(), ConvertError>` (über `soffice --headless --convert-to pdf`, wenn gefunden; sonst `ConvertError::NotAvailable`).
  - Ansichtslogik: PDF wird seitenweise gerendert, nur sichtbare Seiten plus eine Seite Vorlauf (lazy, Cache begrenzt auf `documents.page_cache` Seiten, 8–200, 40); PPTX wird über `to_pdf` angezeigt, ist `soffice` nicht da, zeigt die Ansicht die Folien als Text und Bilder mit Hinweis „Für die Originaldarstellung LibreOffice installieren“ und erlaubt trotzdem Kopieren.
  - `DocumentView` (Seite wie jede andere, auch in Splitview): Seitenleiste mit Miniaturen und Gliederung, `Bild↑↓`, `Pos1/Ende`, `Strg+F` Suche im Dokument mit Trefferzählung, Zoom (`ctrl-+`, `ctrl--`, `ctrl-9` an Breite anpassen), Seitenzahl-Sprung per `ctrl-g`.
  - Text: eine unsichtbare Textebene liegt über jedem Seitenbild. Ziehen markiert (Hervorhebung `accent` mit Transparenz), Doppelklick Wort, Dreifachklick Zeile, `ctrl-a` alles auf der Seite, `ctrl-shift-a` ganzes Dokument, `ctrl-c` kopiert als reinen Text. Kontextmenü: „Kopieren“, „Seitentext kopieren“, „Gesamten Text kopieren“, „Als Zitat in Notiz einfügen“ (fügt `> Text` plus Quelle `[Name, S. 3]` in die zuletzt aktive Notiz, bei Splitview in die Nachbarseite). Einfügen in Notizen geschieht über die normale Zwischenablage.
  - Einstellungen: `documents.default_zoom` (Wahl: An Breite/100 %/…), `documents.page_cache`, `documents.invert_in_dark` (Bool, aus), `documents.open_in_split` (Bool, aus), `documents.pptx_converter_path` (Pfad, DeviceOnly).
  - Dokumente sind schreibgeschützt; nichts verändert die Originaldatei.

- [ ] **Step 1: Write failing tests**

```rust
#[test] fn pdf_text_extraction_returns_reading_order_with_line_breaks() { /* fixtures/text.pdf */ }
#[test] fn selection_rectangle_maps_to_char_range_and_text() { }
#[test] fn copy_text_roundtrips_umlauts_and_ligatures() { assert!(text.contains("Größe") && !text.contains('\u{fb01}')); }
#[test] fn scan_pdf_without_text_reports_no_text_instead_of_empty_copy() { }
#[test] fn encrypted_pdf_returns_encrypted_error_with_message() { }
#[test] fn broken_pdf_returns_corrupt_error_not_panic() { }
#[test] fn huge_page_count_renders_only_visible_pages() { /* Zähler der render_page-Aufrufe */ }
#[test] fn pptx_slides_yield_titles_paragraphs_and_notes() { /* fixtures/deck.pptx */ }
#[test] fn pptx_without_converter_degrades_to_text_view() { }
#[test] fn import_copies_file_and_never_touches_source() { }
#[test] fn import_name_collision_gets_numeric_suffix() { }
#[test] fn document_node_appears_with_pdf_icon_and_survives_external_rename() { }
#[gpui::test] fn click_on_document_node_opens_rendered_view(cx: &mut TestAppContext) { }
#[gpui::test] fn ctrl_c_with_selection_writes_selected_text_to_clipboard(cx: &mut TestAppContext) { }
#[gpui::test] fn quote_into_note_inserts_text_and_source_reference(cx: &mut TestAppContext) { }
#[gpui::test] fn document_in_split_next_to_note_copy_paste_by_keyboard_only(cx: &mut TestAppContext) { /* ctrl-\, ctrl-c, ctrl-2, ctrl-v */ }
```

- [ ] **Step 2: Run** `cargo test documents:: --test documents` Expected: FAIL.
- [ ] **Step 3: Implement.** `pdfium-render` bindet die pdfium-Bibliothek zur Laufzeit; passende Binärdatei je Plattform in `assets/pdfium/` mitliefern oder beim Build laden und in der README dokumentieren. Rendern und Textextraktion laufen im Hintergrund-Executor (`cx.background_executor()`), nie im UI-Thread. Skalierung am Display-Faktor, sonst unscharf. Die Textebene wird aus `CharBox` pro Seite aufgebaut und bei Zoom neu skaliert.
- [ ] **Step 4: Run** `cargo test documents:: --test documents` Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: pdf and powerpoint document nodes with copyable text"`

---

### Task 17: Feinschliff, Barrierefreiheit, Build-Pakete

**Files:**
- Modify: `src/ui/*`, `src/views/*`, `README.md`
- Create: `tests/ux_paths.rs`, `.github/workflows/release.yml`

**Interfaces:**
- Consumes: alles bisherige.

- [ ] **Step 1: Write failing tests** in `tests/ux_paths.rs` (`#[gpui::test]`), je eine für die Kernpfade ohne Maus:

```rust
fn first_start_to_first_synced_note_by_keyboard_only() { }
fn pdf_open_select_copy_paste_into_note_by_keyboard_only() { }
fn lost_in_deep_menu_escape_then_ctrl_k_finds_target() { /* Nutzer öffnet Untermenü, bewegt Maus weg, Menü bleibt; Esc, ctrl-k, Ziel tippen, Enter */ }
fn every_interactive_element_shows_focus_ring_with_accent() { }
fn reduce_motion_setting_removes_all_transitions() { }
fn contrast_of_fg_muted_on_bg_surfaces_meets_4_5() { /* hell und dunkel */ }
```

- [ ] **Step 2: Run** `cargo test --test ux_paths` Expected: FAIL.
- [ ] **Step 3: Implement** Behebungen, die die Tests aufdecken; Barrierefreiheit (Rollen, Beschriftungen, soweit GPUI es zulässt), Release-Workflow baut Linux, macOS, Windows Artefakte.
- [ ] **Step 4: Run** `cargo fmt --check && cargo clippy -- -D warnings && cargo test` Expected: alles PASS.
- [ ] **Step 5: Commit** `git commit -m "chore: ux path tests, accessibility, release workflow"`

---

### Task 18: Papierkorb-Wiederherstellung, Ordner-Symbol, Git-Statusfarbe

**Files:**
- Modify: `src/notes/storage.rs`, `src/views/sidebar.rs`, `src/theme.rs`, `assets/icons/` (Ordner-Symbol `folder`)
- Test: `tests/storage.rs`, `src/views/sidebar.rs`

**Interfaces:**
- Consumes: Task 9 (`NoteTree`, Papierkorb über `trash`), Task 2 (Icons, Theme).
- Produces: `NoteTree::restore_deleted(&DeletedEntry) -> Result<EntryId>` findet den Eintrag im Papierkorb anhand des ursprünglichen Pfads (Elternordner + Name + Löschzeit, mit Toleranz), nicht anhand einer flüchtigen ID; `DeletedEntry { original_path, deleted_at }` wird beim Löschen aus den Papierkorb-Metadaten des Betriebssystems gelesen. Ordner-Knoten zeigen `icon("folder")` (offen/zu), Notizen ihr Seitensymbol; `git-branch` erscheint nirgends an Ordnern. Sidebar-Zeile mit Git-Zustand: Text in `git_modified/added/deleted` mit 70 % Mischung zur Textfarbe, Buchstabe M/A/D und ein 6-px-Kreis in voller Statusfarbe am Zeilenende.

- [ ] **Step 1: Failing Tests.** `delete_then_restore_roundtrip` (echter Papierkorb in temporärem `XDG_DATA_HOME`: löschen, wiederherstellen, Datei liegt mit gleichem Inhalt am alten Ort, kein „nicht mehr im Papierkorb“); `restore_works_for_folder_with_children`; `restore_when_name_taken_gets_numbered_name_not_overwrite`; `restore_after_second_delete_of_same_name_picks_the_right_one`; `folder_rows_use_folder_icon_not_git_icon`; `git_state_row_has_letter_tinted_text_and_status_dot`.
- [ ] **Step 2: Run** Expected: FAIL (der Fehler „nicht mehr im Papierkorb“ muss zuerst reproduziert werden; Ursache ermitteln, nicht raten).
- [ ] **Step 3: Implement** Ursache beheben (Vermutung: Abgleich des Papierkorb-Eintrags schlägt fehl, weil Name/Zeit/Pfad nach dem Löschen nicht übereinstimmen), Symbole und Statusdarstellung umsetzen.
- [ ] **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "fix: trash restore, folder icon, git status tint"`

---

### Task 19: Eigene Titelleiste mit Menüleiste

**Files:**
- Create: `src/views/titlebar.rs`
- Modify: `src/app.rs`, `src/main.rs`, `src/action_table.rs` (fehlende Aktionen für Menüeinträge)
- Test: `src/views/titlebar.rs`

**Interfaces:**
- Consumes: Task 7 (`Menu`), Task 5 (Registry), Task 2 (Logo/Icons).
- Produces: `TitleBar` (Höhe 36 px, transparent über `bg_sidebar`/`bg_canvas`, keine System-Titelleiste: Fenster mit `titlebar: None`/clientseitigen Dekorationen); links Logo (S-Pfad) und Menüleiste „Datei, Bearbeiten, Ansicht, Git, Hilfe“ als Dropdowns, die dieselben Menüs und Einträge aus der Registry nutzen (Beschriftung und Kürzel kommen aus `ACTIONS`); Mitte: Titel der Seite; rechts eigene Knöpfe Minimieren, Maximieren/Wiederherstellen, Schließen (Rechtecke, Schließen mit `git_deleted`-nahem Hover nur als Hintergrund, kein Radius). Ziehen an freier Fläche bewegt das Fenster, Doppelklick maximiert/stellt wieder her; Fensterränder sind zum Größenändern greifbar. Auf macOS bleiben die nativen Ampel-Knöpfe, die Leiste lässt dafür links Platz. Menüleiste per `F10`/`Alt` und Pfeiltasten komplett per Tastatur bedienbar; ein offenes Menü wechselt beim Überfahren der Nachbar-Titel.

- [ ] **Step 1: Failing Tests.** `menu_titles_open_dropdowns_from_registry`; `f10_focuses_menubar_and_arrows_switch_menus`; `window_buttons_dispatch_minimize_maximize_close`; `double_click_toggles_maximize`; `titlebar_has_no_rounded_corners` (Guard-Test deckt es ab); `every_dropdown_entry_is_a_registered_action`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: custom title bar with menu bar and window controls"`

---

### Task 20: Bewegung statt Aufploppen

**Files:**
- Create: `src/ui/motion.rs`
- Modify: `src/ui/overlay.rs`, `src/ui/menu.rs`, `src/ui/palette.rs`, `src/views/sidebar.rs`, Meldungen (Task 11), Dialoge
- Test: `src/ui/motion.rs`

**Interfaces:**
- Produces: `pub struct Motion { pub reduced: bool }` aus Einstellung `appearance.reduce_motion` (System/An/Aus) und System; `pub enum Curve { EaseOut }`; `pub fn duration(kind: MotionKind, m: &Motion) -> Duration` (`FadeIn` 140 ms, `FadeOut` 100 ms, `Expand` 160 ms, `Slide` 180 ms; bei `reduced` immer 0); Hilfen `fade_in(element)`, `fade_out_then(remove)`, `expand(height)`. Überall angewendet: Menüs, Untermenüs, Palette, Dialoge und Picker blenden mit leichter Verschiebung (4 px) ein; Meldungen gleiten ein und aus; Baum klappt auf und zu; Löschen/Verschieben im Baum blendet die Zeile aus, statt sie zu entfernen. Schließen wartet die Ausblend-Dauer ab, ohne den Fokus-Rückgang zu verzögern.

- [ ] **Step 1: Failing Tests.** `all_durations_are_at_most_200ms`; `reduced_motion_yields_zero_durations`; `overlay_closes_after_fade_out_but_focus_returns_immediately`; `menu_open_uses_fade_in_unless_reduced`; `tree_row_removal_fades_before_it_disappears`; `reduce_motion_setting_overrides_system`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: motion for overlays, tree and notices"`

---

### Task 21: Branches, einheitliche Commit-Nachrichten, History und Diff

**Files:**
- Create: `src/git/branches.rs`, `src/git/history.rs`, `src/git/message.rs`, `src/views/history.rs`, `src/views/diff.rs`
- Modify: `src/git/sync.rs` (Sync auf gewähltem Branch), `src/settings/schema.rs` (`git.branch`), `src/action_table.rs`, `src/views/statusbar.rs`
- Test: Module und `tests/git_history.rs` (echtes Temp-Repo)

**Interfaces:**
- Consumes: Task 13 (`plan_sync`, `run`), Task 11 (Statusleiste).
- Produces:
  - `pub fn auto_commit_message(changes: &[FileChange], words_delta: i64, at: DateTime) -> String` (rein, deterministisch). Format: erste Zeile `Staged: <N> Notizen geändert (+<a> neu, ~<m> geändert, −<d> gelöscht) · <±W> Wörter`, Leerzeile, je Datei eine Zeile `M Studium/Mathe.md`, Leerzeile, Trailer `Staged-Auto: true`. Manuelle Sicherungen des Nutzers tragen `Staged-Auto: false`; die Beschreibung des Nutzers steht in der ersten Zeile.
  - `pub fn list_branches(repo) -> Vec<Branch>`, `create_branch(repo, name, from)`, `switch_branch(repo, name)` (verweigert bei ungesicherten Änderungen nicht, sichert zuerst automatisch), `rename_branch`, `delete_branch` (nur wenn nicht aktiv); Namensprüfung (`slug_branch_name`, Umlaute, Leerzeichen). UI-Wort „Branch“. Aktiver Branch steht in der Statusleiste mit Wechsel-Menü, Aktionen `NewBranch`, `SwitchBranch`, `DeleteBranch`, `RenameBranch` (Palette, Menü Git, Kürzel).
  - `pub fn history(repo, limit, path: Option<&Path>) -> Vec<HistoryEntry { id, short_id, at, author, auto: bool, summary, files: Vec<FileChange> }` über `git log` mit festem Format; Einträge zeigen Kurz-Hash, Autor, Zeit, Branch-Namen und sind „Automatisch“ oder „Von mir“ markiert (Wort, nicht nur Farbe), filterbar; Aktionen Commit (manuell, mit Nachricht), Pull, Push, Fetch, Revert/Datei wiederherstellen auf dem Verlauf.
  - `pub fn diff(repo, id, path) -> Vec<Hunk>`; `DiffView` zeigt Zeilen mit `+`/`−`-Zeichen und Farbe, Dateikopf mit M/A/D, Wechsel zwischen Einspaltig und Nebeneinander, vollständig per Tastatur (`n`/`p` nächste/vorherige Änderung, `Esc` zurück); „Diese Version der Datei wiederherstellen“ legt eine neue Sicherung an, überschreibt nie still.
  - `HistoryView` (Aktion `ShowHistory`, Kürzel, Menü, Palette): Liste links, Diff rechts; auch pro Notiz über deren Kontextmenü.

- [ ] **Step 1: Failing Tests.** `auto_message_has_counts_files_and_trailer`; `auto_message_is_deterministic_and_single_line_summary_under_72_chars` (bei vielen Dateien „… und 12 weitere“); `branch_names_are_slugged`; `create_switch_branch_in_temp_repo_keeps_both_trees`; `switch_with_uncommitted_changes_saves_first_and_loses_nothing`; `delete_active_branch_is_refused`; `history_marks_auto_and_manual_commits`; `diff_parses_added_removed_modified_and_renamed`; `restore_file_version_creates_new_commit`; `diff_view_keyboard_next_prev_hunk`; `sync_runs_on_selected_branch`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement** (git-CLI mit festem `--format`, kein Parsen von lokalisierter Ausgabe: `LC_ALL=C`). **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: versions, uniform auto messages, history and diff"`

---

### Task 27: Zeilen-Markierungen für Änderungen (Git-Gutter) und Sync-Auslöser

Anlass: Vinc: „Bei Änderungen in einer Datei soll jede Zeile links bei Änderungen/Neuerungen gekennzeichnet werden wie die GitLens/Git-Gutter in VS Code, aber nicht nervend. Die Auto-Sync-Option soll direkt daneben eine Option zum Einstellen des Intervalls haben und die Option, erst beim Schließen zu committen.“

**Files:**
- Create: `src/git/linediff.rs` (rein: Zeilen-Diff Puffer gegen Basis), `src/editor/gutter.rs`
- Modify: `src/editor/view.rs`, `src/git/gitsvc.rs`/`sync.rs` (Basis-Text aus HEAD, Auslöser), `src/settings/schema.rs`, `src/views/settings.rs`, `src/views/statusbar.rs`, `src/views/titlebar.rs` (Git-Menü), `src/action_table.rs`
- Test: Module, `src/editor/view.rs`, `tests/git_sync.rs`

**Interfaces:**
- Consumes: Task 10/23 (Editor), Task 13 (Git-Dienst), Task 12 (Einstellungen), Task 21 (Branches/History).
- Produces:
  - `pub fn line_changes(base: &str, current: &str) -> Vec<LineChange { range: Range<usize>, kind: Added | Modified | Deleted }>` (rein, Zeilen-Diff, Myers oder `similar`; Zeilenenden CRLF/LF neutral; große Notizen begrenzt und im Hintergrund).
  - Basis-Text der Datei aus dem letzten Commit des aktiven Branches (`git cat-file`/`show HEAD:<pfad>`, gecacht, aktualisiert nach Commit/Pull/Branch-Wechsel); unversionierte Datei: alle Zeilen „Neu“ nur wenn das Repo aktiv ist; kein Repo oder nicht verbunden: keine Markierungen.
  - Gutter links vom Text, 3 px breite Leiste: Neu (`git_added`), Geändert (`git_modified`), Gelöscht als kleines Dreieck zwischen den Zeilen (`git_deleted`); gedämpft (60 % Deckkraft), keine Animation außer dem Einblenden (Task 20), keine Zahlen, Breite verschiebt den Text nicht (liegt im Seitenrand). Aktualisierung entprellt (300 ms) im Hintergrund, nie auf dem UI-Thread blockierend. Hover (nach 500 ms) oder `alt-F3` zeigt kleines Popover „Geändert: 3 Zeilen“ mit ursprünglichem Text und den Aktionen „Änderung zurücksetzen“ (ein Undo-Schritt) und „Diff öffnen“ (Task 21); `alt-F5`/`shift-alt-F5` springt zur nächsten/vorherigen Änderung; Zustände tragen nie nur Farbe (Form: Leiste vs. Dreieck, Tooltip mit Wort).
  - Einstellungen: `editor.git_gutter` (Aus/Dezent/Deutlich, Standard Dezent), `editor.git_gutter_deleted` (an/aus).
  - Sync-Auslöser (Einstellung `git.auto_trigger`): „Intervall“ (Standard; zeigt direkt daneben `git.auto_interval_s` 5–3600 s, Standard 30, als Zahlenfeld mit Einheit im Einstellungsdialog neben `git.mode`), „Nach jedem Speichern“ (entprellt), „Beim Schließen“ (Commit und Push erst beim Schließen von Notiz/Tab bzw. beim Beenden der App, plus beim Fensterverlust nach 10 Minuten Inaktivität nicht; nur beim Schließen). „Beim Schließen“ darf nie Text verlieren: beim Beenden zuerst alle Notizen sichern, dann Commit (mit der einheitlichen Nachricht), Push im Hintergrund mit Wartezeit wie Task 13; schlägt der Push beim Beenden fehl (offline), bleibt der Commit lokal und wird beim nächsten Start gepusht; Statusleiste sagt „N Commits nicht gepusht“. Pull läuft in allen Auslösern beim Start und manuell über „Jetzt abgleichen“. Die Sync-Optionen stehen im Git-Menü, in der Statusleiste (Klick auf den Sync-Status öffnet ein kleines Menü mit Modus, Auslöser, Intervall, „Jetzt abgleichen“) und im Einstellungsdialog nebeneinander.

- [ ] **Step 1: Failing Tests.** `line_changes_marks_added_modified_deleted`; `line_changes_ignores_eol_style_difference`; `unversioned_file_in_active_repo_is_all_added`; `no_repo_means_no_markers`; `gutter_updates_after_edit_debounced`; `gutter_clears_after_commit`; `hover_popover_shows_original_text`; `revert_hunk_is_one_undo_step`; `next_change_jumps`; `gutter_does_not_shift_text`; `interval_setting_sits_next_to_mode_and_is_clamped`; `trigger_on_close_commits_when_note_closes`; `trigger_on_close_saves_all_before_commit_at_quit`; `trigger_on_close_offline_keeps_commit_local_and_pushes_next_start`; `interval_trigger_respects_setting_changes_live`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: git gutter markers and sync trigger options"`

---

### Task 22: Merge von Branches (später)

Ausdrücklich später und nicht Teil dieser Umsetzung. Gedacht: Branches zusammenführen mit verständlicher Konfliktlösung pro Datei auf Basis von Task 21 (Diff-Ansicht, „Beide behalten“ als Standard). Wird vor Beginn in einem eigenen Plan ausgearbeitet.

---

### Task 23: Editor-Reife (moderner Texteditor)

Anlass: Vinc: „Editor ist noch nicht ausgereift: kein blinkender Cursor, Textfunktionen unvollständig oder kaputt, generell Funktionen eines modernen Editors.“ Zuerst eine ehrliche Bestandsaufnahme, dann Lücken schließen.

**Files:**
- Modify: `src/editor/view.rs`, `src/editor/buffer.rs`, `src/editor/markdown.rs`, `src/action_table.rs`
- Create: `src/editor/find.rs` (Suchen/Ersetzen, rein), `src/views/find_bar.rs`
- Test: Module, `src/editor/view.rs` (`#[gpui::test]`)

**Interfaces:**
- Consumes: Task 10 (Buffer/Document/EditorView), Task 5 (Registry).
- Produces:
  - Cursor: blinkt (530 ms an/aus, startet bei jeder Eingabe/Bewegung als „an“, steht still während Auswahl und bei „Bewegung reduzieren“, Einstellung `editor.cursor_blink` an/aus, `editor.cursor_style` Strich/Block/Unterstrich), echter Eingabe-Caret auch im leeren Dokument, Fokus-Verlust blendet ihn aus, Auswahlfarbe aus `selection`.
  - Maus: Klick setzt Cursor, Ziehen markiert (auch über Zeilen, mit automatischem Scrollen am Rand), Doppelklick Wort, Dreifachklick Zeile, Shift+Klick erweitert, Ziehen markierten Texts verschiebt ihn (Alt: kopiert), Mausrad und Trackpad scrollen weich, Scrollleiste sichtbar beim Scrollen.
  - Text: Einfügen als Klartext und „Einfügen ohne Formatierung“, URL über Auswahl einfügen macht einen Markdown-Link, Zeile verschieben (`alt-up/down`), Zeile duplizieren (`ctrl-shift-d`), Zeile löschen (`ctrl-shift-k`), Zeile einrücken/ausrücken, Kommentarfrei: Auswahl mit `*`, `_`, `` ` ``, `[`, `(`, `"` umschließen, automatisches Schließen von Klammern und Anführungszeichen mit Überschreiben, Markdown-Kürzel `ctrl-b/i/k` (Fett, Kursiv, Link), `Tab` in Listen rückt ein, Checkbox `- [ ]` per Klick und `ctrl-enter` umschalten, Listenfortsetzung (Task 10) bleibt, Überschrift-Ebene per `ctrl-1..6` nur im Editor-Kontext wenn kein Tab-Wechsel kollidiert (Konflikte meldet die Keymap), Wortzahl und Zeichenzahl live, weiche Umbrüche an/aus (`editor.wrap` wirkt jetzt).
  - Suchen: `FindBar` (`ctrl-f` Suchen, `ctrl-h` Ersetzen, `F3`/`shift-F3` weiter/zurück, `Esc` schließt und gibt den Fokus zurück); Optionen Groß-/Kleinschreibung, Ganzes Wort, Regex; Treffer sind hervorgehoben, Trefferzähler „3 von 12“, „Alle ersetzen“ ist ein einzelner Undo-Schritt; Treffer in langen Notizen blockieren die Oberfläche nicht.
  - Zwischenablage: Kopieren ohne Auswahl kopiert die Zeile, Ausschneiden ohne Auswahl schneidet die Zeile.
  - Alle neuen Befehle sind Actions in der Registry (Palette, Hotkey-Übersicht, Rebinding), Menüeinträge im Kontextmenü des Editors (Ausschneiden, Kopieren, Einfügen, Alles auswählen, Formatieren, Suchen).

- [ ] **Step 1: Bestandsaufnahme.** `docs/editor-audit.md` anlegen: Liste aller Funktionen eines modernen Editors (Cursor, Auswahl, Bewegung, Mausverhalten, Undo, Clipboard, IME, Scrollen, Suchen, Listen, Rechtschreibung nicht Teil) mit Ist-Zustand „geht / geht nicht / halb“ und je einem Test, der den Ist-Zustand belegt (rot, wenn kaputt).
- [ ] **Step 2: Failing Tests** pro Lücke, u. a. `cursor_blinks_and_resets_on_input`, `reduced_motion_keeps_cursor_solid`, `drag_selects_across_lines`, `double_click_selects_word_triple_click_line`, `copy_without_selection_copies_line`, `move_line_up_down_keeps_cursor`, `typing_open_bracket_wraps_selection`, `auto_close_overtypes`, `paste_url_over_selection_makes_link`, `checkbox_toggle`, `find_highlights_all_and_counts`, `replace_all_is_one_undo_step`, `regex_find_invalid_pattern_shows_message_not_panic`, `wrap_setting_changes_layout`.
- [ ] **Step 3: Run** Expected: FAIL. **Step 4: Implement.** **Step 5: Run** Expected: PASS.
- [ ] **Step 6: Commit** `git commit -m "feat: mature editor (cursor blink, mouse, text ops, find/replace)"`

---

### Task 24: Slash-Befehle, Einfügen-Menü und Icons im Text

**Files:**
- Create: `src/editor/slash.rs` (rein: Befehlsliste, Filter), `src/editor/blocks.rs` (Block-Einfüge-Logik), `src/views/slash_menu.rs`
- Modify: `src/editor/view.rs`, `src/editor/markdown.rs`, `src/ui/context_menu.rs`, `src/action_table.rs`
- Test: Module, `src/editor/view.rs`

**Interfaces:**
- Consumes: Task 10, 23, 8 (Palette/Kontextmenü), Task 2 (Icons).
- Produces:
  - `SlashCommand { id, label, aliases, icon, insert: Block }` aus einer Registry (`SLASH_COMMANDS`): Text, Überschrift 1–3, Aufzählung, Nummerierung, Aufgabenliste, Zitat, Code-Block, Trennlinie, Tabelle (ruft Task 14 auf; bis dahin legt eine Markdown-Tabelle an), Bild/Datei einfügen, Dokument verlinken (PDF/PPT, Task 16), Seite verlinken, Icon, Emoji, Datum/Uhrzeit. Neue Befehle anderer Tasks registrieren sich über dieselbe Registry.
  - `/` am Zeilenanfang oder nach Leerzeichen öffnet ein Menü am Cursor (Overlay aus Task 6) mit Filter beim Weitertippen (Fuzzy, Umlaute), Pfeile/Enter/Tab bestätigen, `Esc` oder Leerzeichen-Wüste schließt, Backspace über den `/` schließt; Auswahl ersetzt den getippten Befehl; ein Undo-Schritt macht den Einfügevorgang rückgängig.
  - Rechtsklick im Editor: Untermenü „Einfügen“ mit denselben Einträgen (und dieselben Actions in Palette und Menüleiste), außerdem „Icon einfügen…“.
  - Icons im Text: Syntax `:ph-<name>:` (z. B. `:ph-star:`), die Markdown-Datei bleibt lesbarer Text; im Editor werden sie als Phosphor-Icon in Textgröße gerendert, der Cursor überspringt sie als ein Zeichen, Kopieren liefert den Text `:ph-star:`; unbekannte Namen bleiben Text. `InsertIcon` öffnet die Icon-Auswahl (Task 26, bis dahin 17-Icons-Picker) und fügt die Syntax ein; Emoji bleiben normaler Text.

- [ ] **Step 1: Failing Tests.** `slash_menu_opens_at_line_start_not_inside_word`; `slash_filter_handles_umlauts_and_aliases`; `slash_enter_inserts_block_replacing_typed_text`; `slash_insert_is_single_undo`; `context_menu_insert_submenu_has_same_entries`; `icon_syntax_renders_as_icon_and_cursor_skips_it`; `copy_icon_yields_syntax_text`; `unknown_icon_name_stays_text`; `slash_menu_fully_keyboard_operable`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: slash commands, insert menu, inline icons"`

---

### Task 25: Tabs und verbreitete Navigation

Anlass: Vinc: „Schau auf andere Desktop-Apps wie VS Code und füge verbreitete Navigationsfunktionen hinzu.“

**Files:**
- Create: `src/views/tabs.rs`, `src/views/search.rs`, `src/views/outline.rs`, `src/notes/search.rs` (rein)
- Modify: `src/app.rs` (Workspace), `src/action_table.rs`, `src/views/titlebar` (falls vorhanden), Menüs
- Test: Module, `src/app.rs`

**Interfaces:**
- Consumes: Task 11 (Workspace, NavHistory, QuickOpen), Task 9, 10, 23.
- Produces:
  - Tabs: `TabBar` über dem Editor; Notizen und Dokumente öffnen als Tab; Einfachklick im Baum öffnet als Vorschau-Tab (kursiv, wird ersetzt), Doppelklick oder Bearbeiten macht ihn fest; Schließen `ctrl-w`, Wiederöffnen `ctrl-shift-t`, `ctrl-tab`/`ctrl-shift-tab` wechselt in zuletzt-benutzt-Reihenfolge mit Liste, `ctrl-1..9` springt zu Tab n, `alt-1..9`-Kollisionen meldet die Keymap, Tabs anheften, per Drag & Drop umsortieren, Kontextmenü (Schließen, Andere schließen, Rechte schließen, Anheften, Pfad kopieren, Im Baum zeigen), Punkt für Ungespeichertes plus Wort im Tooltip, Scrollen bei vielen Tabs mit Liste „Alle Tabs“, Tabs und Reihenfolge werden pro Fenster gespeichert und beim Start wiederhergestellt.
  - Suchen: Globale Suche `ctrl-shift-f` über alle Notizen (Volltext, Groß-/Kleinschreibung, Ganzes Wort, Regex, Ordner einschränken), Trefferliste mit Kontextzeilen, Öffnen springt zur Stelle, im Hintergrund, abbrechbar; Gehe zu Zeile `ctrl-g`; Gehe zu Überschrift `ctrl-shift-o` (Befehlspalette mit `@`, gespeist aus `OutlineItem`).
  - `OutlineView`: Gliederung der Notiz als Seitenleisten-Abschnitt (ein-/ausblendbar), Klick und Tastatur springen, aktuelle Überschrift markiert.
  - Weitere gängige Funktionen: Zuletzt geöffnet (Menü Datei, Palette), Seite im Baum anzeigen (`ctrl-shift-e`), Zen-/Fokusmodus (`F11` Vollbild, `ctrl-k z` blendet alles außer Text aus), Zoom Oberfläche und Editor (`ctrl-=`, `ctrl--`, `ctrl-0`, getrennt einstellbar), Link folgen `ctrl-klick`, Rückwärts-Links einer Notiz („Verweise auf diese Seite“), Pfad/Breadcrumb kopieren, „Alle speichern“.
  - Alles ist Action, hat ein Menü, ein Kürzel und einen Palette-Eintrag; Tastaturtest `every_navigation_feature_reachable_by_keyboard`.

- [ ] **Step 1: Failing Tests** u. a. `single_click_opens_preview_tab_double_click_pins`; `ctrl_tab_cycles_in_mru_order`; `closed_tab_reopens_with_cursor`; `tabs_restore_after_restart`; `dirty_tab_close_never_loses_text`; `global_search_finds_regex_case_whole_word`; `global_search_cancels`; `outline_follows_headings_and_jumps`; `backlinks_listed`; `every_navigation_feature_reachable_by_keyboard`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: tabs, global search, outline, navigation features"`

---

### Task 26: Drag & Drop im Baum und vollständige Icon-Auswahl

**Files:**
- Create: `src/views/icon_picker.rs`, `assets/icons/phosphor/` (alle Phosphor-Icons Gewicht „regular“ als eingebettete Sammlung, Index `assets/icons/phosphor/index.json` mit Namen, Kategorien, Suchbegriffen), `tools/fetch-phosphor.sh` (reproduzierbarer Abruf aus dem offiziellen Paket `@phosphor-icons/core`, Version gepinnt, MIT-Lizenztext liegt bei)
- Modify: `src/views/sidebar.rs`, `src/notes/tree.rs`, `src/icons.rs`, `src/assets.rs`
- Test: Module, `src/views/sidebar.rs`

**Interfaces:**
- Consumes: Task 9 (NoteTree::move_to, Sidebar), Task 2 (Icons), Task 8 (Overlay), Task 24 (`InsertIcon`).
- Produces:
  - Drag & Drop: Notizen und Ordner per Maus im Baum ziehen; Ziel-Ordner wird hervorgehoben, Einfügelinie zeigt die Position, Ordner klappt nach 600 ms Verweilen auf, Drop auf Leerraum verschiebt in die Wurzel, `Esc` bricht ab; Ziehen in eigenen Unterordner ist gesperrt mit Hinweis; Mehrfachauswahl (`shift`/`ctrl`-Klick) wird gemeinsam verschoben; Verschieben nutzt `NoteTree::move_to` (keine Überschreibungen, nummerierte Namen), ist ein Undo-Schritt (`ctrl-z` im Baum) und aktualisiert offene Tabs/Buffer (`PathsMoved`). Tastatur-Äquivalent: „Ausschneiden/Einfügen“ im Baum (`ctrl-x`, `ctrl-v`) und „Verschieben nach…“ (Task 9). Drop von Dateien aus dem Dateimanager importiert `.md`, `.pdf`, `.pptx` in den Zielordner (kopiert, Original bleibt).
  - `IconPicker` (Overlay mit Suchfeld oben, Kategorien links, virtualisiertes Raster der Icons, Vorschau-Name unten, „Zuletzt verwendet“, Tab „Emoji“, „Kein Icon“, Farbe folgt Textfarbe): findet alle Phosphor-Icons (rund 1500) über Namen und Suchbegriffe (Deutsch und Englisch, Umlaute), Pfeiltasten/Enter/`Esc`, Rasterladen ohne Ruckeln; wird von Baum (Icon ändern), Eigenschaften und Editor (`InsertIcon`) benutzt.

- [ ] **Step 1: Failing Tests.** `drag_note_onto_folder_moves_it`; `drag_folder_into_own_child_is_refused`; `drop_on_name_collision_gets_numbered_name`; `drag_escape_cancels_without_change`; `hover_expands_folder_after_delay`; `multi_select_drag_moves_all`; `move_is_undoable`; `open_tab_follows_moved_note`; `file_drop_imports_md_pdf_pptx_copying`; `picker_search_finds_icon_by_german_and_english_term`; `picker_lists_all_icons_of_the_index`; `picker_keyboard_only`; `picker_virtualized_renders_visible_rows_only`; `every_icon_file_in_index_exists_and_is_valid_svg`.
- [ ] **Step 2: Run** Expected: FAIL. **Step 3: Implement.** **Step 4: Run** Expected: PASS.
- [ ] **Step 5: Commit** `git commit -m "feat: tree drag and drop, full phosphor icon picker"`

---

## Selbstprüfung

- **Abdeckung:** Funktionalität (Tasks 9–14), Design (Task 2, Global Constraints), Nutzerführung und Erreichbarkeit von Menüs (Tasks 6–8, 11, 15), detaillierte Einstellungen (Task 3 Registry, Task 12 Dialog), Einstellungen optional im Repo (Task 3 Schichten, Task 4, Task 12, Task 13 nimmt Datei mit). Git-Konzept, Tastatur/Hotkeys, Tabellen mit Formeln aus den Projekt-Notizen sind enthalten. Splitview und Seitenleisten-Schalter (Task 15) sowie PDF/PowerPoint-Nodes mit kopierbarem Text (Task 16) kamen am 2026-12-05 dazu.
- **Typkonsistenz:** `SettingsStore`-Schlüssel `menus.*` aus Task 3 sind dieselben, die `MenuOptions` in Task 7 lesen; `EditorEvent::Changed` (Task 10) speist den Sync (Task 13); `open_settings_at` (Task 12) wird von Palette (Task 8) und Hotkey-Übersicht (Task 11) benutzt.
- **Bekannte Unsicherheit:** Das Gerüst wurde noch nie kompiliert und die GPUI-API ändert sich; Task 1 pinnt deshalb einen Commit und löst Kompilierfehler zuerst. Der GPUI-Texteditor (Task 10) ist der größte Einzelaufwand und braucht das Beispiel `input.rs` des gepinnten Commits als Vorlage.

## Task 35: Start view and git status dropdown (added 2026-12-06)

When no note is open the app shows a start view like the VS Code welcome page (quick actions, recent notes, shortcuts, git status with last commits, tips). The git popover in the status bar becomes a compact vertical dropdown. Details: see the task brief.
