//! Debug-Modus: zeigt Hilfsflächen und Zustände, die sonst unsichtbar sind
//! (Sicherheitszone der Untermenüs, Zeigerweg, Wartezeiten). Aus: kein Zeichenaufwand.
//! shortcut: der Zustand gilt nur für die laufende Sitzung und wird nicht gespeichert.

use std::collections::{HashMap, VecDeque};
use std::io::Write as _;
use std::path::PathBuf;

use gpui::{
    canvas, deferred, div, prelude::*, px, AnyElement, App, Bounds, Global, KeystrokeEvent, Pixels,
    Point, Size, Window, WindowId,
};

use crate::theme::ThemeExt as _;

/// Wie viele Aktionen das Protokoll behält.
const ACTIONS: usize = 20;

/// Was die Klickflächen und das Protokoll sammeln.
#[derive(Default)]
struct DebugData {
    actions: VecDeque<String>,
    /// Klickflächen des laufenden Zeichnens, je Fenster.
    frames: HashMap<WindowId, Vec<Frame>>,
    /// Flächen und Anzeige des zuletzt gebauten Felds, je Fenster.
    shown: HashMap<WindowId, (Vec<Frame>, View)>,
    /// Vergleichsschlüssel für „Verlinkt von“.
    links: Vec<String>,
    /// Zuletzt gezeigte Zustandszeilen (Editor, Fokus), für die Datei.
    state: Vec<String>,
    /// Die Zustandszeilen, die schon in der Datei stehen.
    written: Vec<String>,
    file: Option<PathBuf>,
}

impl Global for DebugData {}

type Frame = (&'static str, Bounds<Pixels>);

/// Was am Feld vom Zeiger abhängt: Maßzeile und ob es oben steht.
type View = (Option<String>, bool);

fn view(frames: &[Frame], at: Point<Pixels>, window: Size<Pixels>) -> View {
    (measure(frames, at, window), at.y > window.height / 2.)
}

/// Ohne Doppelte: ein Fenster ohne Feld leert die Liste nie.
fn add_frame(frames: &mut Vec<Frame>, frame: Frame) {
    if !frames.contains(&frame) {
        frames.push(frame);
    }
}

/// Ob die Zeigerbewegung das Feld ändert; nur dann lohnt neues Zeichnen.
pub fn pointer_moved(at: Point<Pixels>, window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    cx.try_global::<DebugData>()
        .and_then(|d| d.shown.get(&id))
        .is_none_or(|(frames, shown)| view(frames, at, window.viewport_size()) != *shown)
}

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
                    move |bounds, window, cx| {
                        let id = window.window_handle().window_id();
                        let data = cx.default_global::<DebugData>();
                        add_frame(data.frames.entry(id).or_default(), (name, bounds));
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
/// Zeicheneingaben gar nicht, bloße Zeichentasten mit Aktion ohne das Zeichen,
/// ohne Aktion nur Kürzel mit Strg oder Cmd.
fn keystroke_line(
    keys: &str,
    action: Option<&str>,
    shortcut: bool,
    typed: bool,
    bare_char: bool,
    context: &str,
) -> Option<String> {
    if typed {
        return None;
    }
    let keys = if bare_char { "(Zeichen)" } else { keys };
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
        m.control || m.platform,
        typed,
        ev.keystroke.key.chars().count() == 1 && !(m.control || m.platform),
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
        let state: &[String] = if data.state == data.written {
            &[]
        } else {
            &data.state
        };
        let text = std::iter::once(&line)
            .chain(state)
            .fold(String::new(), |all, l| all + l + "\n");
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        if written.is_ok() {
            data.written.clone_from(&data.state);
        }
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

fn toggle_log(file: &mut Option<PathBuf>, path: &Option<PathBuf>) {
    *file = match file {
        Some(_) => None,
        None => path.clone(),
    };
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
    let id = window.window_handle().window_id();
    let frames = data.frames.remove(&id).unwrap_or_default();
    let shown = view(&frames, at, viewport);
    let (size_line, on_top) = shown.clone();
    data.shown.insert(id, (frames, shown));
    data.state = state.clone();
    let mut lines = state;
    lines.extend(size_line);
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
            toggle_log(&mut cx.default_global::<DebugData>().file, &log_path);
            cx.refresh_windows();
        });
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
    fn two_clicks_without_a_redraw_switch_the_log_on_and_off() {
        let path = Some(PathBuf::from("debug.log"));
        let mut file = None;
        toggle_log(&mut file, &path);
        assert_eq!(file, path);
        toggle_log(&mut file, &path);
        assert_eq!(file, None);
    }

    #[gpui::test]
    fn a_failed_write_keeps_the_state_for_the_next_try(cx: &mut gpui::TestAppContext) {
        let dir = crate::test_keys::tempdir();
        cx.update(|cx| {
            toggle(cx);
            let data = cx.default_global::<DebugData>();
            data.state = vec!["Fokus: Editor".into()];
            // Ein Ordner als Ziel: das Schreiben scheitert.
            data.file = Some(dir.path().to_path_buf());
            record("a".into(), cx);
            let data = cx.default_global::<DebugData>();
            assert!(data.file.is_none() && data.written.is_empty());
        });
    }

    #[test]
    fn typed_text_never_reaches_the_log() {
        assert_eq!(
            keystroke_line("a", None, false, false, true, "Editor"),
            None
        );
        // AltGr-Zeichen: getippt, auch wenn Strg gemeldet wird oder eine Aktion greift.
        assert_eq!(
            keystroke_line("ctrl-alt-q", Some("X"), true, true, false, "Editor"),
            None
        );
        assert_eq!(
            keystroke_line("?", Some("ShowHotkeys"), false, false, true, "Tree").as_deref(),
            Some("(Zeichen) → ShowHotkeys · Tree")
        );
        assert_eq!(
            keystroke_line("ctrl-q", None, true, false, false, "Editor").as_deref(),
            Some("ctrl-q → (keine Aktion) · Editor")
        );
        assert_eq!(
            keystroke_line("f6", Some("NextRegion"), false, false, false, "Workspace").as_deref(),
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
        // Bewegung in derselben Fläche und Fensterhälfte: nichts neu zu zeichnen.
        let seen = |x, y| view(&frames, gpui::point(px(x), px(y)), win);
        assert_eq!(seen(20., 20.), seen(30., 25.));
        assert_ne!(seen(20., 20.), seen(150., 20.));
        assert_ne!(seen(500., 20.), seen(500., 400.));
        let mut list = frames.to_vec();
        add_frame(&mut list, frames[0]);
        assert_eq!(list.len(), 2);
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
        // Unveränderter Zustand steht nur einmal in der Datei.
        cx.update(|cx| {
            cx.default_global::<DebugData>().state = vec!["Fokus: Editor".into()];
            record("a".into(), cx);
            record("b".into(), cx);
        });
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("Fokus: Editor").count(), 1, "{text}");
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
