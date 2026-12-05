use crate::actions::{FocusEditor, FocusSidebar, NewNote, NewTree, OpenPalette, ToggleSidebar};
use crate::editor::view::{
    editor_bindings, notes_moved, notify_disk_changed, EditorOptions, EditorView,
};
use crate::notes::tree::{EntryId, NodeKind};
use crate::theme::{init_fonts, register_fonts, set_theme, Fonts, Theme, ThemeExt, ThemeMode};
use crate::ui::context_menu::ContextMenuEnv;
use crate::ui::menu::MenuOptions;
use crate::ui::overlay::OverlayStack;
use crate::ui::palette::{registry_items, take_prefill_for, Palette};
use crate::views::sidebar::{breadcrumb, SidebarEvent, SidebarOptions, SidebarView};
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    Subscription, Window, WindowBounds, WindowOptions,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Root-View: Seitenleiste plus Seite.
pub struct Staged {
    sidebar_visible: bool,
    focus: FocusHandle,
    overlay: Entity<OverlayStack>,
    sidebar: Option<Entity<SidebarView>>,
    /// Die als Seite geöffnete Notiz.
    page: Option<EntryId>,
    editor: Option<Entity<EditorView>>,
    editor_options: EditorOptions,
    _sidebar_events: Option<Subscription>,
}

/// Ordner der Notizen: die Einstellung `files.root` (`configured`, leer =
/// Standard), sonst `STAGED_NOTES_DIR`, sonst `Notizen` im Home-Verzeichnis.
/// Der Ordner wird nur bestimmt, nicht angelegt.
pub fn resolve_notes_root(
    configured: &str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        return Some(PathBuf::from(configured.trim()));
    }
    if let Some(dir) = env("STAGED_NOTES_DIR").filter(|d| !d.trim().is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = env("HOME").or_else(|| env("USERPROFILE"))?;
    Some(Path::new(&home).join("Notizen"))
}

impl Staged {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let overlay = cx.new(|_| OverlayStack::new());
        overlay.update(cx, |stack, _| stack.set_root_focus(focus.clone()));
        // Kontextmenüs finden Overlay und Optionen über dieses Global. Die
        // Werte entsprechen den Standardwerten von `menus.*`, bis die App die
        // Einstellungen lädt.
        cx.set_global(ContextMenuEnv {
            overlay: overlay.clone(),
            options: MenuOptions {
                close_on_leave: false,
                leave_grace: Duration::from_millis(300),
                submenu_delay: Duration::from_millis(120),
                safe_triangle: true,
                type_ahead: true,
            },
            mac: cfg!(target_os = "macos"),
            overrides: Rc::new(|_| None),
        });
        Self {
            sidebar_visible: true,
            focus,
            overlay,
            sidebar: None,
            page: None,
            editor: None,
            editor_options: EditorOptions::default(),
            _sidebar_events: None,
        }
    }

    /// Wie `new`, mit dem Notizbaum unter `root` in der Seitenleiste.
    pub fn with_root(root: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut staged = Self::new(window, cx);
        let overlay = staged.overlay.clone();
        match SidebarView::open_root(root, SidebarOptions::default(), overlay, cx) {
            Ok(sidebar) => staged.attach_sidebar(sidebar, window, cx),
            Err(err) => eprintln!("Notizordner {} nicht lesbar: {err}", root.display()),
        }
        staged
    }

    fn attach_sidebar(
        &mut self,
        sidebar: Entity<SidebarView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._sidebar_events = Some(cx.subscribe_in(
            &sidebar,
            window,
            |this, sidebar, ev: &SidebarEvent, _, cx| {
                match ev {
                    SidebarEvent::Open(id) => {
                        this.page = Some(*id);
                        let path = sidebar.read(cx).tree().get(*id).map(|e| e.path.clone());
                        this.editor = path.and_then(|p| this.open_editor(&p, cx));
                    }
                    SidebarEvent::Closed => {
                        this.page = None;
                        this.editor = None;
                    }
                    SidebarEvent::FilesChanged(paths) => notify_disk_changed(paths, cx),
                    SidebarEvent::PathsMoved(moves) => notes_moved(moves, cx),
                }
                cx.notify();
            },
        ));
        self.sidebar = Some(sidebar);
    }

    fn open_editor(&self, path: &Path, cx: &mut App) -> Option<Entity<EditorView>> {
        match EditorView::open(path, self.editor_options.clone(), cx) {
            Ok(editor) => Some(editor),
            Err(err) => {
                eprintln!("Notiz {} nicht lesbar: {err}", path.display());
                None
            }
        }
    }

    /// Öffnet die Palette aus jedem Kontext; `Esc` gibt den Fokus an die
    /// Stelle zurück, an der der Nutzer war.
    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefill = take_prefill_for(&self.overlay, cx);
        let restore = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let items = registry_items(&|_| None, cfg!(target_os = "macos"));
        Palette::open(&self.overlay, items, &prefill, restore, window, cx);
    }

    /// Neue Notiz/neuer Ordner aus jedem Kontext: die Seitenleiste legt an und
    /// startet das Benennen.
    fn new_entry(&mut self, kind: NodeKind, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_visible = true;
        if let Some(sb) = self.sidebar.clone() {
            sb.update(cx, |sb, cx| sb.new_entry(kind, window, cx));
        }
        cx.notify();
    }

    pub fn sidebar_visible(&self) -> bool {
        self.sidebar_visible
    }
}

impl Render for Staged {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fonts = cx.global::<Fonts>();
        let ui_font = fonts.families.ui.clone();
        let display_font = fonts.families.display.clone();
        let display_weight = fonts.display_weight(FontWeight::BOLD);
        let h2 = fonts.scale.h2;
        let page = self.sidebar.as_ref().zip(self.page).and_then(|(sb, id)| {
            let title = sb.read(cx).tree().get(id)?.title.clone();
            Some((sb.clone(), id, title))
        });
        let header = match page {
            Some((sb, id, title)) => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(breadcrumb(&sb, id, cx))
                .child(
                    div()
                        .font_family(display_font)
                        .font_weight(display_weight)
                        .text_size(h2)
                        .child(title),
                )
                .into_any_element(),
            None => div()
                .font_family(display_font)
                .font_weight(display_weight)
                .text_size(h2)
                .child("Staged")
                .into_any_element(),
        };
        div()
            .id("staged-root")
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_visible = !this.sidebar_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSidebar, window, cx| {
                this.sidebar_visible = true;
                if let Some(sb) = &this.sidebar {
                    let focus = sb.read(cx).focus_handle().clone();
                    window.focus(&focus, cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusEditor, window, cx| {
                if let Some(editor) = &this.editor {
                    let focus = editor.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| {
                this.new_entry(NodeKind::Node, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewTree, window, cx| {
                this.new_entry(NodeKind::Tree, window, cx)
            }))
            .flex()
            .size_full()
            .bg(theme.bg_canvas)
            .text_color(theme.fg_default)
            .font_family(ui_font)
            .when(self.sidebar_visible(), |d| {
                d.child(
                    div()
                        .w(px(272.))
                        .h_full()
                        .flex_none()
                        .bg(theme.bg_sidebar)
                        .border_r_1()
                        .border_color(theme.border_default)
                        .children(self.sidebar.clone()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div().w_full().flex().justify_center().px_6().pt_6().child(
                            div()
                                .w_full()
                                .max_w(px(self.editor_options.page_width))
                                .child(header),
                        ),
                    )
                    .children(
                        self.editor
                            .clone()
                            .map(|e| div().flex_1().min_h_0().child(e)),
                    ),
            )
            .child(self.overlay.clone())
    }
}

pub fn open_main_window(cx: &mut App) {
    if let Err(err) = register_fonts(cx) {
        eprintln!("Schriften konnten nicht geladen werden: {err}");
    }
    let system_dark = matches!(
        cx.window_appearance(),
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    init_fonts(cx);
    set_theme(Theme::from_mode(ThemeMode::System, system_dark), cx);
    let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
    let (bindings, _conflicts) = crate::keymap::build_keymap(&|_| None, cx);
    cx.bind_keys(bindings);
    cx.bind_keys(editor_bindings());
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Staged".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| match resolve_notes_root("", &|k| std::env::var(k).ok()) {
            Some(root) => cx.new(|cx| Staged::with_root(&root, window, cx)),
            None => cx.new(|cx| Staged::new(window, cx)),
        },
    )
    .detach_and_log_err(cx);
    cx.activate(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_root_prefers_env_override_then_home() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let both = env(&[("STAGED_NOTES_DIR", "/x/n"), ("HOME", "/h")]);
        assert_eq!(resolve_notes_root("", &both), Some(PathBuf::from("/x/n")));
        let home = env(&[("STAGED_NOTES_DIR", " "), ("HOME", "/h")]);
        assert_eq!(
            resolve_notes_root("", &home),
            Some(PathBuf::from("/h/Notizen"))
        );
        assert_eq!(resolve_notes_root("", &env(&[])), None);
        assert_eq!(
            resolve_notes_root(" /conf ", &both),
            Some(PathBuf::from("/conf")),
            "files.root gewinnt"
        );
    }

    #[gpui::test]
    fn startup_with_a_missing_notes_root_does_not_touch_the_disk(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
        });
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Notizen");
        let r = root.clone();
        let window = cx.add_window(move |window, cx| Staged::with_root(&r, window, cx));
        assert!(!root.exists(), "Start legt nichts an");
        let sidebar = window
            .read_with(cx, |s, _| s.sidebar.clone().expect("Seitenleiste"))
            .unwrap();
        assert!(sidebar.read_with(cx, |s, _| s.tree().children(s.tree().root_id()).is_empty()));
        // Erst die erste Aktion des Nutzers legt den Ordner an.
        cx.simulate_keystrokes(window.into(), "ctrl-0 ctrl-n p enter");
        assert!(root.join("p.md").exists());
    }

    #[gpui::test]
    fn root_view_renders_sidebar_and_page(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
        });
        let window = cx.add_window(Staged::new);
        window
            .update(cx, |staged, _, _| assert!(staged.sidebar_visible()))
            .unwrap();
    }

    #[gpui::test]
    fn opening_a_note_shows_the_editor_and_typing_autosaves(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
        });
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let r = root.clone();
        let window = cx.add_window(move |window, cx| Staged::with_root(&r, window, cx));
        let sidebar = window
            .read_with(cx, |s, _| s.sidebar.clone().unwrap())
            .unwrap();
        assert!(window.read_with(cx, |s, _| s.editor.is_none()).unwrap());
        let id = sidebar.read_with(cx, |s, _| s.tree().children(s.tree().root_id())[0]);
        sidebar.update(cx, |s, cx| s.reveal_and_open(id, cx));
        cx.run_until_parked();
        assert!(window.read_with(cx, |s, _| s.editor.is_some()).unwrap());
        // Strg 1 setzt den Fokus in den Text, dort geht das Tippen ein.
        cx.simulate_keystrokes(window.into(), "ctrl-1");
        cx.simulate_input(window.into(), "x");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(root.join("Eins.md")).unwrap(),
            "xHallo"
        );
        // Die Datei ändert sich von außen: die offene Notiz lädt neu.
        std::fs::write(root.join("Eins.md"), "Extern").unwrap();
        let path = root.canonicalize().unwrap().join("Eins.md");
        sidebar.update(cx, |s, cx| {
            s.apply_fs_changes(
                &[crate::notes::storage::FsChange {
                    path,
                    kind: crate::notes::storage::FsChangeKind::Modified,
                }],
                cx,
            )
        });
        let editor = window
            .read_with(cx, |s, _| s.editor.clone().unwrap())
            .unwrap();
        let text = editor.read_with(cx, |e, cx| e.note().read(cx).buffer().text());
        assert_eq!(text, "Extern");
    }

    #[gpui::test]
    fn renaming_the_open_note_in_the_tree_redirects_the_editor(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            cx.bind_keys(editor_bindings());
        });
        let d = tempfile::tempdir().unwrap();
        let root = d.path().to_path_buf();
        std::fs::write(root.join("Eins.md"), "Hallo").unwrap();
        let r = root.clone();
        let window = cx.add_window(move |window, cx| Staged::with_root(&r, window, cx));
        let sidebar = window
            .read_with(cx, |s, _| s.sidebar.clone().unwrap())
            .unwrap();
        let id = sidebar.read_with(cx, |s, _| s.tree().children(s.tree().root_id())[0]);
        sidebar.update(cx, |s, cx| s.reveal_and_open(id, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "ctrl-0 f2");
        cx.simulate_input(window.into(), "Neu");
        cx.simulate_keystrokes(window.into(), "enter ctrl-1");
        cx.simulate_input(window.into(), "x");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(root.join("Neu.md")).unwrap(),
            "xHallo"
        );
        assert!(
            !root.join("Eins.md").exists(),
            "die alte Datei kommt nicht zurück"
        );
    }

    #[gpui::test]
    fn ctrl_k_opens_the_palette_in_the_real_root_view(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::theme::ActiveTheme(Theme::dark()));
            init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
        });
        let window = cx.add_window(Staged::new);
        cx.simulate_keystrokes(window.into(), "ctrl-k");
        let overlay = window.read_with(cx, |s, _| s.overlay.clone()).unwrap();
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 1);
        cx.simulate_keystrokes(window.into(), "escape");
        assert_eq!(overlay.read_with(cx, |o, _| o.len()), 0);
    }
}
