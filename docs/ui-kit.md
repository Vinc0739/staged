# UI Kit: GPUI Kit unter dem App-Theme

Stand 2026-12-12. Phase 2, Task 7 des Plans.

## Versionen

| Teil | Version | Quelle | Lizenz |
|------|---------|--------|--------|
| `gpui`, `gpui_platform` | 0.3.0 | crates.io (App ist umgestellt, 1923 Tests grün) | Apache-2.0 |
| `gpui-kit` | 0.13.0 | crates.io, Edition 2024 | Apache-2.0 |
| `gpui-component` (Bausteine des Kits) | 0.13.0 | crates.io | Apache-2.0 |

Das Kit löst im Probe-Projekt zusammen mit `gpui 0.3.0` zu genau einer GPUI-Version auf. Empfehlung: Kit 0.13 von crates.io, nicht Git `main` (keine Git-Links in der `Cargo.toml`). Noch nicht in die App eingebaut: Es fehlt der Spike (Button, siehe unten).

## Passt zum Design System

`gpui_component::theme::Theme` hat `radius`, `radius_lg`, `window_radius` (Standard 0) und `shadow: bool`. Radius 0 und kein Schatten außer Popover sind damit Theme-Werte, kein Umhüllen nötig. Farben kommen aus `ThemeColor`, die Schicht `kit_theme(&Theme)` (Task 8) übersetzt unsere Tokens.

## Abgleich mit `src/ui/*`

| Eigenbau | Kit-Baustein | Entscheidung |
|----------|--------------|--------------|
| `controls.rs` (Button, Schalter) | `button`, `switch`, `checkbox`, `radio` | ersetzen (zuerst) |
| `text_field.rs` | `input` | ersetzen, Tastenkürzel und IME-Verhalten vorher als Tests festhalten |
| `select_popup.rs`, `picker.rs` | `select`, `combobox` | ersetzen |
| `menu.rs`, `context_menu.rs` | `menu`, `popover` | ersetzen, Safe-Triangle aus `pointer.rs` zuerst als Test portieren |
| `confirm.rs`, `overlay.rs` | `dialog`, `sheet` | ersetzen |
| `tooltip.rs` | `tooltip`, `hover_card` | ersetzen |
| `palette.rs` | `command` | ersetzen, Fuzzy-Suche (`fuzzy-matcher`) bleibt unsere |
| `color_picker.rs`, `colour.rs` | `color_picker` | prüfen, Hell-Vorschau-Bug (Task 11) hängt daran |
| `scrollbar.rs` | `scroll` | ersetzen |
| `spinner.rs` | `spinner`, `progress` | ersetzen |
| `motion.rs` | `theme/motion.rs` | prüfen |
| `pointer.rs`, `measure.rs`, `adaptive.rs`, `action_row.rs` | kein Gegenstück | behalten |
| Baum, Editor, Notizkopf (`views/`) | `tree` existiert, Editor nicht | behalten, Baum später prüfen |

Reihenfolge der Migration: Button/Schalter, Eingabefeld, Auswahl, Menü, Dialog, Tooltip, Palette, Rest.

## Nächster Schritt (Spike)

Button aus dem Kit, gestylt über `Theme`, mit Test `kit_button_uses_app_tokens_in_light_and_dark`. Das kostet einen zusätzlichen Build von rund 800 Crates, daher getrennt von diesem Dokument.
