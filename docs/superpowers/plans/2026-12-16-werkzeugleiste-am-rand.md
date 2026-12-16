# Werkzeugleiste am Rand – Umsetzungsplan

> **Für Agenten:** Pflicht-Skill: `superpowers:subagent-driven-development` oder `superpowers:executing-plans`. Schritte mit Checkbox (`- [ ]`) abhaken.

**Ziel:** Die Werkzeugleiste sitzt immer fest an einer der vier Kanten des Editors, nie schwebend. Sichtbarkeit einstellbar: immer, nur in der Nähe, gar nicht. Die Block-Werkzeuge (Tabelle, Code, Formel) wandern in diese Randleiste und ersetzen die schwebende Leiste neben dem Block.

**Architektur:** Die alte Leiste wird vollständig ersetzt (Breaking Change, keine Migration). `editor.toolbar_mode` hat die Werte `always`, `near` und `never`; `editor.block_toolbar` entfällt. `editor.toolbar_dock` bleibt unverändert. „Immer“ nimmt dem Editor Platz (`toolbar::beside`, wie heute). „In der Nähe“ legt die Leiste als Überlagerung (`deferred` + `anchored`) an die Kante und blendet sie ein, sobald die Maus in einem Streifen an dieser Kante ist. `beside_block` entfällt, `toolbar_groups` liefert in beiden Modi alle Gruppen (Block-Werkzeuge zuerst, dann Format, Absatz, Neu).

**Tech Stack:** Rust, gpui, gpui_kit; Tests mit `#[gpui::test]`.

**Spec:** Unterhaltung vom 2026-12-16 (Zusammenfassung oben). Arbeitsgrundlage: Branch `roadmap-checklist` (PR #41) bzw. `main` nach dessen Merge.

## Global Constraints

- UI-Texte, Kommentare und Doku auf Deutsch, wie im Rest des Repos.
- Breaking Changes sind ausdrücklich erlaubt: `editor.block_toolbar` wird gelöscht, keine Migration, kein Lesen alter Werte. Ein unbekannter Wert von `editor.toolbar_mode` (auch das alte `"blocks"`) fällt auf den Standard `near` zurück.
- Standardwert von `editor.toolbar_mode`: `"near"` (entspricht dem Verhalten des alten Standards „blocks“: nicht dauerhaft sichtbar).
- `DockToolbar{Left,Right,Top,Bottom}` bleiben unverändert. `ToggleToolbar` (Strg+Alt+K) schaltet `never` ↔ `always`: war sie `near` oder `always`, wird sie `never`; war sie `never`, wird sie `always`. `app::tests::toolbar_actions_are_saved` wird entsprechend angepasst.
- Alle vier Kanten gelten in beiden Modi, auch beim Ziehen am Griff.
- Vor jedem Commit: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`.

## Review Focus

- Maus verlässt das Editorfenster, während die Leiste in „In der Nähe“ offen ist: Leiste schließt, bleibt nicht hängen.
- Ziehen am Griff in „In der Nähe“: Leiste bleibt während des Ziehens sichtbar, auch wenn die Maus den Kantenstreifen verlässt.
- Leiste offen, Maus über der Leiste selbst (Tooltip, Klick auf Knopf): kein Flackern, Klick geht nicht an den Editor durch.
- Editor ohne Fokus oder ohne Notiz: keine Leiste, kein Absturz.
- Alter Wert `"blocks"` oder ein übrig gebliebenes `editor.block_toolbar` in der Einstellungsdatei: kein Absturz, Modus fällt auf „In der Nähe“, der alte Schlüssel wird ignoriert.

---

### Task 1: Modus-Modell (`always` | `near`)

**Files:**
- Modify: `src/editor/view/toolbar.rs`, `src/editor/view.rs` (EditorOptions, Zeilen ~95–98, 133–134, 167–168), `src/settings/schema.rs` (Zeilen 139, 249–251), `src/app.rs` (Zeilen ~3535, 4167–4170, 5745–5751)
- Test: `src/editor/view/toolbar.rs` (`mod tests`)

**Interfaces:**
- Produces: `pub enum Mode { Always, Near, Never }` in `toolbar.rs` mit `Mode::parse(&str) -> Mode` (`"always"` → `Always`, `"never"` → `Never`, sonst `Near`); `EditorOptions.toolbar_mode: toolbar::Mode` ersetzt `block_toolbar` und `toolbar_always`.

- [ ] **Step 1: Test schreiben** `mode_parses_always_and_never_and_treats_everything_else_as_near` in `toolbar.rs`: `Mode::parse("always") == Always`; `"never"` → `Never`; `"near"`, `"blocks"`, `""`, `"xyz"` → `Near`.
- [ ] **Step 2:** `cargo test mode_parses` – erwartet: Kompilierfehler (Typ fehlt).
- [ ] **Step 3:** `Mode` samt `parse` implementieren; in `EditorOptions`: die Felder `block_toolbar` und `toolbar_always` durch `toolbar_mode` ersetzen (Doc-Kommentar anpassen, Default `Mode::Near`, `from_store` mit `Mode::parse(store.get_str("editor.toolbar_mode"))`). In `toolbar.rs` `toolbar_elements` gibt bei `Never` `(None, None)` zurück; übrige Verwendungen von `toolbar_always` vorläufig auf `toolbar_mode == Mode::Always` umstellen, damit es kompiliert. In `app.rs` `ToggleToolbar` wie in den Constraints umsetzen, `editor.block_toolbar` aus Liste (~3535) und Test (~5751) streichen, im Test stattdessen `editor.toolbar_mode` prüfen.
- [ ] **Step 4:** `src/settings/schema.rs`: `TOOLBAR_MODE` = `[("near", "In der Nähe"), ("always", "Immer"), ("never", "Nie")]`, Standard `s("near")`; der Eintrag `editor.block_toolbar` wird gelöscht. Text von `editor.toolbar_mode` (Titel „Werkzeugleiste“) → „Leiste mit Format, Einfügen und den Werkzeugen des Blocks unter dem Cursor (Tabelle, Code, Formel). „Immer“ hält sie am Rand und nimmt dem Editor Platz. „In der Nähe“ blendet sie ein, wenn die Maus an die Kante kommt. „Nie“ blendet sie aus.“; Text von `editor.toolbar_dock` → „Kante, an der die Leiste sitzt: links, rechts, oben oder unten. Am Griff ziehen rastet sie an einer Kante ein.“ Es gibt weiterhin einen Schema-/Settings-Test über alle Einträge; `cargo test settings` muss grün bleiben.
- [ ] **Step 5:** `cargo test -- mode_parses settings` → PASS. Commit `Werkzeugleiste: Modus „In der Nähe“ im Modell`.

### Task 2: Schwebende Block-Leiste entfernen, Block-Werkzeuge in die Randleiste

**Files:**
- Modify: `src/editor/view/toolbar.rs` (`toolbar_groups`, `toolbar_elements`, `beside_block` löschen, `Dock::nearest`), `src/editor/view.rs` (Test ab Zeile ~9292)
- Test: `src/editor/view.rs`

**Interfaces:**
- Consumes: `Mode` aus Task 1.
- Produces: `Dock::nearest(p: Point<Pixels>, area: Bounds<Pixels>) -> Dock` (ohne `sides_only`); `toolbar_groups` ohne Bedingung für Format/Absatz/Neu.

- [ ] **Step 1: Tests anpassen/neu.** In `toolbar.rs` `dragging_snaps_to_the_nearest_edge`: die beiden `sides`-Zeilen entfernen, `at` ohne dritten Parameter. In `view.rs` `the_toolbar_shows_in_blocks_only_unless_set_to_always` ersetzen durch `the_toolbar_sits_at_the_edge_in_always_mode_with_block_tools_inside_a_block`: Modus `Always`, Notiz „Text\n\n```rust\nfn a() {}\n```\n“; im Fließtext (Offset 0) existiert `block-bar` und `block-group-Format`, aber nicht `block-group-Code`; im Code-Block (Offset 14) existieren `block-group-Code` und `block-group-Format`. Zusätzlich: die Leiste liegt bei Dock `Left` am linken Rand (`bounds.left() == editor-left`), bei `Bottom` am unteren.
- [ ] **Step 2:** `cargo test -- the_toolbar_sits dragging_snaps` – erwartet FAIL/Kompilierfehler.
- [ ] **Step 3:** `beside_block` und den `!self.focused`-Zweig samt `(Some, None)`-Rückgabe entfernen; `toolbar_elements` liefert nur noch `Option<AnyElement>` für die angedockte Leiste (Aufrufstelle `view.rs` ~6258 anpassen, `block_bar`-Variable dort entfällt). `toolbar_groups`: Format/Absatz/Neu immer anhängen. `Dock::nearest` und `toolbar_drag_element` ohne `sides_only`. Tote Konstanten/Imports entfernen (Clippy).
- [ ] **Step 4:** `cargo test -- editor::view toolbar` → PASS. Commit `Werkzeugleiste: Block-Werkzeuge in der Randleiste, schwebende Leiste entfernt`.

### Task 3: „In der Nähe“ – Einblenden an der Kante

**Files:**
- Modify: `src/editor/view/toolbar.rs`, `src/editor/view.rs` (Feld `toolbar_near: bool` in `EditorView`, Init ~3085, Mausbehandlung am Wurzelelement ~6745)
- Test: `src/editor/view/toolbar.rs`, `src/editor/view.rs`

**Interfaces:**
- Produces: `fn Dock::in_zone(self, p: Point<Pixels>, area: Bounds<Pixels>) -> bool` (Maus im Streifen der Breite `ZONE = BAR_W + 12.` px an der Kante `self`, Grenze inklusive); `EditorView.toolbar_near: bool`.
- Verhalten: `Always` → angedockt über `beside` (wie bisher). `Near` → bei `toolbar_near || toolbar_drag.is_some()` als `deferred(anchored())` an die Kante gelegt, Größe wie `toolbar_drag_element` (Höhe des Editors bei senkrecht, Breite bei waagerecht), mit `.occlude()` und `shadow_md()`, sonst `None`. Der Editor wird nicht verschoben.

- [ ] **Step 1: Tests.** `in_zone_covers_only_the_strip_at_the_chosen_edge` (Bereich `Bounds` 100,50 / 800×600): Dock Left: Punkt (110, 300) → true, (100 + ZONE, 300) → true, (100 + ZONE + 1, 300) → false; Right/Top/Bottom analog; Punkt außerhalb des Bereichs → false. In `view.rs`: `near_mode_shows_the_bar_only_while_the_mouse_is_at_the_edge`: Modus `Near`, Dock `Right`; gezeichnet ohne Mausbewegung → kein `block-bar`; `simulate_mouse_move` in den Streifen → `block-bar` da und Editor-Textbreite unverändert (`text_bounds` gleich vorher); Maus in die Mitte → wieder weg; Maus in den Streifen, dann `MouseExited`/Verlassen des Fensters → weg; während `toolbar_drag = Some(..)` bleibt die Leiste sichtbar auch mit Maus in der Mitte.
- [ ] **Step 2:** `cargo test -- in_zone near_mode` – erwartet FAIL.
- [ ] **Step 3:** `Dock::in_zone` implementieren. In `EditorView` auf dem Wurzelelement `on_mouse_move` (setzt `toolbar_near = mode == Near && dock.in_zone(pos, self.scroll.bounds())`, `cx.notify()` nur bei Änderung) und `on_hover(false)` (setzt `toolbar_near = false`). Die Leiste selbst liegt im Streifen, bleibt also offen, solange die Maus darüber ist. `toolbar_elements` um den `Near`-Zweig ergänzen; `toolbar_drag_element` bleibt, die Leiste bleibt via `toolbar_drag.is_some()` sichtbar.
- [ ] **Step 4:** `cargo test -- editor::view toolbar` → PASS. Commit `Werkzeugleiste: Einblenden in der Nähe der Kante`.

### Task 4: Einstellungen, Doku, Roadmap, Abschluss

**Files:**
- Modify: `docs/roadmap.md`, `src/roadmap.rs` (nur falls der Test `embedded_roadmap_…` bricht), `src/app.rs` (nur Kommentare/Tests, die „blocks“ nennen)
- Test: `src/settings/store.rs`/`schema` Tests, `src/roadmap.rs`

- [ ] **Step 1:** Test `an_old_blocks_mode_in_the_settings_file_falls_back_to_near` in `view.rs`: Store mit `editor.toolbar_mode = "blocks"` → `EditorOptions::from_store(..).toolbar_mode == Mode::Near`; Test `never_hides_the_toolbar` (Modus `Never`: auch in einem Code-Block kein `block-bar`, auch nicht mit Maus am Rand).
- [ ] **Step 2:** Mit `grep -rn '"blocks"\|block_toolbar\|toolbar_always\|beside_block' src docs README.md` nach Resten suchen und bereinigen.
- [ ] **Step 3:** `docs/roadmap.md`: die zwei Punkte „Werkzeugleiste: Sichtbarkeit einstellbar …“ und „Werkzeugleiste: Position einstellbar …“ aus „Editor“ nach „Fertig“ verschieben und mit `[x]` abhaken; „Werkzeugleiste mit frei wählbaren Knöpfen“ bleibt offen (der Roadmap-Test verlangt „werkzeugleiste“ unter den offenen Punkten).
- [ ] **Step 4:** Volle Prüfung: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` → alles grün. App starten (Skill `run`), Modus „In der Nähe“ und „Immer“ in allen vier Kanten sowie in Tabelle, Code, Formel von Hand ansehen, Screenshot prüfen.
- [ ] **Step 5:** Commit `Werkzeugleiste am Rand: Doku und Roadmap`, Branch pushen, PR öffnen, CI abwarten.

## Selbstprüfung

- Sichtbarkeit (immer / in der Nähe / nie) → Task 1 (ein Schlüssel `editor.toolbar_mode`, `block_toolbar` entfällt), Task 3 (Verhalten).
- Position oben/unten/links/rechts → bereits vorhanden, in Task 2 auch für „In der Nähe“ und ohne Sonderfall links/rechts.
- Nie schwebend, immer am Rand → Task 2 (`beside_block` entfällt), Task 3 (Überlagerung am Rand).
- Block-Werkzeuge in der Leiste → Task 2 (Gruppen immer, Block-Gruppe kontextabhängig).
