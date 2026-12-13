//! Debug-Modus: zeigt Hilfsflächen und Zustände, die sonst unsichtbar sind
//! (Sicherheitszone der Untermenüs, Zeigerweg, Wartezeiten). Aus: kein Zeichenaufwand.
//! shortcut: der Zustand gilt nur für die laufende Sitzung und wird nicht gespeichert.

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::PathBuf;

use gpui::{
    canvas, deferred, div, prelude::*, px, AnyElement, App, Bounds, Global, KeystrokeEvent, Pixels,
    Point, Size, Window,
};

use crate::theme::ThemeExt as _;

/// Wie viele Aktionen das Protokoll behält.
const ACTIONS: usize = 20;

/// Was die Klickflächen und das Protokoll sammeln.
#[derive(Default)]
struct DebugData {
    actions: VecDeque<String>,
    /// Klickflächen des letzten Zeichnens: Name und Lage.
    frames: Vec<(&'static str, Bounds<Pixels>)>,
    /// Vergleichsschlüssel für „Verlinkt von“.
    links: Vec<String>,
    /// Zuletzt gezeigte Zustandszeilen (Editor, Fokus), für die Datei.
    state: Vec<String>,
    file: Option<PathBuf>,
}

impl Global for DebugData {}

/// Umriss mit Namen über einer Klickfläche; `focused` hebt den Bereich mit dem
/// Fokus hervor. Aus: nichts. Kein Zeiger-Handler, verdeckt also keine Klicks.
pub fn frame(name: &'static str, focused: bool, cx: &App) -> Option<AnyElement> {
    if !enabled(cx) {
        return None;
    }
    let theme = cx.theme();
    let color = if focused {
        theme.danger
    } else {
        theme.git_modified
    };
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .map(|d| if focused { d.border_2() } else { d.border_1() })
            .border_color(color)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        cx.default_global::<DebugData>().frames.push((name, bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .text_size(px(9.))
                    .text_color(color)
                    .whitespace_nowrap()
                    .child(name),
            )
            .into_any_element(),
    )
}

/// Zeile für das Protokoll. Getippter Text kommt nie hinein (Notizinhalt):
/// ohne Aktion nur Kürzel mit Strg oder Cmd, die nicht als Zeichen gelten.
fn keystroke_line(
    keys: &str,
    action: Option<&str>,
    shortcut: bool,
    context: &str,
) -> Option<String> {
    match action {
        Some(a) => Some(format!("{keys} → {a} · {context}")),
        None if shortcut => Some(format!("{keys} → (keine Aktion) · {context}")),
        None => None,
    }
}

/// Beobachter für Tastenkürzel samt ausgelöster Aktion und Fokusziel.
pub fn record_keystroke(ev: &KeystrokeEvent, cx: &mut App) {
    if !enabled(cx) {
        return;
    }
    let m = ev.keystroke.modifiers;
    let typed = ev.input_preference == gpui::InputPreference::CharacterInput;
    let context: Vec<String> = ev
        .context_stack
        .iter()
        .filter_map(|c| c.primary().map(|e| e.key.to_string()))
        .collect();
    if let Some(line) = keystroke_line(
        &ev.keystroke.unparse(if cfg!(target_os = "macos") {
            gpui::OperatingSystem::Mac
        } else {
            gpui::OperatingSystem::Windows
        }),
        ev.action.as_ref().map(|a| a.name()),
        (m.control || m.platform) && !typed,
        &context.join(" > "),
    ) {
        record(line, cx);
    }
}

/// Nimmt eine ausgelöste Aktion ins Protokoll (und in die Datei, falls an).
pub fn record(line: String, cx: &mut App) {
    if !enabled(cx) {
        return;
    }
    let data = cx.default_global::<DebugData>();
    if let Some(path) = &data.file {
        let text = std::iter::once(&line)
            .chain(&data.state)
            .fold(String::new(), |all, l| all + l + "\n");
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if let Err(e) = written {
            data.file = None;
            data.actions
                .push_back(format!("Protokoll nicht schreibbar: {}", e.kind()));
        }
    }
    data.actions.push_back(line);
    while data.actions.len() > ACTIONS {
        data.actions.pop_front();
    }
    cx.refresh_windows();
}

/// Schlüssel für „Verlinkt von“ (nur Anzeige, nie in der Datei: Pfade).
pub fn set_link_keys(lines: Vec<String>, cx: &mut App) {
    cx.default_global::<DebugData>().links = lines;
    cx.refresh_windows();
}

#[cfg(test)]
pub fn test_data(cx: &mut App) -> (Vec<String>, Vec<String>) {
    let data = cx.default_global::<DebugData>();
    (data.actions.iter().cloned().collect(), data.links.clone())
}

/// Die kleinste Fläche unter dem Zeiger mit Größe und Abständen zum Fensterrand.
fn measure(
    frames: &[(&'static str, Bounds<Pixels>)],
    at: Point<Pixels>,
    window: Size<Pixels>,
) -> Option<String> {
    let area = |b: &Bounds<Pixels>| f32::from(b.size.width) * f32::from(b.size.height);
    let (name, b) = frames
        .iter()
        .filter(|(_, b)| b.contains(&at))
        .min_by(|a, b| area(&a.1).total_cmp(&area(&b.1)))?;
    Some(format!(
        "{name}: {:.0} × {:.0} · Rand L {:.0} O {:.0} R {:.0} U {:.0}",
        f32::from(b.size.width),
        f32::from(b.size.height),
        f32::from(b.origin.x),
        f32::from(b.origin.y),
        f32::from(window.width - b.right()),
        f32::from(window.height - b.bottom()),
    ))
}

/// Das Debug-Feld: auf der Fensterhälfte ohne Zeiger (oben rechts, unten links). `state` sind die
/// Zeilen zu Editor und Fokus, `log_path` das Ziel der Protokolldatei.
pub fn panel(
    state: Vec<String>,
    log_path: Option<PathBuf>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if !enabled(cx) {
        return None;
    }
    let at = window.mouse_position();
    let viewport = window.viewport_size();
    let data = cx.default_global::<DebugData>();
    let frames = std::mem::take(&mut data.frames);
    data.state = state.clone();
    let mut lines = state;
    lines.extend(measure(&frames, at, viewport));
    lines.extend(data.links.iter().cloned());
    lines.extend(data.actions.iter().cloned());
    let logging = data.file.is_some();
    let theme = cx.theme();
    let button = div()
        .id("debug-log-file")
        .cursor_pointer()
        .text_color(theme.accent)
        .child(if logging {
            "Protokoll in Datei (debug.log): an"
        } else {
            "Protokoll in Datei (debug.log): aus"
        })
        .on_click(move |_, _, cx| {
            cx.default_global::<DebugData>().file = (!logging).then(|| log_path.clone()).flatten();
            cx.refresh_windows();
        });
    let on_top = at.y > viewport.height / 2.;
    let panel = div()
        .id("debug-panel")
        .absolute()
        // Unten links: rechts unten stehen die Meldungen (Link-Spur).
        .map(|d| {
            if on_top {
                d.top(px(40.)).right(px(8.))
            } else {
                d.bottom(px(40.)).left(px(8.))
            }
        })
        .max_w(px(520.))
        .p_2()
        .bg(theme.bg_sidebar)
        .border_1()
        .border_color(theme.git_modified)
        .text_size(px(11.))
        .text_color(theme.fg_default)
        .flex()
        .flex_col()
        .child(button)
        .children(lines.into_iter().map(|l| div().child(l)));
    Some(deferred(panel).with_priority(10).into_any_element())
}

pub struct DebugMode(pub bool);

impl Global for DebugMode {}

/// Ob der Debug-Modus an ist.
pub fn enabled(cx: &App) -> bool {
    cx.try_global::<DebugMode>().is_some_and(|d| d.0)
}

/// Schaltet um und gibt den neuen Zustand zurück.
pub fn toggle(cx: &mut App) -> bool {
    let on = !enabled(cx);
    cx.set_global(DebugMode(on));
    cx.refresh_windows();
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_never_reaches_the_log() {
        assert_eq!(keystroke_line("a", None, false, "Editor"), None);
        assert_eq!(
            keystroke_line("ctrl-q", None, true, "Editor").as_deref(),
            Some("ctrl-q → (keine Aktion) · Editor")
        );
        assert_eq!(
            keystroke_line("f6", Some("NextRegion"), false, "Workspace").as_deref(),
            Some("f6 → NextRegion · Workspace")
        );
    }

    #[test]
    fn measure_reports_the_smallest_frame_under_the_pointer() {
        let at = |x, y, w, h| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)));
        let frames = [
            ("Leiste", at(0., 0., 200., 600.)),
            ("Tab", at(10., 10., 80., 30.)),
        ];
        let win = gpui::size(px(800.), px(600.));
        assert_eq!(
            measure(&frames, gpui::point(px(20.), px(20.)), win).unwrap(),
            "Tab: 80 × 30 · Rand L 10 O 10 R 710 U 560"
        );
        assert_eq!(measure(&frames, gpui::point(px(500.), px(20.)), win), None);
    }

    #[gpui::test]
    fn the_log_keeps_twenty_lines_and_writes_them_to_the_file(cx: &mut gpui::TestAppContext) {
        let dir = crate::test_keys::tempdir();
        let path = dir.path().join("debug.log");
        cx.update(|cx| {
            record("aus".into(), cx);
            toggle(cx);
            cx.default_global::<DebugData>().file = Some(path.clone());
            for i in 0..25 {
                record(format!("Zeile {i}"), cx);
            }
            let data = cx.default_global::<DebugData>();
            assert_eq!(data.actions.len(), ACTIONS);
            assert_eq!(data.actions[0], "Zeile 5");
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 25);
    }

    #[gpui::test]
    fn toggling_flips_the_global_flag(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert!(!enabled(cx));
            assert!(toggle(cx));
            assert!(enabled(cx));
            assert!(!toggle(cx));
        });
    }
}
