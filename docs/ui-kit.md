# UI Kit: GPUI Kit unter dem App-Theme

Stand 2026-12-12. Phase 2, Task 7 des Plans.

## Versionen

| Teil | Version | Quelle | Lizenz |
|------|---------|--------|--------|
| `gpui` (Paket `gpui-pre`), `gpui_platform` (Paket `gpui-pre-platform`) | =0.3.16 | crates.io | Apache-2.0 |
| `gpui-kit` | 0.13.0, ohne Standard-Features (`gpui-pre`, `component`, `assets`) | crates.io, Edition 2024 | Apache-2.0 |
| `gpui-component` (Bausteine des Kits) | 0.13.0 | crates.io | Apache-2.0 |

**Wichtig:** Das Kit hängt nicht am offiziellen `gpui 0.3.0`, sondern an `gpui-pre =0.3.16`, einem eigenen Paket mit anderen Typen. Mit beiden Versionen im Graph passen `Hsla` und `Pixels` nicht zusammen. Deshalb nutzt die App jetzt dasselbe Paket (`package = "gpui-pre"`), weiter nur von crates.io. Der Code kompilierte ohne Änderung, alle Tests sind grün. Die Kit-Standard-Features sind aus, damit kein zusätzliches X11-Backend im Build landet. Folge: Das Kit gibt die GPUI-Version vor. Ein Kit-Update kann ein gleichzeitiges Update von `gpui-pre` erzwingen.

Spike: `src/ui/kit_theme.rs` setzt Kit-Theme aus dem App-`Theme`. Test `kit_button_uses_app_tokens_in_light_and_dark` ist grün. Ein echter Button im Fenster ist noch nicht gerendert.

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

## Stand der Migration

Umgestellt: Button, Schalter, Tag, segmentierte Auswahl, Theme-Schicht (`src/ui/kit_theme.rs`).
Bewusst eigen geblieben: Menüs (Safe Triangle, Tippsuche), Spinner und Tooltip (Design System), Icon-Auswahl und Farbwähler (Entscheidung von Vinc: gefallen im Kit nicht).
Offen: Eingabefeld, Scrollbalken, Auswahllisten, Palette, Dialoge (brauchen `Root` im Fenster).
