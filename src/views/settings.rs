//! Einstellungsdialog (`Strg ,`): links Kategorien, oben eine Suche über alle
//! Einstellungen, rechts Zeilen aus Beschriftung und Steuerung. Jede Änderung
//! wirkt sofort und wird über `SettingsEvent` an den Arbeitsbereich gemeldet,
//! der Datei-Watcher und Anwendung der Werte übernimmt.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    canvas, div, point, prelude::*, px, size, uniform_list, AnyElement, App, ClickEvent, Context,
    Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, PathPromptOptions, Render,
    ScrollHandle, ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window,
};
use gpui_kit::component::Disableable as _;
use toml::Value;

use crate::actions::{menu, OpenSettings};
use crate::app::{keymap_overrides, AppSettings};
use crate::appearance::{theme_key, theme_key_mode};
use crate::keymap::{conflict_with_slot, effective_keys_at};
use crate::keyspec::{format_keys, keys_from_press};
use crate::settings::browse::{self, ABOUT, GENERAL, KEYS_TAB};
use crate::settings::repo_sync::{self, EnableChoice, RepoSyncPlan};
use crate::settings::schema::{find, Kind, SettingDef, REGISTRY};
use crate::settings::transfer::{self, ImportPlan};
use crate::settings::{SettingsNotice, SettingsStore, Source};
use crate::theme::{FontFamilies, FontRole, ThemeExt};
use crate::themes::{self, ThemeData};
use crate::ui::controls::{
    button, segmented_with_disabled, switch, ButtonKind, OnSelect, CONTROL_H,
};
use crate::ui::menu::MenuAnchor;
use crate::ui::overlay::{OverlayStack, Placement};
use crate::ui::select_popup::{OnPick as OnPickFn, SelectOption, SelectPopup};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::views::theme_picker::{self, ThemePicker};

const DIALOG_W: f32 = 960.;
const NAV_W: f32 = 208.;
const FONT_ROW_H: f32 = 28.;
/// Vorschauzeile hinter jedem Eintrag der Schriftliste, in der Schrift des Eintrags.
const FONT_PREVIEW: &str = "Aa Gg 0123";
/// So breit bleibt der Name der Aktion mindestens; vorher schrumpfen die Felder.
const KEY_LABEL_MIN_W: f32 = 150.;
const KEY_CELL_W: f32 = 180.;
const KEY_RESET_W: f32 = 96.;
/// Feste Zeilenhöhe der Kürzel-Tabelle (Voraussetzung der virtuellen Liste).
const KEY_ROW_H: f32 = 40.;
const GITHUB_URL: &str = "https://github.com/Vinc0739/staged";
const GITHUB_URL_LABEL: &str = "github.com/Vinc0739/staged";
const FONT_LIST_ROWS: f32 = 8.;
/// So lange bleibt die angesprungene Zeile hervorgehoben.
const HIGHLIGHT_FOR: Duration = Duration::from_millis(1600);
const SAMPLE_TEXT: &str = "Aa Bb Cc 0123 – Franz jagt im Taxi quer durch Köln";

/// Was der Dialog dem Arbeitsbereich meldet.
#[derive(Clone, Debug)]
pub enum SettingsEvent {
    /// Der Speicher hat geschrieben: Dateien (für den Watcher) und Hinweise.
    Changed {
        written: Vec<(PathBuf, Vec<u8>)>,
        notices: Vec<SettingsNotice>,
    },
    /// „Datei neu laden“.
    Reload,
    /// Reiter „Über“: die Lizenzen Dritter zeigen.
    ShowLicenses,
    /// Ein Schieberegler wird gerade gezogen: nur ein Zwischenwert im
    /// Arbeitsspeicher, nichts ist geschrieben (das folgt einmal beim Loslassen).
    Preview { key: &'static str, value: i64 },
}

/// Wartezeit, nach der ein gezogener Wert ohne Loslassen gespeichert wird.
pub const SLIDER_COMMIT_DELAY: Duration = Duration::from_millis(150);

impl EventEmitter<SettingsEvent> for SettingsView {}

/// Läuft gerade eine Aufnahme eines Tastenkürzels.
struct Recording {
    key: &'static str,
}

/// Aufgenommene Tasten, die schon eine andere Aktion belegt.
struct Swap {
    key: &'static str,
    keys: String,
    other: &'static str,
}

/// Plan für „Einstellungen im Repo speichern“, bevor etwas geschrieben wird.
struct PlanState {
    plan: RepoSyncPlan,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Confirm {
    ResetAll,
    ResetKeys,
    DisableRepo,
}

/// Der Platz eines Kürzels (0 = erstes, 1 = zweites) nach dem Schlüssel.
fn slot_of(key: &str) -> usize {
    usize::from(key.starts_with("keymap2."))
}

/// Der Schlüssel des Kürzels `slot` der Aktion `action`.
fn slot_key(action: &str, slot: usize) -> Option<&'static str> {
    let ix = crate::action_table::ACTIONS
        .iter()
        .position(|a| a.id == action)?;
    Some(if slot == 0 {
        crate::action_table::KEYMAP_KEYS[ix]
    } else {
        crate::action_table::KEYMAP2_KEYS[ix]
    })
}

struct FontList {
    key: &'static str,
    selected: usize,
    /// Suchfeld oben in der offenen Liste (Type-ahead).
    query: Entity<TextField>,
    _sub: Subscription,
}

/// Wie gut `name` zur Eingabe passt (Fuzzy, ohne Groß/Klein), samt der
/// getroffenen Zeichen für die Hervorhebung.
pub(crate) fn font_match(name: &str, query: &str) -> Option<(i64, Vec<usize>)> {
    use fuzzy_matcher::skim::SkimMatcherV2;
    use fuzzy_matcher::FuzzyMatcher;
    SkimMatcherV2::default()
        .ignore_case()
        .fuzzy_indices(name, query)
}

/// Zuletzt gesehene Kategorie und Scrollstand, beim nächsten Öffnen wieder da.
#[derive(Default)]
struct LastView {
    category: Option<&'static str>,
    offset: gpui::Point<gpui::Pixels>,
}

impl gpui::Global for LastView {}

pub struct SettingsView {
    focus: FocusHandle,
    search: Entity<TextField>,
    category: &'static str,
    categories: Vec<&'static str>,
    query: String,
    scroll: ScrollHandle,
    row_focus: HashMap<&'static str, FocusHandle>,
    cat_focus: Vec<FocusHandle>,
    fields: HashMap<&'static str, Entity<TextField>>,
    field_errors: HashMap<&'static str, String>,
    highlight: Option<&'static str>,
    /// Zeile, zu der noch zu scrollen ist, sobald die Liste einmal gesetzt wurde.
    pending_scroll: Option<(&'static str, bool)>,
    _highlight_task: Option<Task<()>>,
    recording: Option<Recording>,
    swap: Option<Swap>,
    plan: Option<PlanState>,
    confirm: Option<Confirm>,
    font_list: Option<FontList>,
    font_scroll: UniformListScrollHandle,
    installed: Rc<Vec<SharedString>>,
    note: Option<String>,
    /// Rückmeldung zu Theme-Import und -Export im Reiter „Aussehen“.
    /// Meldung unter der Zeile des dunklen (`true`) oder hellen Themes.
    theme_note: Option<(bool, String)>,
    /// Ursprung der gewählten eigenen Themes (hell, dunkel) mit deren Namen.
    theme_base: [Option<ThemeOrigin>; 2],
    key_filter: Entity<TextField>,
    key_query: String,
    /// Geplanter Import, bis der Nutzer ihn bestätigt oder verwirft.
    import: Option<ImportPlan>,
    /// Zeilen der Kürzel-Tabelle im letzten Bild (für Sprünge und Fokus).
    table_cache: Vec<&'static crate::action_table::ActionInfo>,
    /// Fertig berechnete Zeilen (Kürzel, Änderung, Konflikt); nur neu, wenn sich
    /// Filter oder Kürzel ändern.
    key_rows: Vec<browse::KeyRow>,
    table_stamp: Option<u64>,
    key_scroll: UniformListScrollHandle,
    /// Spur und Ziehen der Schieberegler.
    slider_bounds: HashMap<&'static str, Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>>,
    slider_drag: Option<&'static str>,
    /// Zwischenwert des gezogenen Reglers; geschrieben wird erst beim Loslassen.
    slider_preview: Option<(&'static str, i64)>,
    _slider_commit: Option<Task<()>>,
    /// Welches Theme die Farben im Reiter „Aussehen“ bearbeiten: `true` Dunkel.
    colors_dark: bool,
    /// Zeichenort der Auswahl-Knöpfe (Anker der schwebenden Listen).
    select_anchors: HashMap<&'static str, Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>>,
    overlay: WeakEntity<OverlayStack>,
    _subs: Vec<Subscription>,
}

/// Bis zu so vielen Optionen steht eine Auswahl als Segmente in der Zeile,
/// darüber als Auswahlknopf mit schwebender Liste.
const MAX_SEGMENTS: usize = 3;

fn settings(cx: &App) -> &SettingsStore {
    &cx.global::<AppSettings>().0
}

/// Ob der Wert vom Standard abweicht; das ausdrücklich gewählte Theme „Standard“ tut es nicht.
fn is_changed(def: &SettingDef, value: &Value) -> bool {
    let standard = theme_key_mode(def.key).is_some() && value.as_str() == Some(themes::STANDARD);
    browse::differs_from_default(value, def) && !standard
}

/// Geänderte Einstellungen einer Kategorie. Die Farben zählen nicht einzeln: sie gehören zum
/// gewählten Theme und gehen mit ihm zurück. Was die App sich nur merkt (Fenstergröße, Notizordner),
/// zählt auch nicht: „Zurücksetzen“ verlöre sonst den Notizordner.
fn changed_keys(category: &str, cx: &App) -> Vec<&'static str> {
    browse::defs_in(category)
        .into_iter()
        .filter(|d| crate::appearance::color_key_theme(d.key).is_none())
        .filter(|d| {
            !d.key.starts_with("window.")
                && !["files.root", "general.palette_used"].contains(&d.key)
        })
        .filter(|d| is_changed(d, settings(cx).get(d.key)))
        .map(|d| d.key)
        .collect()
}

/// Einträge im Menü neben der Theme-Auswahl.
#[derive(Clone, Copy)]
enum ThemeAction {
    New,
    Rename,
    Duplicate,
    Import,
    Export,
    Delete,
}

/// Ob das gerade wirksame Theme ein dunkles ist.
fn active_dark(cx: &App) -> bool {
    cx.theme().bg_canvas.l < 0.5
}

fn font_role(key: &str) -> Option<FontRole> {
    match key {
        "appearance.font_ui" => Some(FontRole::Ui),
        "appearance.font_editor" => Some(FontRole::Editor),
        "appearance.font_display" => Some(FontRole::Display),
        "appearance.font_mono" => Some(FontRole::Mono),
        _ => None,
    }
}

/// Die Familie, die für `requested` tatsächlich gezeichnet wird, und ob die
/// gewünschte fehlt.
fn resolve_font(
    role: FontRole,
    requested: &str,
    installed: &dyn Fn(&str) -> bool,
) -> (SharedString, bool) {
    let mut families = FontFamilies::default();
    match role {
        FontRole::Ui => families.ui = requested.to_string().into(),
        FontRole::Editor => families.editor = requested.to_string().into(),
        FontRole::Display => families.display = requested.to_string().into(),
        FontRole::Mono => families.mono = requested.to_string().into(),
    }
    let (resolved, missing) = families.resolve(installed);
    (resolved.get(role).clone(), !missing.is_empty())
}

/// Wert für Menschen: Auswahl mit Anzeigename, Schalter als An/Aus.
fn display_value(def: &SettingDef, value: &Value) -> String {
    match (def.kind, value) {
        (Kind::Bool, Value::Boolean(b)) => if *b { "An" } else { "Aus" }.to_string(),
        (Kind::Choice(options), Value::String(s)) => options
            .iter()
            .find(|(v, _)| v == s)
            .map_or_else(|| s.clone(), |(_, l)| (*l).to_string()),
        (Kind::Keybinding(_), Value::String(s)) if s.is_empty() => "Kein Kürzel".to_string(),
        (Kind::Keybinding(_), Value::String(s)) => format_keys(s, cfg!(target_os = "macos")),
        _ => browse::value_text(value),
    }
}

/// Ursprung eines eigenen Themes mit dem Namen und dem Ordner, für die er gelesen wurde.
struct ThemeOrigin {
    name: String,
    folder: Option<PathBuf>,
    base: Option<String>,
}

/// Farbe der Fläche neben dem Hex-Feld. Ohne eigene Farbe nimmt das Hintergrundmuster die
/// gedämpfte Textfarbe.
fn swatch(key: &str, text: &str, theme: &crate::theme::Theme) -> gpui::Hsla {
    match crate::appearance::parse_color(text) {
        Some(c) => crate::theme::hsla_of(c),
        None if crate::appearance::color_token(key).is_none() => theme.fg_muted,
        None => theme.fg_default,
    }
}

impl SettingsView {
    /// Öffnet den Dialog im Overlay-Stack, optional an der Zeile `key`.
    pub fn open(
        overlay: &Entity<OverlayStack>,
        key: Option<&str>,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<SettingsView> {
        // Ein Abgleich oder ein neuer Notizordner kann Farben ohne Theme mitgebracht haben.
        if cx.has_global::<AppSettings>() {
            cx.update_global::<AppSettings, _>(|s, _| themes::reconcile(&mut s.0));
        }
        let place = |vp: gpui::Size<gpui::Pixels>| {
            let width = px(DIALOG_W).min(vp.width - px(16.));
            let height = (vp.height - px(96.)).max(px(240.));
            Placement {
                origin: point((vp.width - width) / 2., px(48.).min(vp.height / 8.)),
                size: size(width, height),
                flipped_x: false,
                flipped_y: false,
                scrolls: false,
            }
        };
        let installed: Vec<SharedString> = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .map(SharedString::from)
            .collect();
        let overlay_weak = overlay.downgrade();
        let view = cx.new(|cx| {
            let search =
                cx.new(|cx| TextField::new("settings-search", "Einstellungen suchen …", cx));
            let categories = browse::categories();
            let key_filter =
                cx.new(|cx| TextField::new("keys-filter", "Tastenkürzel filtern …", cx));
            let mut subs = vec![
                cx.subscribe(&search, |this: &mut Self, field, _: &TextFieldEvent, cx| {
                    this.query = field.read(cx).text().to_string();
                    cx.notify();
                }),
                cx.subscribe(
                    &key_filter,
                    |this: &mut Self, field, _: &TextFieldEvent, cx| {
                        this.key_query = field.read(cx).text().to_string();
                        cx.notify();
                    },
                ),
            ];
            subs.push(cx.observe_global::<AppSettings>(|_, cx| cx.notify()));
            // Aufnahme eines Kürzels: vor allen Kürzeln und Aktionen.
            let me = cx.weak_entity();
            subs.push(cx.intercept_keystrokes(move |ev, _, cx| {
                let Some(me) = me.upgrade() else { return };
                let consumed = me.update(cx, |this, cx| this.intercept(&ev.keystroke, cx));
                if consumed {
                    cx.stop_propagation();
                }
            }));
            let cat_focus = categories.iter().map(|_| cx.focus_handle()).collect();
            SettingsView {
                focus: cx.focus_handle(),
                search,
                category: categories[0],
                categories,
                query: String::new(),
                scroll: ScrollHandle::new(),
                row_focus: HashMap::new(),
                cat_focus,
                fields: HashMap::new(),
                field_errors: HashMap::new(),
                highlight: None,
                pending_scroll: None,
                _highlight_task: None,
                recording: None,
                swap: None,
                plan: None,
                confirm: None,
                font_list: None,
                font_scroll: UniformListScrollHandle::new(),
                installed: Rc::new(installed),
                note: None,
                theme_note: None,
                theme_base: [None, None],
                key_filter,
                key_query: String::new(),
                import: None,
                table_cache: Vec::new(),
                key_rows: Vec::new(),
                table_stamp: None,
                key_scroll: UniformListScrollHandle::new(),
                slider_bounds: HashMap::new(),
                slider_drag: None,
                slider_preview: None,
                _slider_commit: None,
                colors_dark: active_dark(cx),
                select_anchors: HashMap::new(),
                overlay: overlay_weak,
                _subs: subs,
            }
        });
        overlay.update(cx, |stack, cx| {
            stack.push_sized(view.clone(), place, restore_focus, window, cx)
        });
        // Beim Schließen merken, wo man war.
        let weak = view.downgrade();
        let last_sub = cx.observe_release(&view, |this, cx| this.remember(cx));
        view.update(cx, |this, _| this._subs.push(last_sub));
        let _ = weak;
        view.update(cx, |this, cx| match key {
            Some(key) => this.go_to(key, window, cx),
            None => {
                let last = cx.try_global::<LastView>();
                if let Some((cat, off)) = last.and_then(|l| l.category.map(|c| (c, l.offset))) {
                    if this.categories.contains(&cat) {
                        this.category = cat;
                        this.scroll.set_offset(off);
                    }
                }
                let focus = this.search.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
        });
        view
    }

    // ------------------------------------------------------------- Zustand

    /// Fokusziel des Suchfeldes.
    pub fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    #[cfg(test)]
    pub fn category(&self) -> &'static str {
        self.category
    }

    #[cfg(test)]
    fn scroll_to_bottom(&self) {
        self.scroll.scroll_to_bottom();
    }

    #[cfg(test)]
    pub fn highlighted(&self) -> Option<&'static str> {
        self.highlight
    }

    /// Die Zeilen, die gerade zu sehen sind: Treffer der Suche über alle
    /// Kategorien, sonst die der gewählten Kategorie.
    pub fn visible(&self) -> Vec<&'static SettingDef> {
        let mut defs = if self.query.trim().is_empty() {
            browse::defs_in(self.category)
        } else {
            browse::search(&self.query)
        };
        // Die Farben des anderen Themes bleiben verborgen, bis man umschaltet.
        defs.retain(|d| {
            crate::appearance::color_key_theme(d.key).is_none_or(|dark| dark == self.colors_dark)
        });
        defs
    }

    /// Das Theme (`true` Dunkel), dessen Farben der Reiter gerade bearbeitet.
    #[cfg(test)]
    pub fn colors_dark(&self) -> bool {
        self.colors_dark
    }

    /// Wählt das Theme, dessen Farben bearbeitet werden.
    /// Der Wechsel gilt sofort: die App läuft dann auch in diesem Modus.
    fn select_color_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.colors_dark != dark {
            self.colors_dark = dark;
            self.set_value(
                "appearance.theme",
                Value::String(if dark { "dark" } else { "light" }.into()),
                cx,
            );
            cx.notify();
        }
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Index der Zeile unter den Kindern der Liste (die Kopfzeile zählt mit).
    fn child_index(&self, key: &str) -> Option<usize> {
        let header = usize::from(!self.searching());
        if key.starts_with("keymap") && !self.searching() {
            // Die Tabelle ist eine eigene virtuelle Liste (`key_index`).
            return None;
        }
        self.visible()
            .iter()
            .position(|d| d.key == key)
            .map(|ix| ix + header)
    }

    /// Springt zur Zeile `key`, hebt sie kurz hervor und fokussiert sie.
    pub fn go_to(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(def) = find(key) else {
            return;
        };
        self.category = def.category;
        if let Some(dark) = crate::appearance::color_key_theme(key) {
            self.colors_dark = dark;
        }
        self.query.clear();
        self.search.update(cx, |f, cx| f.set_text("", cx));
        if key.starts_with("keymap") {
            self.key_query.clear();
            self.key_filter.update(cx, |f, cx| f.set_text("", cx));
        }
        self.refresh_table(cx);
        if let Some(ix) = self.key_index(def.key) {
            self.key_scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        self.highlight = Some(def.key);
        self.font_list = None;
        let handle = self.focus_of(def.key, cx);
        window.focus(&handle, cx);
        self.pending_scroll = Some((def.key, true));
        self._highlight_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIGHLIGHT_FOR).await;
            this.update(cx, |this, cx| {
                this.highlight = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Baut die Tabelle neu, wenn sich Filter oder Kürzel geändert haben; sonst
    /// bleibt der Zwischenspeicher (kein Rechnen pro Bild).
    fn refresh_table(&mut self, cx: &App) {
        use std::hash::{Hash, Hasher};
        let overrides = self.keymap_lookup(cx);
        let mut sorted: Vec<(&String, &String)> = overrides.iter().collect();
        sorted.sort();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.key_query.hash(&mut h);
        sorted.hash(&mut h);
        let stamp = h.finish();
        if self.table_stamp == Some(stamp) {
            return;
        }
        self.table_stamp = Some(stamp);
        let lookup = |id: &str| overrides.get(id).cloned();
        let mac = cfg!(target_os = "macos");
        let keys_of = |id: &str, slot: usize| {
            effective_keys_at(&lookup, id, slot).map(|k| format_keys(&k, mac))
        };
        let actions = browse::keymap_rows(&self.key_query, &|a| {
            [0, 1]
                .iter()
                .filter_map(|slot| keys_of(a.id, *slot))
                .collect::<Vec<_>>()
                .join(" ")
        });
        let store = settings(cx);
        let changed = |id: &str| {
            [0, 1]
                .iter()
                .any(|slot| slot_key(id, *slot).is_some_and(|k| store.source(k) != Source::Default))
        };
        self.key_rows = browse::build_key_rows(&actions, &keys_of, &changed);
        self.table_cache = actions;
    }

    /// Zeilennummer der Aktion in der Tabelle (für Sprünge in die virtuelle Liste).
    fn key_index(&self, key: &str) -> Option<usize> {
        let id = key.split_once('.').map(|(_, id)| id)?;
        self.table_cache.iter().position(|a| a.id == id)
    }

    fn focus_of(&mut self, key: &'static str, cx: &mut Context<Self>) -> FocusHandle {
        self.row_focus
            .entry(key)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    fn select_category(&mut self, category: &'static str, cx: &mut Context<Self>) {
        self.category = category;
        self.query.clear();
        self.search.update(cx, |f, cx| f.set_text("", cx));
        self.font_list = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.remember(cx);
        cx.notify();
    }

    fn remember(&self, cx: &mut App) {
        cx.set_global(LastView {
            category: Some(self.category),
            offset: self.scroll.offset(),
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_slider(cx);
        self.remember(cx);
        self.overlay
            .update(cx, |stack, cx| stack.pop(window, cx))
            .ok();
    }

    // ------------------------------------------------------------ Schreiben

    /// Führt `f` auf dem Speicher aus und meldet danach, was geschrieben wurde.
    fn with_store<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut SettingsStore) -> R,
    ) -> Option<R> {
        cx.try_global::<AppSettings>()?;
        let (result, written, notices) = cx.update_global::<AppSettings, _>(|s, _| {
            let result = f(&mut s.0);
            (result, s.0.take_written(), s.0.take_notices())
        });
        cx.emit(SettingsEvent::Changed { written, notices });
        cx.notify();
        Some(result)
    }

    pub(crate) fn set_value(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        let result = if crate::appearance::color_key_theme(key).is_some() {
            // Farben gehören zu einem Theme; leer heißt Farbe des Ursprungs.
            match find(key).map(|def| crate::settings::schema::validate(def, &value)) {
                Some(Ok((Value::String(hex), _))) if hex.is_empty() => {
                    self.reset_key(key, cx);
                    None
                }
                Some(Ok((Value::String(hex), _))) => {
                    self.set_theme_color(key, hex, cx);
                    None
                }
                Some(Err(e)) => Some(Err(e)),
                _ => None,
            }
        } else {
            self.with_store(cx, |s| s.set(key, value))
        };
        match result {
            Some(Err(e)) => {
                self.field_errors.insert(key, e.to_string());
            }
            _ => {
                self.field_errors.remove(key);
            }
        }
        self.sync_field(key, cx);
        cx.notify();
    }

    fn reset_key(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.field_errors.remove(key);
        self.swap = self.swap.take().filter(|s| s.key != key);
        if key == "git.settings_in_repo" {
            self.plan = None;
        }
        if let Some(dark) = theme_key_mode(key) {
            self.with_store(cx, |s| {
                s.reset(key);
                for tok in crate::appearance::COLOR_TOKENS {
                    s.reset(tok.key(dark));
                }
            });
            self.theme_note = None;
        } else if let Some(dark) = crate::appearance::color_key_theme(key) {
            let (t, own) = self.current_theme(dark, cx);
            let base = themes::base_colors(t.base.as_deref(), dark);
            let name = crate::appearance::color_token(key).map(|t| t.name);
            if let Some((_, hex)) = base.into_iter().find(|(n, _)| Some(n.as_str()) == name) {
                if own {
                    self.set_theme_color(key, hex, cx);
                }
            }
        } else {
            self.with_store(cx, |s| s.reset(key));
        }
        self.sync_field(key, cx);
    }

    /// Text im Feld einer Einstellung; bei Farben steht immer die geltende da.
    fn field_text(&mut self, key: &'static str, cx: &App) -> String {
        let (Some(dark), Some(tok)) = (
            crate::appearance::color_key_theme(key),
            crate::appearance::color_token(key),
        ) else {
            return browse::value_text(settings(cx).get(key));
        };
        let colors = self.current_theme(dark, cx).0.colors;
        colors
            .into_iter()
            .find(|(n, _)| n == tok.name)
            .map_or_else(String::new, |(_, hex)| hex)
    }

    /// Setzt alle Einstellungen einer Kategorie auf den Standard.
    fn reset_category(&mut self, category: &'static str, cx: &mut Context<Self>) {
        for key in changed_keys(category, cx) {
            self.reset_key(key, cx);
        }
    }

    /// Fragt vor dem Zurücksetzen mit der gemeinsamen Rückfrage nach.
    fn ask_reset(&mut self, what: Confirm, window: &mut Window, cx: &mut Context<Self>) {
        use crate::ui::confirm::{ConfirmDialog, ConfirmEvent};
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let (title, text, yes) = match what {
            Confirm::ResetAll => (
                "Wirklich alles zurücksetzen?",
                "Jede Einstellung kehrt zum Standard zurück. Notizen bleiben unberührt.",
                "Alles zurücksetzen",
            ),
            Confirm::ResetKeys => (
                "Alle Tastenkürzel zurücksetzen?",
                "Eigene Kürzel gehen verloren, die Standardkürzel gelten wieder.",
                "Zurücksetzen",
            ),
            Confirm::DisableRepo => return,
        };
        let dialog = ConfirmDialog::open(
            &overlay,
            title,
            text,
            yes,
            true,
            self.focus.clone(),
            window,
            cx,
        );
        cx.subscribe(&dialog, move |this, _, _: &ConfirmEvent, cx| match what {
            Confirm::ResetAll => this.reset_everything(cx),
            Confirm::ResetKeys => this.reset_all_keys(cx),
            Confirm::DisableRepo => {}
        })
        .detach();
    }

    fn reset_everything(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.with_store(cx, |s| {
            for def in REGISTRY.iter() {
                if def.key != "git.settings_in_repo" {
                    s.reset(def.key);
                }
            }
            s.reset("git.settings_in_repo");
            s.reload();
        });
        let keys: Vec<&'static str> = self.fields.keys().copied().collect();
        for key in keys {
            self.sync_field(key, cx);
        }
        self.field_errors.clear();
        self.note = Some("Alle Einstellungen stehen wieder auf Standard.".to_string());
    }

    /// Setzt alle Tastenkürzel (beide Plätze) auf den Standard.
    fn reset_all_keys(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.swap = None;
        self.recording = None;
        self.with_store(cx, |s| {
            for key in crate::action_table::KEYMAP_KEYS
                .iter()
                .chain(crate::action_table::KEYMAP2_KEYS)
            {
                s.reset(key);
            }
        });
        self.note = Some("Alle Tastenkürzel stehen wieder auf Standard.".to_string());
        cx.notify();
    }

    /// Setzt beide Kürzel einer Aktion zurück.
    fn reset_action_keys(&mut self, action: &'static str, cx: &mut Context<Self>) {
        for slot in 0..2 {
            if let Some(key) = slot_key(action, slot) {
                self.reset_key(key, cx);
            }
        }
    }

    // ------------------------------------------------------ Export und Import

    /// Schreibt die eigenen Einstellungen als TOML nach `path`.
    pub(crate) fn export_to(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let text = transfer::export_toml(settings(cx));
        self.note = Some(match std::fs::write(path, text) {
            Ok(()) => format!("Einstellungen exportiert nach {}.", path.display()),
            Err(e) => format!("Der Export ist fehlgeschlagen ({e})."),
        });
        cx.notify();
    }

    fn pick_export(&mut self, cx: &mut Context<Self>) {
        let dir = settings(cx)
            .user_path()
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let rx = cx.prompt_for_new_path(&dir, Some("staged-einstellungen.toml"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                this.update(cx, |this, cx| this.export_to(&path, cx)).ok();
            }
        })
        .detach();
    }

    fn pick_import(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.first() {
                    let path = path.clone();
                    this.update(cx, |this, cx| this.begin_import(&path, cx))
                        .ok();
                }
            }
        })
        .detach();
    }

    /// Liest die Datei und zeigt, was sich änderte, bevor etwas geschrieben wird.
    pub(crate) fn begin_import(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let result = std::fs::read_to_string(path)
            .map_err(|e| format!("Die Datei ließ sich nicht lesen ({e})."))
            .and_then(|text| transfer::plan_import(settings(cx), &text, active_dark(cx)));
        match result {
            Ok(plan) => {
                self.import = Some(plan);
                self.note = None;
            }
            Err(message) => {
                self.import = None;
                self.note = Some(message);
            }
        }
        cx.notify();
    }

    /// Übernimmt den geplanten Import.
    pub(crate) fn apply_import(&mut self, cx: &mut Context<Self>) {
        let Some(plan) = self.import.take() else {
            return;
        };
        let failed = self
            .with_store(cx, |s| {
                let failed = transfer::apply_import(s, &plan);
                themes::reconcile(s);
                failed
            })
            .unwrap_or_default();
        // Neue Farben für das schon gewählte Theme gehören auch in seine Datei.
        for dark in [true, false] {
            let recolored = plan
                .changes
                .iter()
                .any(|c| crate::appearance::color_key_theme(c.key) == Some(dark));
            let switched = plan.changes.iter().any(|c| c.key == theme_key(dark));
            let (t, own) = self.current_theme(dark, cx);
            if recolored && !switched && own {
                if let Err(e) = themes::save(settings(cx), &t) {
                    self.theme_note = Some((dark, e));
                }
            }
        }
        self.note = Some(if failed.is_empty() {
            format!("{} Einstellungen importiert.", plan.changes.len())
        } else {
            format!(
                "{} importiert, {} nicht übernommen.",
                plan.changes.len() - failed.len(),
                failed.len()
            )
        });
        let keys: Vec<&'static str> = self.fields.keys().copied().collect();
        for key in keys {
            self.sync_field(key, cx);
        }
        cx.notify();
    }

    // ----------------------------------------------------------------- Felder

    fn ensure_field(
        &mut self,
        def: &'static SettingDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextField> {
        if let Some(f) = self.fields.get(def.key) {
            return f.clone();
        }
        let key = def.key;
        let text = self.field_text(key, cx);
        let field = cx.new(|cx| {
            let mut f = TextField::new(format!("field-{key}"), "", cx);
            f.set_text(&text, cx);
            f
        });
        let handle = field.read(cx).focus_handle(cx);
        // Verlässt der Fokus das Feld, gilt die Eingabe.
        self._subs
            .push(cx.on_focus_out(&handle, window, move |this, _, _, cx| {
                this.commit_field(key, cx)
            }));
        self._subs.push(cx.subscribe_in(
            &field,
            window,
            move |this: &mut Self, field, _: &TextFieldEvent, window, cx| {
                this.field_errors.remove(key);
                // Tippen im geschlossenen Schriftfeld öffnet die Liste, schon
                // nach dem Getippten gefiltert; das Feld zeigt wieder den Wert.
                if font_role(key).is_some() && this.font_list.as_ref().is_none_or(|l| l.key != key)
                {
                    let typed = field.read(cx).text().to_string();
                    let stored = browse::value_text(settings(cx).get(key));
                    if typed != stored {
                        // Wurde hinter den Namen getippt, zählt nur das Neue.
                        let query = typed.strip_prefix(stored.as_str()).unwrap_or(&typed);
                        this.sync_field(key, cx);
                        this.open_font_list(key, query.trim(), window, cx);
                    }
                }
                cx.notify();
            },
        ));
        self.fields.insert(key, field.clone());
        field
    }

    /// Zeigt den gespeicherten Wert im Feld, wenn es nicht gerade bearbeitet wird.
    fn sync_field(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get(key).cloned() else {
            return;
        };
        let text = self.field_text(key, cx);
        if field.read(cx).text() != text {
            field.update(cx, |f, cx| f.set_text(&text, cx));
        }
    }

    fn commit_field(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let (Some(def), Some(field)) = (find(key), self.fields.get(key).cloned()) else {
            return;
        };
        let text = field.read(cx).text().to_string();
        if text == self.field_text(key, cx) {
            self.field_errors.remove(key);
            return;
        }
        match browse::parse_input(def, &text) {
            Ok(value) => self.set_value(key, value, cx),
            Err(message) => {
                self.field_errors.insert(key, message);
                cx.notify();
            }
        }
    }

    /// Das Feld, das gerade den Fokus hat.
    fn focused_field(&self, window: &Window, cx: &App) -> Option<&'static str> {
        self.fields
            .iter()
            .find(|(_, f)| f.read(cx).focus_handle(cx).is_focused(window))
            .map(|(k, _)| *k)
    }

    // ------------------------------------------------------------- Bedienung

    /// Ein Schritt weiter oder zurück (Pfeile links und rechts auf der Zeile).
    fn step(&mut self, key: &'static str, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(def) = find(key) else { return };
        if key == "git.settings_in_repo" {
            self.toggle_repo(window, cx);
            return;
        }
        if let Some(next) = browse::step_value(def, settings(cx).get(key), dir) {
            self.set_value(key, next, cx);
        }
    }

    /// Eingabe oder Leertaste auf der Zeile: je nach Art schalten, wählen,
    /// aufnehmen oder ins Feld springen.
    fn activate(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(def) = find(key) else { return };
        if let Some(dark) = theme_key_mode(key) {
            self.open_theme_picker(dark, window, cx);
            return;
        }
        match def.kind {
            Kind::Bool | Kind::Choice(_) => self.step(key, 1, window, cx),
            Kind::Keybinding(_) => self.start_recording(key, cx),
            Kind::Int { .. }
            | Kind::Float { .. }
            | Kind::Text
            | Kind::Path
            | Kind::Color
            | Kind::Font => {
                let field = self.ensure_field(def, window, cx);
                let handle = field.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
        }
    }

    /// Alle Fokusziele in Lesereihenfolge: Suche, dann die sichtbaren Zeilen.
    fn nav_order(&mut self, cx: &mut Context<Self>) -> Vec<(Option<&'static str>, FocusHandle)> {
        let mut out = vec![(None, self.search.read(cx).focus_handle(cx))];
        for def in self.visible() {
            out.push((Some(def.key), self.focus_of(def.key, cx)));
        }
        if self.category == KEYS_TAB && !self.searching() {
            self.refresh_table(cx);
            for action in self.table_cache.clone() {
                for slot in 0..2 {
                    if let Some(key) = slot_key(action.id, slot) {
                        out.push((Some(key), self.focus_of(key, cx)));
                    }
                }
            }
        }
        out
    }

    fn move_focus(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        // In der Kategorienliste wechseln die Pfeile die Kategorie.
        if let Some(ix) = self
            .cat_focus
            .iter()
            .position(|h| h.contains_focused(window, cx))
        {
            let n = self.categories.len() as isize;
            let next = (ix as isize + delta).clamp(0, n - 1) as usize;
            if next != ix {
                self.select_category(self.categories[next], cx);
                window.focus(&self.cat_focus[next], cx);
            }
            return;
        }
        let order = self.nav_order(cx);
        let at = order
            .iter()
            .position(|(_, h)| h.contains_focused(window, cx))
            .unwrap_or(0);
        let next = (at as isize + delta).clamp(0, order.len() as isize - 1) as usize;
        let (key, handle) = &order[next];
        window.focus(handle, cx);
        if let Some(ix) = key.and_then(|k| self.child_index(k)) {
            self.scroll.scroll_to_item(ix);
        }
        if let Some(ix) = key
            .filter(|k| k.starts_with("keymap"))
            .and_then(|k| self.key_index(k))
        {
            self.key_scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
    }

    fn row_with_focus(&self, window: &Window, cx: &App) -> Option<&'static str> {
        self.row_focus
            .iter()
            .find(|(_, h)| h.contains_focused(window, cx))
            .map(|(k, _)| *k)
    }

    /// `Eingabe`: im Feld übernehmen, in der Schriftliste wählen, sonst die
    /// Zeile auslösen. `false`, wenn sie nichts zu tun hat.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(list) = &self.font_list {
            let (key, ix) = (list.key, list.selected);
            if self.row_with_focus(window, cx) == Some(key) {
                self.pick_font(key, ix, window, cx);
                return true;
            }
        }
        if let Some(key) = self.focused_field(window, cx) {
            self.commit_field(key, cx);
            if let Some(row) = self.row_focus.get(key).cloned() {
                window.focus(&row, cx);
            }
            return true;
        }
        if let Some(cat) = self
            .cat_focus
            .iter()
            .position(|h| h.contains_focused(window, cx))
        {
            let _ = cat;
            if let Some(first) = self.visible().first().map(|d| d.key) {
                let h = self.focus_of(first, cx);
                window.focus(&h, cx);
            }
            return true;
        }
        if let Some(key) = self.row_with_focus(window, cx) {
            // Auf einer Schaltfläche in der Zeile löst `Eingabe` diese aus.
            let on_row = self
                .row_focus
                .get(key)
                .is_some_and(|h| h.is_focused(window));
            if on_row {
                self.activate(key, window, cx);
                return true;
            }
        }
        false
    }

    /// `Esc`: erst Aufnahme, Plan, Rückfrage, Schriftliste oder Feld
    /// abbrechen, danach schließt der Dialog.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.recording.take().is_some() {
            cx.notify();
            return true;
        }
        if self.swap.take().is_some()
            || self.plan.take().is_some()
            || self.confirm.take().is_some()
            || self.import.take().is_some()
        {
            cx.notify();
            return true;
        }
        if let Some(list) = self.font_list.take() {
            // Fokus zurück auf die Zeile der Auswahl.
            if let Some(row) = self.row_focus.get(list.key).cloned() {
                window.focus(&row, cx);
            }
            cx.notify();
            return true;
        }
        if let Some(key) = self.focused_field(window, cx) {
            self.field_errors.remove(key);
            self.sync_field(key, cx);
            if let Some(row) = self.row_focus.get(key).cloned() {
                window.focus(&row, cx);
            }
            cx.notify();
            return true;
        }
        false
    }

    // ------------------------------------------------------------ Kürzel

    fn start_recording(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.swap = None;
        self.field_errors.remove(key);
        self.recording = Some(Recording { key });
        cx.notify();
    }

    /// Vor allen Kürzeln: während der Aufnahme gehört jeder Tastendruck hierher.
    fn intercept(&mut self, ev: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(rec) = &self.recording else {
            return false;
        };
        let key = rec.key;
        let m = ev.modifiers;
        if ev.is_modifier_key() {
            return false;
        }
        if ev.key == "escape" && !m.control && !m.alt && !m.shift && !m.platform {
            self.recording = None;
            cx.notify();
            return true;
        }
        // `ctrl` im Text ist die Haupttaste der Plattform: auf dem Mac Cmd.
        // Eine reine Control-Taste dort lässt sich so nicht ausdrücken.
        let mac = cfg!(target_os = "macos");
        if mac && m.control && !m.platform {
            return true;
        }
        let (ctrl, cmd) = if mac {
            (m.platform, false)
        } else {
            (m.control, m.platform)
        };
        let Some(keys) = keys_from_press((ctrl, m.alt, m.shift, cmd, m.function), &ev.key) else {
            return true;
        };
        self.recording = None;
        self.apply_recorded(key, keys, cx);
        true
    }

    fn keymap_lookup(&self, cx: &App) -> HashMap<String, String> {
        keymap_overrides(settings(cx))
    }

    fn apply_recorded(&mut self, key: &'static str, keys: String, cx: &mut Context<Self>) {
        let Some(Kind::Keybinding(action)) = find(key).map(|d| d.kind) else {
            return;
        };
        let overrides = self.keymap_lookup(cx);
        let lookup = |id: &str| overrides.get(id).cloned();
        match conflict_with_slot(&lookup, action, slot_of(key), &keys) {
            Some(other) => {
                self.swap = Some(Swap {
                    key,
                    keys,
                    other: other.id,
                });
            }
            None => self.store_keys(key, action, &keys, cx),
        }
        // Die Zeile wächst um die Rückfrage; sie soll ganz zu sehen sein.
        self.pending_scroll = Some((key, false));
        cx.notify();
    }

    /// Schreibt das Kürzel; entspricht es dem Standard, wird der Eintrag entfernt.
    fn store_keys(&mut self, key: &'static str, action: &str, keys: &str, cx: &mut Context<Self>) {
        let default = crate::action_table::find(action)
            .and_then(|a| a.default_keys.get(slot_of(key)).copied())
            .unwrap_or("");
        if keys == default {
            self.reset_key(key, cx);
        } else {
            self.set_value(key, Value::String(keys.to_string()), cx);
        }
    }

    /// „Tauschen“: die aufgenommenen Tasten gehören der gewählten Aktion, die
    /// andere bekommt deren bisherige.
    fn do_swap(&mut self, cx: &mut Context<Self>) {
        let Some(swap) = self.swap.take() else { return };
        let Some(Kind::Keybinding(action)) = find(swap.key).map(|d| d.kind) else {
            return;
        };
        let overrides = self.keymap_lookup(cx);
        let lookup = |id: &str| overrides.get(id).cloned();
        let old = effective_keys_at(&lookup, action, slot_of(swap.key)).unwrap_or_default();
        // Der Platz der anderen Aktion, auf dem die Tasten lagen.
        let taken = crate::keyspec::parse_keys(&swap.keys)
            .map(|k| crate::keyspec::canonical_keys(&k))
            .unwrap_or_else(|| swap.keys.clone());
        let other_slot = (0..2)
            .find(|slot| effective_keys_at(&lookup, swap.other, *slot).as_deref() == Some(&taken))
            .unwrap_or(0);
        self.store_keys(swap.key, action, &swap.keys, cx);
        if let Some(other_key) = slot_key(swap.other, other_slot) {
            self.store_keys(other_key, swap.other, &old, cx);
        }
        cx.notify();
    }

    /// Entfernt das Kürzel der Aktion, sie bleibt ohne Tasten auf diesem Platz.
    fn clear_keys(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.swap = None;
        match find(key).map(|d| d.kind) {
            Some(Kind::Keybinding(action)) => self.store_keys(key, action, "", cx),
            _ => self.set_value(key, Value::String(String::new()), cx),
        }
    }

    // ------------------------------------------------------- Repo speichern

    /// Schalter „Einstellungen im Repo speichern“: einschalten zeigt zuerst
    /// den Plan, ausschalten fragt, ob die Werte als Kopie bleiben.
    fn toggle_repo(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let on = settings(cx).get_bool("git.settings_in_repo");
        if on {
            self.plan = None;
            self.confirm = Some(Confirm::DisableRepo);
        } else {
            self.confirm = None;
            let plan = repo_sync::plan_enable(settings(cx));
            let error = settings(cx)
                .repo_path()
                .is_none()
                .then(|| "Es ist kein Notizordner geöffnet.".to_string());
            self.plan = Some(PlanState { plan, error });
        }
        cx.notify();
    }

    fn enable_repo(&mut self, choice: EnableChoice, cx: &mut Context<Self>) {
        let result = self.with_store(cx, |s| {
            repo_sync::enable(s, choice)?;
            if choice == EnableChoice::UploadMine {
                themes::copy_between(s, true)?;
            }
            anyhow::Ok(())
        });
        match result {
            Some(Err(e)) => {
                if let Some(p) = &mut self.plan {
                    p.error = Some(e.to_string());
                }
            }
            _ => self.plan = None,
        }
        cx.notify();
    }

    fn disable_repo(&mut self, keep_copy: bool, cx: &mut Context<Self>) {
        self.confirm = None;
        let copied = self.with_store(cx, |s| {
            let copied = if keep_copy {
                themes::copy_between(s, false)
            } else {
                Ok(())
            };
            repo_sync::disable(s, keep_copy);
            copied
        });
        if let Some(Err(e)) = copied {
            self.note = Some(format!("Eigene Themes ließen sich nicht kopieren ({e})."));
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- Schriften

    fn toggle_font_list(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.font_list.as_ref().is_some_and(|l| l.key == key) {
            self.font_list = None;
        } else {
            self.open_font_list(key, "", window, cx);
        }
        cx.notify();
    }

    /// Öffnet die Liste mit dem Suchfeld (Fokus darin), vorbelegt mit `query`.
    fn open_font_list(
        &mut self,
        key: &'static str,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field =
            cx.new(|cx| TextField::new(format!("font-query-{key}"), "Schrift suchen …", cx));
        field.update(cx, |f, cx| f.set_text(query, cx));
        let sub = cx.subscribe(&field, |this: &mut Self, _, _: &TextFieldEvent, cx| {
            // Die Trefferliste ändert sich: die erste Zeile ist gewählt.
            if let Some(l) = &mut this.font_list {
                l.selected = 0;
            }
            this.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        });
        let focus = field.read(cx).focus_handle(cx);
        self.font_list = Some(FontList {
            key,
            selected: 0,
            query: field,
            _sub: sub,
        });
        if query.is_empty() {
            let names = self.font_names(key, cx);
            let current = settings(cx).get_str(key).to_string();
            let selected = names.iter().position(|n| *n == current).unwrap_or(0);
            if let Some(l) = &mut self.font_list {
                l.selected = selected;
            }
            self.font_scroll
                .scroll_to_item(selected, ScrollStrategy::Center);
        }
        window.focus(&focus, cx);
    }

    /// Der Text im Suchfeld der offenen Liste.
    fn font_query(&self, key: &str, cx: &App) -> String {
        self.font_list
            .as_ref()
            .filter(|l| l.key == key)
            .map(|l| l.query.read(cx).text().trim().to_string())
            .unwrap_or_default()
    }

    /// Einträge der Schriftliste: „Standard“ zuerst, dann jede installierte
    /// Familie; ein geändertes Feld filtert sie.
    fn font_names(&self, key: &'static str, cx: &App) -> Vec<String> {
        let default = find(key)
            .map(|d| browse::value_text(&d.default))
            .unwrap_or_default();
        let query = self.font_query(key, cx);
        // Gelieferte Schriften zuerst, dann der Rest der installierten
        // (die Familien des Textsystems, also auch die des Systems).
        let all: Vec<String> = crate::theme::BUNDLED_FAMILIES
            .iter()
            .filter(|n| self.installed.iter().any(|i| i == *n))
            .map(|n| n.to_string())
            .chain(
                self.installed
                    .iter()
                    .filter(|n| !crate::theme::BUNDLED_FAMILIES.contains(&n.as_ref()))
                    .map(|n| n.to_string()),
            )
            .collect();
        if query.is_empty() {
            let mut out = vec![default];
            out.extend(all);
            return out;
        }
        // Mit Eingabe: nur Treffer, beste zuerst (gleich gute in Listenfolge).
        let mut hits: Vec<(i64, usize, String)> = all
            .into_iter()
            .enumerate()
            .filter_map(|(ix, n)| font_match(&n, &query).map(|(score, _)| (score, ix, n)))
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        hits.into_iter().map(|(_, _, n)| n).collect()
    }

    fn pick_font(
        &mut self,
        key: &'static str,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let names = self.font_names(key, cx);
        let filtered = !self.font_query(key, cx).is_empty();
        self.font_list = None;
        if ix == 0 && !filtered {
            self.reset_key(key, cx);
        } else if let Some(name) = names.get(ix) {
            self.set_value(key, Value::String(name.clone()), cx);
        }
        if let Some(row) = self.row_focus.get(key).cloned() {
            window.focus(&row, cx);
        }
        cx.notify();
    }

    /// Die Maus über einer Zeile bewegt die Hervorhebung dorthin (wie die Pfeiltasten).
    fn highlight_font(&mut self, key: &'static str, ix: usize, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.font_list {
            if list.key == key && list.selected != ix {
                list.selected = ix;
                cx.notify();
            }
        }
    }

    fn step_font_list(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(list) = &self.font_list else {
            return false;
        };
        let key = list.key;
        if self.row_with_focus(window, cx) != Some(key) {
            return false;
        }
        let n = self.font_names(key, cx).len() as isize;
        if let Some(list) = &mut self.font_list {
            list.selected = (list.selected as isize + delta).clamp(0, n - 1) as usize;
            self.font_scroll
                .scroll_to_item(list.selected, ScrollStrategy::Nearest);
        }
        cx.notify();
        true
    }

    // ---------------------------------------------------------------- Datei

    fn reveal_settings_file(&mut self, cx: &mut Context<Self>) {
        let path = settings(cx).user_path().to_path_buf();
        self.note = Some(match crate::reveal::reveal(&path) {
            Ok(()) => "Der Dateimanager zeigt die Einstellungsdatei.".to_string(),
            Err(e) => format!("Der Dateimanager ließ sich nicht öffnen ({e})."),
        });
        cx.notify();
    }

    fn pick_folder(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.first() {
                    let text = path.display().to_string();
                    this.update(cx, |this, cx| this.set_value(key, Value::String(text), cx))
                        .ok();
                }
            }
        })
        .detach();
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// ------------------------------------------------------------------ Zeichnen

/// Zeilenhöhe der Schriftliste in Pixeln.
/// Höhe der Schriftliste: so hoch wie ihre Zeilen, höchstens `FONT_LIST_ROWS`.
fn font_list_height(rows: usize) -> f32 {
    crate::ui::adaptive::list_height(rows, FONT_ROW_H, FONT_ROW_H * FONT_LIST_ROWS)
}

impl SettingsView {
    fn banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let problems = settings(cx).invalid_files();
        if problems.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let rows: Vec<AnyElement> = problems
            .into_iter()
            .enumerate()
            .map(|(ix, (path, line, message))| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let at = line.map(|l| format!(" (Zeile {l})")).unwrap_or_default();
                let target = path.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div().flex_1().min_w_0().child(format!(
                            "Die Datei {name} ist fehlerhaft{at}: {message}. Die letzten gültigen Werte bleiben."
                        )),
                    )
                    .child(
                        button(
                            SharedString::from(format!("banner-open-{ix}")),
                            "Datei öffnen",
                            ButtonKind::Secondary,
                            cx,
                        )
                        .debug_selector(move || format!("banner-open-{ix}"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Err(e) = crate::reveal::open(&target) {
                                this.note = Some(format!("Die Datei ließ sich nicht öffnen ({e})."));
                                cx.notify();
                            }
                        })),
                    )
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("settings-banner")
                .debug_selector(|| "settings-banner".into())
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(theme.danger)
                .text_color(theme.danger)
                .children(rows)
                .into_any_element(),
        )
    }

    fn nav(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.category;
        let searching = self.searching();
        let items: Vec<AnyElement> = self
            .categories
            .clone()
            .into_iter()
            .enumerate()
            .map(|(ix, name)| {
                let active = name == selected && !searching;
                let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
                div()
                    .id(SharedString::from(format!("cat-{ix}")))
                    .debug_selector(move || format!("cat-{ix}"))
                    .track_focus(&self.cat_focus[ix])
                    .tab_stop(true)
                    .flex()
                    .items_center()
                    .h(px(CONTROL_H))
                    .px_3()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(theme.accent_subtle).text_color(theme.accent)
                    })
                    .when(!active, |d| d.hover(|s| s.bg(theme.bg_hover)))
                    .child(name)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_category(name, cx)
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .w(px(NAV_W))
            // Im schmalen Fenster bleibt den Einstellungen der größere Teil.
            .max_w(gpui::relative(0.3))
            .flex_none()
            .flex()
            .flex_col()
            .py_2()
            .bg(theme.bg_sidebar)
            .border_r_1()
            .border_color(theme.border_default)
            .children(items)
            .into_any_element()
    }

    fn category_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let category = self.category;
        let changed = changed_keys(category, cx).len();
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_x_3()
            .min_h(px(44.))
            .px_3()
            .child(
                div()
                    .flex_1()
                    .text_color(theme.fg_muted)
                    .child(format!("{category} · {changed} geändert")),
            )
            .when(changed > 0, |d| {
                d.child(
                    button(
                        SharedString::from("reset-category"),
                        "Alle zurücksetzen",
                        ButtonKind::Ghost,
                        cx,
                    )
                    .debug_selector(|| "reset-category".into())
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.reset_category(category, cx),
                    )),
                )
            })
            .into_any_element()
    }

    fn render_row(
        &mut self,
        def: &'static SettingDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = def.key;
        let value = settings(cx).get(key).clone();
        let handle = self.focus_of(key, cx);
        let highlighted = self.highlight == Some(key);
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
        let deferred = browse::deferred(key);
        let control = self.control(def, &value, window, cx);
        let resettable = match crate::appearance::color_key_theme(key) {
            Some(dark) => self.changed_colors(dark, cx).contains(&key),
            None => is_changed(def, &value),
        };
        let reset = resettable.then(|| {
            div()
                .id(SharedString::from(format!("reset-{key}")))
                .debug_selector(move || format!("reset-{key}"))
                .flex_none()
                .p_1()
                .cursor_pointer()
                .tab_stop(true)
                .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
                .hover(|s| s.bg(theme.bg_hover))
                .tooltip(crate::ui::controls::text_tooltip(
                    "Auf Standard zurücksetzen",
                ))
                .child(crate::icons::icon("arrow-counter-clockwise").color(theme.fg_muted))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.reset_key(key, cx)))
        });
        let error = self.field_errors.get(key).cloned();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let row = div()
            .id(SharedString::from(format!("setting-{key}")))
            .debug_selector(move || format!("row-{key}"))
            .track_focus(&handle)
            .tab_stop(true)
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
            .when(highlighted, |d| d.bg(theme.accent_subtle))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let m = ev.keystroke.modifiers;
                // AltGr (Strg+Alt) und Befehle gehören nie dem Dialog.
                if m.control || m.alt || m.platform || m.function {
                    return;
                }
                if !this
                    .row_focus
                    .get(key)
                    .is_some_and(|h| h.is_focused(window))
                {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "left" => this.step(key, -1, window, cx),
                    "right" => this.step(key, 1, window, cx),
                    "space" => this.activate(key, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(def.label))
                    .children(reset),
            )
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(def.help),
            )
            .children(deferred.map(|reason| {
                div()
                    .debug_selector(move || format!("deferred-{key}"))
                    .text_size(small)
                    .text_color(theme.git_modified)
                    .child(reason)
            }))
            .child(control)
            .children(error.map(|e| {
                div()
                    .text_size(small)
                    .text_color(theme.danger)
                    .debug_selector(move || format!("error-{key}"))
                    .child(e)
            }));
        // Wachsen darf die Hülle nur in der Sync-Reihe: dort füllen beide Zeilen
        // die Reihenhöhe, damit ihre Trennlinien auf einer Höhe liegen.
        div()
            .debug_selector(move || format!("rowbox-{key}"))
            .flex_grow_1()
            .border_b_1()
            .border_color(theme.border_default)
            .child(row)
            .into_any_element()
    }

    fn control(
        &mut self,
        def: &'static SettingDef,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        match def.kind {
            Kind::Bool => {
                let on = matches!(value, Value::Boolean(true));
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().debug_selector(move || format!("switch-{key}")).child(
                            switch(SharedString::from(format!("switch-{key}")), on, cx)
                                .tab_stop(false)
                                .on_click(cx.listener(move |this, _: &bool, window, cx| {
                                    this.step(key, 1, window, cx)
                                })),
                        ),
                    )
                    .child(if on { "An" } else { "Aus" })
                    .into_any_element()
            }
            Kind::Choice(options) => {
                let current = value.as_str().unwrap_or_default();
                let selected = options.iter().position(|(v, _)| *v == current).unwrap_or(0);
                let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
                let me = cx.weak_entity();
                let on_select: OnSelect = Rc::new(move |ix, _, cx| {
                    let value = Value::String(options[ix].0.to_string());
                    me.update(cx, |this, cx| this.set_value(key, value, cx))
                        .ok();
                });
                let off: Vec<usize> = options
                    .iter()
                    .enumerate()
                    .filter(|(_, (v, _))| browse::disabled_choices(key).contains(v))
                    .map(|(ix, _)| ix)
                    .collect();
                if options.len() > MAX_SEGMENTS {
                    self.select_control(key, &labels, selected, &off, on_select, cx)
                } else {
                    segmented_with_disabled(
                        SharedString::from(format!("seg-{key}")),
                        &labels,
                        selected,
                        &off,
                        Some(on_select),
                        cx,
                    )
                    .into_any_element()
                }
            }
            Kind::Color => self.color_control(def, window, cx),
            Kind::Text if theme_key_mode(key).is_some() => {
                self.theme_control(theme_key_mode(key) == Some(true), cx)
            }
            Kind::Path if key == "background.image" => self.image_control(def, value, cx),
            Kind::Int { .. } | Kind::Float { .. } => {
                let theme = cx.theme().clone();
                let field_entity = self.ensure_field(def, window, cx);
                let focus = field_entity.read(cx).focus_handle(cx);
                let hint = browse::range_hint(def)
                    .map(|h| match browse::unit_label(key) {
                        Some(unit) => format!("{unit}, {h}"),
                        None => h,
                    })
                    .unwrap_or_default();
                let stepper = |id: &str, label: &'static str, dir: i32, cx: &mut Context<Self>| {
                    button(
                        SharedString::from(format!("{id}-{key}")),
                        label,
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector({
                        let id = format!("{id}-{key}");
                        move || id.clone()
                    })
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.step(key, dir, window, cx),
                    ))
                };
                let _ = focus;
                let slider = browse::is_slider(key)
                    .then(|| self.slider(def, value, cx))
                    .flatten();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(slider)
                    .child(stepper("minus", "−", -1, cx))
                    .child(div().w(px(120.)).flex().child(field_entity))
                    .child(stepper("plus", "+", 1, cx))
                    .child(div().text_color(theme.fg_muted).child(hint))
                    .into_any_element()
            }
            Kind::Text | Kind::Path => {
                let field_entity = self.ensure_field(def, window, cx);
                let pick = matches!(def.kind, Kind::Path).then(|| {
                    button(
                        SharedString::from(format!("pick-{key}")),
                        "Ordner wählen …",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_folder(key, cx)),
                    )
                });
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().flex().child(field_entity))
                    .children(pick)
                    .into_any_element()
            }
            Kind::Font => self.font_control(def, value, window, cx),
            Kind::Keybinding(action) => self.key_control(def, action, value, cx),
        }
    }

    /// Zwischenwert beim Ziehen: nur im Arbeitsspeicher, ohne Datei, ohne
    /// Neuladen. Gleiche Werte melden nichts (so folgt die Last der
    /// Bildrate, nicht der Mausrate); nach `SLIDER_COMMIT_DELAY` ohne weitere
    /// Bewegung wird gespeichert, falls das Loslassen nie ankommt.
    pub(crate) fn preview_slider(&mut self, key: &'static str, v: i64, cx: &mut Context<Self>) {
        if self.slider_preview == Some((key, v)) {
            return;
        }
        self.slider_preview = Some((key, v));
        cx.emit(SettingsEvent::Preview { key, value: v });
        self._slider_commit = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SLIDER_COMMIT_DELAY).await;
            this.update(cx, |this, cx| this.commit_slider(cx)).ok();
        }));
        cx.notify();
    }

    /// Schreibt den Zwischenwert (einmal) und beendet die Vorschau.
    pub(crate) fn commit_slider(&mut self, cx: &mut Context<Self>) {
        self._slider_commit = None;
        if let Some((key, v)) = self.slider_preview.take() {
            if settings(cx).get_i64(key) != v {
                self.set_value(key, Value::Integer(v), cx);
            } else {
                cx.emit(SettingsEvent::Preview { key, value: v });
            }
            cx.notify();
        }
    }

    /// Schieberegler für ganze Zahlen: ein Klick oder Ziehen setzt den Wert.
    fn slider(
        &mut self,
        def: &'static SettingDef,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Kind::Int { min, max } = def.kind else {
            return None;
        };
        let key = def.key;
        let theme = cx.theme().clone();
        let bounds = self.slider_bounds.entry(key).or_default().clone();
        let current = match self.slider_preview {
            Some((k, v)) if k == key => v,
            _ => value.as_integer().unwrap_or(min),
        }
        .clamp(min, max);
        let share = (current - min) as f32 / (max - min).max(1) as f32;
        let set = {
            let bounds = bounds.clone();
            move |this: &mut Self, x: gpui::Pixels, cx: &mut Context<Self>| {
                let b = bounds.get();
                let v = browse::slider_value(
                    f32::from(x),
                    f32::from(b.origin.x),
                    f32::from(b.size.width),
                    min,
                    max,
                );
                if find(key).is_some() {
                    this.preview_slider(key, v, cx);
                }
            }
        };
        let set_move = set.clone();
        Some(
            div()
                .id(SharedString::from(format!("slider-{key}")))
                .debug_selector(move || format!("slider-{key}"))
                .relative()
                .w(px(200.))
                .h(px(CONTROL_H))
                .flex_none()
                .border_1()
                .border_color(theme.border_strong)
                .bg(theme.bg_overlay)
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .bottom_0()
                        .w(gpui::relative(share))
                        .bg(theme.accent_subtle),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(gpui::relative(share))
                        .w(px(2.))
                        .bg(theme.accent),
                )
                .child(
                    canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        this.slider_drag = Some(key);
                        set(this, ev.position.x, cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if this.slider_drag == Some(key) && ev.dragging() {
                        set_move(this, ev.position.x, cx);
                    }
                }))
                .on_mouse_up(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                        this.slider_drag = None;
                        this.commit_slider(cx);
                    }),
                )
                .on_mouse_up_out(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                        this.slider_drag = None;
                        this.commit_slider(cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// Farbfeld: Farbfläche, Hex-Feld und eine Reihe fester Farben.
    fn color_control(
        &mut self,
        def: &'static SettingDef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let theme = cx.theme().clone();
        let field = self.ensure_field(def, window, cx);
        let initial = crate::appearance::parse_color(&self.field_text(key, cx));
        let shown = swatch(key, &self.field_text(key, cx), &theme);
        let title = SharedString::from(
            crate::appearance::color_token(key)
                .map_or("Farbe", |t| t.label)
                .to_string(),
        );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                // Farbfläche öffnet den gemeinsamen Farbwähler.
                div()
                    .id(SharedString::from(format!("color-button-{key}")))
                    .debug_selector(move || format!("color-{key}"))
                    .size(px(CONTROL_H))
                    .flex_none()
                    .border_1()
                    .border_color(theme.border_strong)
                    .bg(shown)
                    .cursor_pointer()
                    .hover({
                        let hover_border = theme.fg_muted;
                        move |s| s.border_color(hover_border)
                    })
                    .tooltip(crate::ui::controls::text_tooltip("Farbe wählen…"))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        this.open_color_popover(
                            key,
                            title.clone(),
                            initial,
                            ev.position(),
                            window,
                            cx,
                        )
                    })),
            )
            .child(div().w(px(120.)).flex().child(field))
            .into_any_element()
    }

    /// Öffnet den Farbwähler für eine Farbeinstellung; „Keine“ setzt auf die
    /// Farbe des Ursprungs zurück.
    fn open_color_popover(
        &mut self,
        key: &'static str,
        title: SharedString,
        initial: Option<[u8; 4]>,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::color_picker::{ColorPopover, PopoverConfig, PopoverResult};
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let this = cx.entity().downgrade();
        ColorPopover::open(
            &overlay,
            PopoverConfig {
                id: "settings-color",
                title,
                initial: initial.map(|c| crate::ui::colour::Rgba::new(c[0], c[1], c[2], c[3])),
                with_alpha: true,
                allow_none: true,
            },
            crate::ui::menu::MenuAnchor::AtPoint(at),
            self.focus.clone(),
            window,
            cx,
            move |result, _, cx| {
                this.update(cx, |this, cx| match result {
                    PopoverResult::Color(c) => {
                        let hex = crate::appearance::format_color([c.r, c.g, c.b, c.a]);
                        this.set_value(key, Value::String(hex), cx)
                    }
                    PopoverResult::None => this.reset_key(key, cx),
                })
                .ok();
            },
        );
    }

    /// Hintergrundbild: Datei wählen (wird in den App-Ordner kopiert) oder entfernen.
    fn image_control(
        &mut self,
        def: &'static SettingDef,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let current = value.as_str().unwrap_or_default().to_string();
        let name = std::path::Path::new(&current)
            .file_name()
            .map(|n| n.to_string_lossy().to_string());
        let key = def.key;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                button(
                    SharedString::from("pick-background-image"),
                    "Bild wählen …",
                    ButtonKind::Secondary,
                    cx,
                )
                .debug_selector(|| "pick-background-image".into())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_image(cx))),
            )
            .when(!current.is_empty(), |d| {
                d.child(
                    button(
                        SharedString::from("remove-background-image"),
                        "Entfernen",
                        ButtonKind::Ghost,
                        cx,
                    )
                    .debug_selector(|| "remove-background-image".into())
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_image(key, cx)),
                    ),
                )
            })
            .child(
                div()
                    .text_color(theme.fg_muted)
                    .child(name.unwrap_or_else(|| "Kein Bild gewählt".to_string())),
            )
            .into_any_element()
    }

    /// Der Ordner der App-Daten neben der Einstellungsdatei, in den Bilder kopiert werden.
    fn data_dir(cx: &App) -> Option<PathBuf> {
        Some(settings(cx).user_path().parent()?.join("backgrounds"))
    }

    fn pick_image(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| this.import_image(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Prüft das Bild, kopiert es in den App-Ordner und merkt sich den Pfad.
    pub(crate) fn import_image(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        let Some(dir) = Self::data_dir(cx) else {
            self.field_errors.insert(
                "background.image",
                "Es gibt keinen Ordner für App-Daten.".into(),
            );
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { crate::appearance::import_image(&source, &dir) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(target) => {
                    // Gleicher Pfad bei neuem Inhalt: erst leeren, damit die Anzeige neu lädt.
                    this.set_value(
                        "background.image",
                        Value::String(target.display().to_string()),
                        cx,
                    );
                    cx.refresh_windows();
                }
                Err(e) => {
                    this.field_errors.insert("background.image", e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn remove_image(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let current = settings(cx).get_str(key).to_string();
        self.reset_key(key, cx);
        // Die kopierte Datei gehört der App und wird mit entfernt.
        if let Some(dir) = Self::data_dir(cx) {
            let p = PathBuf::from(&current);
            if p.parent() == Some(dir.as_path()) {
                let _ = std::fs::remove_file(p);
            }
        }
    }

    // ---------------------------------------------------------------- Themes

    /// Das gewählte dunkle oder helle Theme mit allen Farben und ob es ein eigenes ist.
    fn current_theme(&mut self, dark: bool, cx: &App) -> (ThemeData, bool) {
        let store = settings(cx);
        let name = store.get_str(theme_key(dark));
        let own = crate::theme::stored_colors(store, dark);
        if let Some(t) = themes::builtin(name, dark) {
            return (t.clone(), false);
        }
        if own.is_empty() {
            let t = ThemeData {
                name: themes::STANDARD.into(),
                dark,
                base: None,
                colors: themes::base_colors(None, dark),
            };
            return (t, false);
        }
        // Der Ursprung steht nur in der Datei; er bleibt, solange Name und Ordner gleich bleiben.
        let folder = themes::folder(store);
        let slot = &mut self.theme_base[usize::from(dark)];
        if slot
            .as_ref()
            .is_none_or(|o| o.name != name || o.folder != folder)
        {
            let base = themes::custom(store)
                .into_iter()
                .find(|t| t.name == name)
                .and_then(|t| t.base);
            *slot = Some(ThemeOrigin {
                name: name.to_string(),
                folder,
                base,
            });
        }
        let base = slot.as_ref().and_then(|o| o.base.clone());
        let colors = themes::with_colors(themes::base_colors(base.as_deref(), dark), &own);
        let t = ThemeData {
            name: name.to_string(),
            dark,
            base,
            colors,
        };
        (t, true)
    }

    /// Farben des dunklen oder hellen Themes, die vom Ursprung eines eigenen Themes abweichen.
    fn changed_colors(&mut self, dark: bool, cx: &App) -> Vec<&'static str> {
        let (t, _) = self.current_theme(dark, cx);
        let base = match &t.base {
            Some(b) => themes::base_colors(Some(b), dark),
            // Ein mitgeliefertes Theme weicht nie ab.
            None if themes::builtin(&t.name, dark).is_some() => return Vec::new(),
            None => themes::base_colors(None, dark),
        };
        crate::appearance::COLOR_TOKENS
            .iter()
            .filter(|tok| {
                let of = |c: &[(String, String)]| {
                    c.iter()
                        .find(|(n, _)| n == tok.name)
                        .map(|(_, h)| h.clone())
                };
                of(&t.colors) != of(&base)
            })
            .map(|tok| tok.key(dark))
            .collect()
    }

    /// Wählt `t` für seinen Modus. Der Modus der App bleibt.
    pub(crate) fn use_theme(&mut self, t: &ThemeData, cx: &mut Context<Self>) {
        let own = themes::builtin(&t.name, t.dark).is_none();
        let colors: &[_] = if own { &t.colors } else { &[] };
        let result = self.with_store(cx, |s| s.set_theme(t.dark, &t.name, colors));
        self.theme_note = match result {
            Some(Err(e)) => Some((t.dark, e.to_string())),
            _ => None,
        };
        self.theme_base[usize::from(t.dark)] = own.then(|| ThemeOrigin {
            name: t.name.clone(),
            folder: themes::folder(settings(cx)),
            base: t.base.clone(),
        });
        let keys: Vec<&'static str> = self.fields.keys().copied().collect();
        for key in keys {
            self.sync_field(key, cx);
        }
        cx.notify();
    }

    /// Speichert `t` als eigenes Theme und wählt es.
    fn save_theme(&mut self, t: &ThemeData, cx: &mut Context<Self>) {
        let saved = themes::save(settings(cx), t);
        self.use_theme(t, cx);
        if let Err(e) = saved {
            self.theme_note = Some((t.dark, e));
        }
    }

    /// Setzt eine Farbe. Ein mitgeliefertes Theme bleibt dabei, wie es ist: die Änderung geht in
    /// eine eigene Kopie.
    fn set_theme_color(&mut self, key: &'static str, hex: String, cx: &mut Context<Self>) {
        let (Some(dark), Some(tok)) = (
            crate::appearance::color_key_theme(key),
            crate::appearance::color_token(key),
        ) else {
            return;
        };
        let (mut t, own) = self.current_theme(dark, cx);
        if t.colors.iter().any(|(n, h)| n == tok.name && *h == hex) {
            return;
        }
        if !own {
            t.base = Some(t.name.clone());
            t.name = themes::unique_name(settings(cx), &t.name, " (angepasst)");
        }
        t.colors = themes::with_colors(t.colors, &[(tok.name.to_string(), hex)]);
        self.save_theme(&t, cx);
    }

    fn open_theme_picker(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let key = theme_key(dark);
        let anchor = self.select_anchors.entry(key).or_default().get();
        let current = self.current_theme(dark, cx).0.name;
        let items = themes::custom(settings(cx))
            .into_iter()
            .map(|t| (t, true))
            .chain(themes::builtins().iter().map(|t| (t.clone(), false)))
            .filter(|(t, _)| t.dark == dark)
            .collect();
        let me = cx.weak_entity();
        ThemePicker::open(
            &overlay,
            items,
            &current,
            MenuAnchor::Below(anchor),
            self.focus.clone(),
            window,
            cx,
            move |t, _, cx| {
                me.update(cx, |this, cx| this.use_theme(&t, cx)).ok();
            },
        );
    }

    /// Fragt nach einem freien Namen; `then` bekommt ihn.
    fn ask_theme_name(
        &mut self,
        title: &str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        use crate::views::prompt::{PromptDialog, PromptEvent, PromptKind};
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        // Der eigene Name ist beim Umbenennen nicht vergeben: „nord“ darf „Nord“ werden.
        let mut taken = themes::names(settings(cx));
        taken.retain(|n| *n != initial);
        let before = initial.clone();
        let dialog = PromptDialog::open(
            &overlay,
            PromptKind::Text {
                title: title.into(),
                initial,
                placeholder: "Name des Themes",
            },
            taken,
            self.focus.clone(),
            window,
            cx,
        );
        cx.subscribe(&dialog, move |this, _, ev: &PromptEvent, cx| {
            let PromptEvent::Submit(name) = ev;
            let mut name = themes::clean_name(name);
            // Der Dialog kennt nur den ungekürzten Namen: gekürzt kann er vergeben sein.
            if name.to_lowercase() != before.to_lowercase() {
                name = themes::unique_name(settings(cx), &name, "");
            }
            if !name.is_empty() {
                then(this, name, cx);
            }
        })
        .detach();
    }

    /// Kopie des gewählten Themes unter `name`; danach gilt die Kopie.
    fn copy_theme(&mut self, dark: bool, name: String, cx: &mut Context<Self>) {
        let (mut t, own) = self.current_theme(dark, cx);
        if !own {
            t.base = Some(t.name);
        }
        t.name = name;
        self.save_theme(&t, cx);
    }

    fn rename_theme(&mut self, dark: bool, name: String, cx: &mut Context<Self>) {
        let (mut t, own) = self.current_theme(dark, cx);
        if !own || t.name == name {
            return;
        }
        // Erst speichern, dann löschen: so geht bei einem Fehler nichts verloren.
        let old = std::mem::replace(&mut t.name, name);
        let store = settings(cx);
        let result = if old.to_lowercase() == t.name.to_lowercase() {
            themes::save(store, &t)
        } else {
            themes::save(store, &t).and_then(|()| themes::remove(store, &old))
        };
        match result {
            Ok(()) => self.use_theme(&t, cx),
            Err(e) => self.theme_note = Some((dark, e)),
        }
        cx.notify();
    }

    fn delete_theme(&mut self, dark: bool, cx: &mut Context<Self>) {
        let (t, own) = self.current_theme(dark, cx);
        if !own {
            return;
        }
        match themes::remove(settings(cx), &t.name) {
            Ok(()) => {
                if let Some(standard) = themes::builtin(themes::STANDARD, dark) {
                    self.use_theme(standard, cx);
                }
            }
            Err(e) => self.theme_note = Some((dark, e)),
        }
        cx.notify();
    }

    /// Menü hinter „…“ neben der Auswahl.
    fn open_theme_menu(
        &mut self,
        dark: bool,
        at: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::picker::{ListPicker, PickItem};
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let own = self.current_theme(dark, cx).1;
        let entries: Vec<(ThemeAction, &'static str, &'static str)> = [
            (ThemeAction::New, "Neues Theme …", "plus"),
            (ThemeAction::Rename, "Umbenennen …", "pencil-simple"),
            (ThemeAction::Duplicate, "Duplizieren", "copy"),
            (ThemeAction::Import, "Importieren …", "download-simple"),
            (ThemeAction::Export, "Exportieren …", "export"),
            (ThemeAction::Delete, "Löschen …", "trash"),
        ]
        .into_iter()
        .filter(|(a, ..)| own || !matches!(a, ThemeAction::Rename | ThemeAction::Delete))
        .collect();
        let items = entries
            .iter()
            .map(|(_, label, icon)| PickItem::new(*label).icon(icon))
            .collect();
        let me = cx.weak_entity();
        ListPicker::open(
            &overlay,
            items,
            0,
            MenuAnchor::AtPoint(at),
            self.focus.clone(),
            window,
            cx,
            move |ix, window, cx| {
                me.update(cx, |this, cx| {
                    this.theme_action(entries[ix].0, dark, window, cx)
                })
                .ok();
            },
        );
    }

    fn theme_action(
        &mut self,
        action: ThemeAction,
        dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.current_theme(dark, cx).0.name;
        match action {
            ThemeAction::New => {
                let free = themes::unique_name(settings(cx), &name, "");
                self.ask_theme_name("Neues Theme", free, window, cx, move |this, name, cx| {
                    this.copy_theme(dark, name, cx)
                });
            }
            ThemeAction::Rename => {
                self.ask_theme_name(
                    "Theme umbenennen",
                    name,
                    window,
                    cx,
                    move |this, name, cx| this.rename_theme(dark, name, cx),
                );
            }
            ThemeAction::Duplicate => {
                let free = themes::unique_name(settings(cx), &name, " (Kopie)");
                self.copy_theme(dark, free, cx);
            }
            ThemeAction::Import => self.pick_theme_import(dark, cx),
            ThemeAction::Export => self.pick_theme_export(dark, cx),
            ThemeAction::Delete => {
                use crate::ui::confirm::{ConfirmDialog, ConfirmEvent};
                let Some(overlay) = self.overlay.upgrade() else {
                    return;
                };
                let dialog = ConfirmDialog::open(
                    &overlay,
                    format!("Theme „{name}“ löschen?"),
                    "Danach gilt wieder das Theme „Standard“.",
                    "Löschen",
                    true,
                    self.focus.clone(),
                    window,
                    cx,
                );
                cx.subscribe(&dialog, move |this, _, _: &ConfirmEvent, cx| {
                    this.delete_theme(dark, cx)
                })
                .detach();
            }
        }
    }

    /// Zeile „Dunkles Theme“ oder „Helles Theme“: Vorschau und Name öffnen die Auswahl.
    fn theme_control(&mut self, dark: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let key = theme_key(dark);
        let (current, own) = self.current_theme(dark, cx);
        let cell = self.select_anchors.entry(key).or_default().clone();
        let note = self.theme_note.clone().filter(|(d, _)| *d == dark);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id(SharedString::from(format!("select-{key}")))
                            .debug_selector(move || format!("select-{key}"))
                            .relative()
                            .flex()
                            .items_center()
                            .gap_3()
                            .p_1()
                            .pr_3()
                            .w(px(440.))
                            .border_1()
                            .border_color(theme.border_strong)
                            .bg(theme.bg_overlay)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_hover))
                            .child(
                                canvas(move |b, _, _| cell.set(b), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            .child(theme_picker::preview(&theme_picker::theme_of(&current)))
                            .child(div().flex_1().min_w_0().truncate().child(current.name))
                            .when(own, |d| {
                                d.child(theme_picker::custom_mark(
                                    SharedString::from(format!("custom-{key}")),
                                    cx,
                                ))
                            })
                            .child(crate::icons::icon("caret-down").color(theme.fg_muted))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_theme_picker(dark, window, cx)
                            })),
                    )
                    .child(crate::ui::controls::tipped(
                        "Neu, duplizieren, importieren …",
                        crate::ui::controls::icon_button(
                            SharedString::from(format!("menu-{key}")),
                            "dots-three",
                            false,
                            cx,
                        )
                        .debug_selector(move || format!("menu-{key}"))
                        .on_click(cx.listener(
                            move |this, ev: &ClickEvent, window, cx| {
                                this.open_theme_menu(dark, ev.position(), window, cx)
                            },
                        )),
                    )),
            )
            .children(note.map(|(_, n)| div().text_size(small).text_color(theme.fg_muted).child(n)))
            .into_any_element()
    }

    fn pick_theme_export(&mut self, dark: bool, cx: &mut Context<Self>) {
        let dir = settings(cx)
            .user_path()
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let theme = self.current_theme(dark, cx).0;
        let file = format!("{}.toml", themes::file_stem(&theme.name));
        let rx = cx.prompt_for_new_path(&dir, Some(&file));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let note = match std::fs::write(&path, themes::to_toml(&theme)) {
                    Ok(()) => format!("Theme exportiert nach {}.", path.display()),
                    Err(e) => format!("Der Export ist fehlgeschlagen ({e})."),
                };
                this.update(cx, |this, cx| {
                    this.theme_note = Some((dark, note));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn pick_theme_import(&mut self, dark: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.first().cloned() {
                    this.update(cx, |this, cx| this.import_theme_file(&path, dark, cx))
                        .ok();
                }
            }
        })
        .detach();
    }

    /// Eine Theme-Datei wird zum eigenen Theme und gilt für den Modus, den sie nennt. Fehler
    /// stehen unter der Zeile, von der der Import ausging (`from_dark`).
    pub(crate) fn import_theme_file(
        &mut self,
        path: &std::path::Path,
        from_dark: bool,
        cx: &mut Context<Self>,
    ) {
        match std::fs::read_to_string(path)
            .map_err(|e| format!("Die Datei ließ sich nicht lesen ({e})."))
            .and_then(|text| themes::from_toml(&text))
        {
            Ok(mut t) => {
                t.name = themes::unique_name(settings(cx), &t.name, "");
                self.save_theme(&t, cx);
                let mode = if t.dark { "dunkles" } else { "helles" };
                self.theme_note.get_or_insert_with(|| {
                    let note = format!("„{}“ importiert und als {mode} Theme gewählt.", t.name);
                    (from_dark, note)
                });
            }
            Err(message) => self.theme_note = Some((from_dark, message)),
        }
        cx.notify();
    }

    /// Setzt alle Farben des eigenen Themes auf die seines Ursprungs.
    fn reset_colors(&mut self, cx: &mut Context<Self>) {
        let (mut t, own) = self.current_theme(self.colors_dark, cx);
        if own {
            t.colors = themes::base_colors(t.base.as_deref(), t.dark);
            self.save_theme(&t, cx);
        }
    }

    /// Überschrift eines Abschnitts im Reiter „Aussehen“; vor den Farben mit
    /// „Alle Farben zurücksetzen“.
    fn section_header(
        &mut self,
        title: &'static str,
        first_color: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = self.colors_dark;
        let changed = self.changed_colors(dark, cx).len();
        let on_select: OnSelect = {
            let me = cx.weak_entity();
            Rc::new(move |ix, _, cx| {
                me.update(cx, |this, cx| this.select_color_theme(ix == 0, cx))
                    .ok();
            })
        };
        div()
            .flex()
            .flex_col()
            .when(first_color, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .h(px(44.))
                        .px_3()
                        .mt_3()
                        .child(div().flex_1().child(format!("Farben · {changed} geändert")))
                        .child(div().debug_selector(|| "colors-theme".into()).child(
                            crate::ui::controls::segmented_with_disabled(
                                "colors-theme",
                                &["Dunkel", "Hell"],
                                usize::from(!dark),
                                &[],
                                Some(on_select),
                                cx,
                            ),
                        ))
                        .when(changed > 0, |d| {
                            d.child(
                                button(
                                    SharedString::from("reset-colors"),
                                    "Alle Farben zurücksetzen",
                                    ButtonKind::Ghost,
                                    cx,
                                )
                                .debug_selector(|| "reset-colors".into())
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.reset_colors(cx)
                                    }),
                                ),
                            )
                        }),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("section-{title}")))
                    .debug_selector(move || format!("section-{title}"))
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border_default)
                    .text_color(theme.fg_muted)
                    .child(title),
            )
            .into_any_element()
    }

    /// Auswahlknopf für Einstellungen mit vielen Optionen: die Liste schwebt als
    /// eigenes Overlay unter dem Knopf, die Zeile selbst ändert sich nicht.
    fn select_control(
        &mut self,
        key: &'static str,
        labels: &[&'static str],
        selected: usize,
        off: &[usize],
        on_select: OnSelect,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let anchor = self.select_anchors.entry(key).or_default().clone();
        let cell = anchor.clone();
        let labels_owned: Vec<&'static str> = labels.to_vec();
        let off_owned: Vec<usize> = off.to_vec();
        let me = cx.weak_entity();
        let label = labels.get(selected).copied().unwrap_or_default();
        div()
            .id(SharedString::from(format!("select-{key}")))
            .debug_selector(move || format!("select-{key}"))
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .h(px(CONTROL_H))
            .px_3()
            .min_w(px(160.))
            .border_1()
            .border_color(theme.border_strong)
            .bg(theme.bg_overlay)
            .cursor_pointer()
            .hover(|s| s.bg(theme.bg_hover))
            .child(
                canvas(move |b, _, _| cell.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(div().flex_1().min_w_0().truncate().child(label))
            .child(crate::icons::icon("caret-down").color(theme.fg_muted))
            .on_click(move |_: &ClickEvent, window, cx| {
                let labels = labels_owned.clone();
                let off = off_owned.clone();
                let on_select = on_select.clone();
                let anchor = anchor.get();
                me.update(cx, |this, cx| {
                    let Some(overlay) = this.overlay.upgrade() else {
                        return;
                    };
                    let options = labels
                        .iter()
                        .enumerate()
                        .map(|(i, l)| SelectOption {
                            label: (*l).into(),
                            disabled: off.contains(&i),
                        })
                        .collect();
                    let pick: OnPickFn = Rc::new(move |ix, window, cx| on_select(ix, window, cx));
                    SelectPopup::open(
                        &overlay,
                        anchor,
                        options,
                        Some(selected),
                        "settings-select",
                        this.focus.clone(),
                        pick,
                        window,
                        cx,
                    );
                })
                .ok();
            })
            .into_any_element()
    }

    fn font_control(
        &mut self,
        def: &'static SettingDef,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let theme = cx.theme().clone();
        let field_entity = self.ensure_field(def, window, cx);
        let name = value.as_str().unwrap_or_default().to_string();
        let installed = self.installed.clone();
        let is_installed = |n: &str| installed.iter().any(|x| x.as_ref() == n);
        let role = font_role(key).unwrap_or(FontRole::Ui);
        let (shown, missing) = resolve_font(role, &name, &is_installed);
        let open = self.font_list.as_ref().is_some_and(|l| l.key == key);
        let default_name = browse::value_text(&def.default);
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let preview = div()
            .debug_selector(move || format!("preview-{key}"))
            .font_family(shown.clone())
            .px_2()
            .py_1()
            .border_1()
            .border_color(theme.border_default)
            .child(SAMPLE_TEXT);
        let warning = missing.then(|| {
            div()
                .debug_selector(move || format!("warn-{key}"))
                .flex()
                .items_center()
                .gap_2()
                .text_size(small)
                .text_color(theme.git_modified)
                .child(div().flex_1().min_w_0().child(format!(
                    "Die Schrift „{name}“ ist nicht installiert. Es wird „{shown}“ verwendet."
                )))
                .child(
                    button(
                        SharedString::from(format!("use-default-{key}")),
                        "Standard verwenden",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector(move || format!("use-default-{key}"))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.reset_key(key, cx)),
                    ),
                )
        });
        let list = open.then(|| self.font_list_view(key, &default_name, &name, cx));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().flex().child(field_entity))
                    .child(
                        button(
                            SharedString::from(format!("fonts-{key}")),
                            if open {
                                "Liste schließen"
                            } else {
                                "Liste öffnen"
                            },
                            ButtonKind::Secondary,
                            cx,
                        )
                        .debug_selector(move || format!("fonts-{key}"))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.toggle_font_list(key, window, cx)
                            },
                        )),
                    ),
            )
            .child(preview)
            .children(warning)
            .children(list)
            .into_any_element()
    }

    fn font_list_view(
        &mut self,
        key: &'static str,
        default_name: &str,
        current: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let count = self.font_names(key, cx).len();
        let query_field = self
            .font_list
            .as_ref()
            .map(|l| l.query.clone())
            .expect("Liste ist offen");
        let has_query = !self.font_query(key, cx).is_empty();
        let default_name = default_name.to_string();
        let current = current.to_string();
        let accent = theme.accent;
        let list = uniform_list(
            SharedString::from(format!("font-list-{key}")),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let names = this.font_names(key, cx);
                let query = this.font_query(key, cx);
                let selected = this.font_list.as_ref().map_or(0, |l| l.selected);
                let theme = cx.theme().clone();
                range
                    .filter_map(|ix| names.get(ix).cloned().map(|n| (ix, n)))
                    .map(|(ix, name)| {
                        let is_default_row = ix == 0 && query.is_empty();
                        let label = if is_default_row {
                            format!("Standard ({default_name})")
                        } else {
                            name.clone()
                        };
                        let hits = if query.is_empty() {
                            Vec::new()
                        } else {
                            font_match(&name, &query)
                                .map(|(_, h)| h)
                                .unwrap_or_default()
                        };
                        let styled = gpui::StyledText::new(label.clone())
                            .with_highlights(crate::ui::palette::highlights(&label, &hits, accent));
                        let mark = if is_default_row && current == default_name
                            || !is_default_row && name == current
                        {
                            "✓"
                        } else {
                            ""
                        };
                        div()
                            .id(("font-row", ix))
                            .debug_selector(move || format!("font-row-{ix}"))
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(FONT_ROW_H))
                            .px_2()
                            .cursor_pointer()
                            .when(ix == selected, |d| d.bg(theme.bg_hover))
                            .font_family(SharedString::from(name))
                            .child(div().w(px(16.)).flex_none().child(mark))
                            .child(div().flex_1().truncate().child(styled))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme.fg_muted)
                                    .child(FONT_PREVIEW),
                            )
                            .on_mouse_move(cx.listener(
                                move |this, _: &gpui::MouseMoveEvent, _, cx| {
                                    this.highlight_font(key, ix, cx)
                                },
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.pick_font(key, ix, window, cx)
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.font_scroll)
        .h(px(font_list_height(count)));
        // Das Mausrad gehört der Liste, solange sie scrollen kann; die
        // Einstellungsseite dahinter bleibt stehen.
        let guard = self.font_scroll.clone();
        let _ = has_query;
        div()
            .id(SharedString::from(format!("font-list-box-{key}")))
            .debug_selector(move || format!("font-list-{key}"))
            .relative()
            .border_1()
            .border_color(theme.border_strong)
            .bg(theme.bg_overlay)
            .on_scroll(move |_, _, cx| {
                if guard.is_scrollable() {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .h(px(FONT_ROW_H + 8.))
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child(query_field),
            )
            .child(if count == 0 {
                div()
                    .debug_selector(move || format!("font-empty-{key}"))
                    .h(px(crate::ui::adaptive::EMPTY_H))
                    .px_2()
                    .flex()
                    .items_center()
                    .text_color(theme.fg_muted)
                    .child("Keine Treffer")
                    .into_any_element()
            } else {
                div()
                    .relative()
                    .child(list)
                    .child(crate::ui::scrollbar::list_scrollbar(
                        SharedString::from(format!("font-scrollbar-{key}")),
                        &self.font_scroll,
                    ))
                    .into_any_element()
            })
            .into_any_element()
    }

    fn key_control(
        &mut self,
        def: &'static SettingDef,
        action: &'static str,
        value: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = def.key;
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let overrides = self.keymap_lookup(cx);
        let lookup = |id: &str| overrides.get(id).cloned();
        let keys = effective_keys_at(&lookup, action, 0);
        let recording = self.recording.as_ref().is_some_and(|r| r.key == key);
        let shown = match (&keys, recording) {
            (_, true) => "Taste drücken … (Esc bricht ab)".to_string(),
            (Some(k), _) => format_keys(k, cfg!(target_os = "macos")),
            (None, _) => "Kein Kürzel".to_string(),
        };
        let _ = value;
        let mono = cx
            .try_global::<crate::theme::Fonts>()
            .map(|f| f.families.mono.clone());
        let keys_box = {
            let b = div()
                .debug_selector(move || format!("keys-{key}"))
                .flex()
                .items_center()
                .h(px(CONTROL_H))
                .px_3()
                .border_1()
                .border_color(if recording {
                    theme.accent
                } else {
                    theme.border_strong
                })
                .bg(theme.bg_overlay)
                .child(shown);
            match mono {
                Some(f) => b.font_family(f),
                None => b,
            }
        };
        let swap = self.swap.as_ref().filter(|s| s.key == key).map(|s| {
            let other_label = crate::action_table::find(s.other).map_or(s.other, |a| a.label);
            let text = format!(
                "{} gehört schon zu „{other_label}“. Tauschen gibt dieser Aktion Ihr bisheriges Kürzel.",
                format_keys(&s.keys, cfg!(target_os = "macos"))
            );
            div()
                .debug_selector(move || format!("swap-{key}"))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(small)
                        .text_color(theme.git_modified)
                        .child(text),
                )
                .child(
                    button(
                        SharedString::from(format!("swap-yes-{key}")),
                        "Tauschen",
                        ButtonKind::Primary,
                        cx,
                    )
                    .debug_selector(move || format!("swap-yes-{key}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.do_swap(cx))),
                )
                .child(
                    button(
                        SharedString::from(format!("swap-no-{key}")),
                        "Abbrechen",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector(move || format!("swap-no-{key}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.swap = None;
                        cx.notify();
                    })),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(keys_box)
                    .child(
                        button(
                            SharedString::from(format!("record-{key}")),
                            if recording { "Abbrechen" } else { "Aufnehmen" },
                            ButtonKind::Secondary,
                            cx,
                        )
                        .debug_selector(move || format!("record-{key}"))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                if this.recording.is_some() {
                                    this.recording = None;
                                    cx.notify();
                                } else {
                                    this.start_recording(key, cx);
                                }
                            },
                        )),
                    )
                    .when(keys.is_some(), |d| {
                        d.child(
                            button(
                                SharedString::from(format!("clear-{key}")),
                                "Entfernen",
                                ButtonKind::Ghost,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| this.clear_keys(key, cx),
                            )),
                        )
                    }),
            )
            .children(swap)
            .into_any_element()
    }

    /// Werkzeugleiste, Spaltenkopf und eine Zeile je Aktion: Name, erstes und
    /// zweites Kürzel. Jede Zeile ist ein eigenes Kind der Liste.
    fn key_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let any_changed = crate::action_table::KEYMAP_KEYS
            .iter()
            .chain(crate::action_table::KEYMAP2_KEYS)
            .any(|k| settings(cx).source(k) != Source::Default);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border_default)
            .child(div().flex_1().flex().child(self.key_filter.clone()))
            .child(
                div().flex().child(
                    button(
                        "reset-keys",
                        "Alle Tastenkürzel zurücksetzen …",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector(|| "reset-keys".into())
                    .when(!any_changed, |b| b.opacity(0.5))
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.ask_reset(Confirm::ResetKeys, window, cx);
                        },
                    )),
                ),
            )
            .into_any_element()
    }

    /// Die Kürzel-Tabelle: Spaltenkopf mit festen Breiten und eine virtuelle Liste,
    /// die nur die sichtbaren Zeilen baut.
    fn key_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let head = div()
            .debug_selector(|| "key-table-head".into())
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(28.))
            .border_b_1()
            .border_color(theme.border_strong)
            .text_size(small)
            .text_color(theme.fg_muted)
            .child(div().flex_1().min_w(px(KEY_LABEL_MIN_W)).child("Aktion"))
            .child(div().w(px(KEY_CELL_W)).min_w_0().child("Primär"))
            .child(div().w(px(KEY_CELL_W)).min_w_0().child("Sekundär"))
            .child(div().w(px(KEY_RESET_W)).flex_none().child("Zurücksetzen"));
        let body: AnyElement = if self.key_rows.is_empty() {
            div()
                .p_3()
                .text_color(theme.fg_muted)
                .child(format!("Kein Kürzel zu „{}“.", self.key_query.trim()))
                .into_any_element()
        } else {
            let list = uniform_list(
                "key-table-list",
                self.key_rows.len(),
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|ix| this.key_rows.get(ix).cloned())
                        .collect::<Vec<_>>()
                        .into_iter()
                        .map(|row| this.key_row(row, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.key_scroll)
            .size_full();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list)
                .child(crate::ui::scrollbar::list_scrollbar(
                    "key-table-scrollbar",
                    &self.key_scroll,
                ))
                .into_any_element()
        };
        div()
            .debug_selector(|| "key-table".into())
            .flex_1()
            .min_h(px(120.))
            .flex()
            .flex_col()
            .child(head)
            .child(body)
            .into_any_element()
    }

    /// Rückfrage bei einem Kürzel, das schon einer anderen Aktion gehört.
    fn swap_banner(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let (key, keys, other) = self
            .swap
            .as_ref()
            .map(|s| (s.key, s.keys.clone(), s.other))?;
        let other_label = crate::action_table::find(other).map_or(other, |a| a.label);
        let text = format!(
            "{} gehört schon zu „{other_label}“. Tauschen gibt dieser Aktion deren bisheriges Kürzel.",
            format_keys(&keys, cfg!(target_os = "macos"))
        );
        Some(
            div()
                .debug_selector(move || format!("swap-{key}"))
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(theme.border_default)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(small)
                        .text_color(theme.git_modified)
                        .child(text),
                )
                .child(
                    button(
                        SharedString::from(format!("swap-yes-{key}")),
                        "Tauschen",
                        ButtonKind::Primary,
                        cx,
                    )
                    .debug_selector(move || format!("swap-yes-{key}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.do_swap(cx))),
                )
                .child(
                    button(
                        SharedString::from(format!("swap-no-{key}")),
                        "Abbrechen",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector(move || format!("swap-no-{key}"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.swap = None;
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }

    fn key_row(&mut self, row: browse::KeyRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let action = row.action;
        let id = action.id;
        let primary = slot_key(id, 0).expect("Schlüssel");
        let secondary = slot_key(id, 1).expect("Schlüssel");
        let highlighted = self.highlight == Some(primary) || self.highlight == Some(secondary);
        let cells = [primary, secondary].map(|k| {
            let shown = if k == primary {
                row.primary.clone()
            } else {
                row.secondary.clone()
            };
            self.key_cell(k, shown, cx)
        });
        div()
            .id(SharedString::from(format!("keyrow-{id}")))
            .debug_selector(move || format!("row-{primary}"))
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(KEY_ROW_H))
            .border_b_1()
            .border_color(theme.border_default)
            .when(highlighted, |d| d.bg(theme.accent_subtle))
            .child(
                div()
                    .flex_1()
                    .min_w(px(KEY_LABEL_MIN_W))
                    .flex()
                    .flex_col()
                    .id(SharedString::from(format!("keylabel-{id}")))
                    .debug_selector(move || format!("keylabel-{primary}"))
                    .tooltip(crate::ui::controls::text_tooltip(action.label))
                    // Untereinander, damit der Name die ganze Spalte bekommt.
                    .child(div().truncate().line_height(px(18.)).child(action.label))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(small)
                            .line_height(px(16.))
                            .text_color(theme.fg_muted)
                            .child(action.category)
                            .children(row.conflict.then(|| {
                                div()
                                    .debug_selector(move || format!("conflict-{primary}"))
                                    .text_color(theme.git_modified)
                                    .child("Konflikt")
                            })),
                    ),
            )
            .children(cells)
            .child(
                div()
                    .w(px(KEY_RESET_W))
                    .flex_none()
                    .flex()
                    .children(row.changed.then(|| {
                        button(
                            SharedString::from(format!("reset-{primary}")),
                            "Zurücksetzen",
                            ButtonKind::Ghost,
                            cx,
                        )
                        .debug_selector(move || format!("reset-{primary}"))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| this.reset_action_keys(id, cx),
                        ))
                    })),
            )
            .into_any_element()
    }

    /// Ein Kürzel-Feld: Klick oder `Eingabe` nimmt auf, `Entf` löscht.
    fn key_cell(
        &mut self,
        key: &'static str,
        keys: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (focus_bg, focus_border) = crate::ui::controls::focus_colors(&theme);
        let recording = self.recording.as_ref().is_some_and(|r| r.key == key);
        let handle = self.focus_of(key, cx);
        let shown = match (&keys, recording) {
            (_, true) => "Taste drücken …".to_string(),
            (Some(k), _) => k.clone(),
            (None, _) => "–".to_string(),
        };
        let mono = cx
            .try_global::<crate::theme::Fonts>()
            .map(|f| f.families.mono.clone());
        let boxed = div()
            .id(SharedString::from(format!("cell-{key}")))
            .debug_selector(move || format!("keys-{key}"))
            .track_focus(&handle)
            .tab_stop(true)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .h(px(CONTROL_H))
            .px_2()
            .border_2()
            .border_color(if recording {
                theme.accent
            } else {
                theme.border_strong
            })
            .focus_visible(move |s| s.bg(focus_bg).border_color(focus_border))
            .bg(theme.bg_overlay)
            .when(keys.is_none() && !recording, |d| {
                d.text_color(theme.fg_muted)
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.recording.as_ref().is_some_and(|r| r.key == key) {
                    this.recording = None;
                    cx.notify();
                } else {
                    this.start_recording(key, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let m = ev.keystroke.modifiers;
                if m.control || m.alt || m.platform || m.function || this.recording.is_some() {
                    return;
                }
                let focused = this
                    .row_focus
                    .get(key)
                    .is_some_and(|h| h.is_focused(window));
                if focused && matches!(ev.keystroke.key.as_str(), "delete" | "backspace") {
                    this.clear_keys(key, cx);
                    cx.stop_propagation();
                }
            }))
            .tooltip(crate::ui::controls::text_tooltip(shown.clone()))
            .child(div().truncate().child(shown));
        let boxed = match mono {
            Some(f) => boxed.font_family(f),
            None => boxed,
        };
        div()
            .w(px(KEY_CELL_W))
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .child(boxed)
            .children(keys.is_some().then(|| {
                button(
                    SharedString::from(format!("clear-{key}")),
                    "×",
                    ButtonKind::Ghost,
                    cx,
                )
                .debug_selector(move || format!("clear-{key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.clear_keys(key, cx)))
            }))
            .into_any_element()
    }

    /// Reiter „Über“: Version, Link, Lizenz und Roadmap.
    /// Konto und Ordner im Reiter „Git“: Zustand und die Aktionen dazu.
    fn git_account_block(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let snap = cx
            .try_global::<crate::gitsvc::AccountSnapshot>()
            .cloned()
            .unwrap_or_default();
        let status = match (&snap.provider, &snap.user, &snap.token) {
            (Some(p), user, Some(t)) => format!(
                "{} bei {} · {} · {}",
                user.clone().unwrap_or_else(|| "Konto".into()),
                p.name(),
                crate::git::account::permissions_summary(*p, snap.app_token),
                t.text
            ),
            _ => "Nicht angemeldet.".to_string(),
        };
        let act = |id: &'static str,
                   label: &'static str,
                   kind: ButtonKind,
                   cx: &mut Context<Self>,
                   make: fn() -> Box<dyn gpui::Action>| {
            // Wie im Menü: ohne Konto oder Repo ausgegraut.
            let name = make().name();
            let name = name.rsplit("::").next().unwrap_or(name);
            let off = crate::gitsvc::account_availability(cx, name).and_then(|a| a.disabled);
            button(id, label, kind, cx)
                .disabled(off.is_some())
                .debug_selector(move || id.to_string())
                .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                    window.dispatch_action(make(), cx);
                }))
        };
        div()
            .id("git-account-block")
            .debug_selector(|| "git-account-block".into())
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .child(div().text_color(theme.fg_default).child("Konto und Ordner"))
            .child(
                div()
                    .debug_selector(|| "git-account-status".into())
                    .text_color(theme.fg_muted)
                    .child(SharedString::from(status)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(act(
                        "set-manage",
                        "Notizen-Ordner verwalten…",
                        ButtonKind::Secondary,
                        cx,
                        || Box::new(crate::actions::ManageGitFolder),
                    ))
                    .child(act(
                        "set-logout",
                        "Abmelden",
                        ButtonKind::Secondary,
                        cx,
                        || Box::new(crate::actions::GitLogout),
                    ))
                    .child(act(
                        "set-switch-account",
                        "Konto wechseln",
                        ButtonKind::Secondary,
                        cx,
                        || Box::new(crate::actions::GitSwitchAccount),
                    ))
                    .child(act(
                        "set-detach",
                        "Repo trennen",
                        ButtonKind::Danger,
                        cx,
                        || Box::new(crate::actions::DisconnectGit),
                    ))
                    .child(act(
                        "set-permissions",
                        "Berechtigungen auf GitHub verwalten",
                        ButtonKind::Ghost,
                        cx,
                        || Box::new(crate::actions::GitManagePermissions),
                    ))
                    .child(act(
                        "set-repo-github",
                        "Repo auf GitHub verwalten",
                        ButtonKind::Ghost,
                        cx,
                        || Box::new(crate::actions::GitManageRepoOnGitHub),
                    )),
            )
            .into_any_element()
    }

    fn about_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let sections: Vec<AnyElement> = crate::roadmap::sections()
            .into_iter()
            .map(|section| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(theme.fg_default).child(section.title))
                    .children(section.items.into_iter().map(|item| {
                        div()
                            .flex()
                            .gap_2()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child(if item.done { "☑" } else { "☐" })
                            .child(div().flex_1().min_w_0().child(item.text))
                    }))
                    .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "about".into())
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(div().child(format!("Staged {}", env!("CARGO_PKG_VERSION"))))
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("Notiz-App für den Desktop mit eingebauter Git-Sicherung"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        button("about-github", GITHUB_URL_LABEL, ButtonKind::Secondary, cx)
                            .debug_selector(|| "about-github".into())
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.open_url(GITHUB_URL)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(theme.fg_muted)
                            .child("Öffnet den Browser."),
                    ),
            )
            .child(div().pt_3().child("Lizenz"))
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("Staged steht unter der Apache-License 2.0."),
            )
            .child(
                div().flex().child(
                    button(
                        "about-licenses",
                        "Lizenzen Dritter anzeigen",
                        ButtonKind::Secondary,
                        cx,
                    )
                    .debug_selector(|| "about-licenses".into())
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| {
                            cx.emit(SettingsEvent::ShowLicenses)
                        }),
                    ),
                ),
            )
            .child(div().pt_3().child("Roadmap"))
            .children(sections)
            .into_any_element()
    }

    /// Plan und Rückfragen zum Speichern im Repo, über der Liste.
    fn repo_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        if let Some(state) = &self.plan {
            let repo = settings(cx)
                .repo_path()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let label_of = |k: &str| find(k).map_or(k.to_string(), |d| d.label.to_string());
            let show = |k: &str, v: &Value| {
                find(k).map_or_else(|| browse::value_text(v), |d| display_value(d, v))
            };
            let mut lines: Vec<String> = vec![
                format!("Ziel: {repo}"),
                if state.plan.repo_file_exists {
                    "Im Repo liegt schon eine Einstellungsdatei.".to_string()
                } else {
                    "Im Repo gibt es noch keine Einstellungsdatei; sie wird angelegt.".to_string()
                },
                format!(
                    "„Meine hochladen“ schreibt {} Einstellungen in diese Datei.",
                    state.plan.will_write.len()
                ),
            ];
            if !state.plan.will_write.is_empty() {
                let names: Vec<String> = state
                    .plan
                    .will_write
                    .iter()
                    .take(6)
                    .map(|k| label_of(k))
                    .collect();
                let more = state.plan.will_write.len().saturating_sub(6);
                lines.push(format!(
                    "Darunter: {}{}",
                    names.join(", "),
                    if more > 0 {
                        format!(" und {more} weitere")
                    } else {
                        String::new()
                    }
                ));
            }
            lines.push("Geräte-spezifische Einstellungen bleiben in meiner Datei.".to_string());
            for (k, mine, theirs) in state.plan.differing.iter().take(8) {
                lines.push(format!(
                    "Unterschied bei „{}“: meine {}, im Repo {}",
                    label_of(k),
                    show(k, mine),
                    show(k, theirs)
                ));
            }
            let error = state.error.clone();
            return Some(
                div()
                    .id("repo-plan")
                    .debug_selector(|| "repo-plan".into())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .m_3()
                    .p_3()
                    .border_1()
                    .border_color(theme.accent)
                    .bg(theme.bg_overlay)
                    .child("Einstellungen im Repo speichern")
                    .children(
                        lines
                            .into_iter()
                            .map(|l| div().text_size(small).text_color(theme.fg_muted).child(l)),
                    )
                    .children(error.map(|e| div().text_color(theme.danger).child(e)))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .pt_2()
                            .child(
                                button("plan-upload", "Meine hochladen", ButtonKind::Primary, cx)
                                    .debug_selector(|| "plan-upload".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.enable_repo(EnableChoice::UploadMine, cx)
                                    })),
                            )
                            .child(
                                button("plan-adopt", "Repo übernehmen", ButtonKind::Secondary, cx)
                                    .debug_selector(|| "plan-adopt".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.enable_repo(EnableChoice::AdoptRepo, cx)
                                    })),
                            )
                            .child(
                                button("plan-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                                    .debug_selector(|| "plan-cancel".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.plan = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if matches!(self.confirm, Some(Confirm::DisableRepo)) {
            return Some(
                div()
                    .id("repo-disable")
                    .debug_selector(|| "repo-disable".into())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .m_3()
                    .p_3()
                    .border_1()
                    .border_color(theme.accent)
                    .bg(theme.bg_overlay)
                    .child("Nicht mehr im Repo speichern")
                    .child(
                        div().text_size(small).text_color(theme.fg_muted).child(
                            "Die Repo-Datei bleibt unverändert. Sollen die Werte, die jetzt aus dem Repo kommen, als Kopie in meine Datei?",
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .pt_2()
                            .child(
                                button("disable-keep", "Kopie behalten", ButtonKind::Primary, cx)
                                    .debug_selector(|| "disable-keep".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.disable_repo(true, cx)
                                    })),
                            )
                            .child(
                                button("disable-drop", "Meine Werte behalten", ButtonKind::Secondary, cx)
                                    .debug_selector(|| "disable-drop".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.disable_repo(false, cx)
                                    })),
                            )
                            .child(
                                button("disable-cancel", "Abbrechen", ButtonKind::Ghost, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.confirm = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    fn advanced_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let small = cx
            .try_global::<crate::theme::Fonts>()
            .map_or(px(12.), |f| f.scale.ui_small);
        let user = settings(cx).user_path().display().to_string();
        let repo = settings(cx).repo_path().map(|p| p.display().to_string());
        let repo_on = settings(cx).get_bool("git.settings_in_repo");
        let mono = cx
            .try_global::<crate::theme::Fonts>()
            .map(|f| f.families.mono.clone());
        let path_line = |label: &str, path: String| {
            let value = div().debug_selector(|| "settings-path".into()).child(path);
            let value = match &mono {
                Some(f) => value.font_family(f.clone()),
                None => value,
            };
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(small)
                        .text_color(theme.fg_muted)
                        .child(label.to_string()),
                )
                .child(value)
        };
        let import_card = self.import.clone().map(|plan| {
            let fmt = |v: &Value| {
                let t = browse::value_text(v);
                if t.is_empty() {
                    "leer".to_string()
                } else {
                    t
                }
            };
            let lines: Vec<AnyElement> = plan
                .changes
                .iter()
                .map(|c| {
                    div()
                        .text_size(small)
                        .child(format!("{}: {} → {}", c.label, fmt(&c.old), fmt(&c.new)))
                        .into_any_element()
                })
                .collect();
            let skipped = (!plan.skipped.is_empty()).then(|| {
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(format!(
                        "Nicht übernommen: {}",
                        plan.skipped
                            .iter()
                            .map(|(k, why)| format!("{k} ({why})"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
            });
            let n = plan.changes.len();
            div()
                .debug_selector(|| "import-plan".into())
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .border_1()
                .border_color(theme.border_strong)
                .child(div().child(if n == 0 {
                    "Nichts zu ändern: alles gilt schon so.".to_string()
                } else {
                    format!("{n} Änderungen:")
                }))
                .children(lines)
                .children(skipped)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .pt_1()
                        .when(n > 0, |d| {
                            d.child(
                                button("import-yes", "Importieren", ButtonKind::Primary, cx)
                                    .debug_selector(|| "import-yes".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.apply_import(cx)
                                    })),
                            )
                        })
                        .child(
                            button(
                                "import-no",
                                if n > 0 { "Abbrechen" } else { "Schließen" },
                                ButtonKind::Secondary,
                                cx,
                            )
                            .debug_selector(|| "import-no".into())
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.import = None;
                                    cx.notify();
                                },
                            )),
                        ),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .child(div().child("Einstellungsdatei"))
            .child(path_line("Meine Datei", user))
            .children(
                repo.filter(|_| repo_on)
                    .map(|r| path_line("Repo-Datei (gilt für alle Geräte)", r)),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("reveal-file", "Im Dateimanager zeigen", ButtonKind::Secondary, cx)
                            .debug_selector(|| "reveal-file".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.reveal_settings_file(cx)
                            })),
                    )
                    .child(
                        button("reload-file", "Datei neu laden", ButtonKind::Secondary, cx)
                            .debug_selector(|| "reload-file".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.emit(SettingsEvent::Reload);
                                this.note = Some("Die Einstellungsdatei wurde neu geladen.".to_string());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("Änderungen von außen (Editor, git pull) lädt Staged von selbst. Neu laden ist für den Fall, dass das nicht greift."),
            )
            .child(div().pt_3().child("Export und Import"))
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child("Exportiert deine geänderten Einstellungen als TOML-Datei. Beim Import siehst du vorab, was sich ändert. Zugangsdaten und gerätegebundene Werte (Pfade, Fenstergröße) sind nie dabei."),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("export-settings", "Exportieren …", ButtonKind::Secondary, cx)
                            .debug_selector(|| "export-settings".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_export(cx))),
                    )
                    .child(
                        button("import-settings", "Importieren …", ButtonKind::Secondary, cx)
                            .debug_selector(|| "import-settings".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_import(cx))),
                    ),
            )
            .children(import_card)
            .child(div().pt_3().child("Alles zurücksetzen"))
            .child(
                div()
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(if repo_on {
                        "Setzt jede Einstellung auf Standard, auch die Werte in der Repo-Datei. Notizen bleiben unberührt."
                    } else {
                        "Setzt jede Einstellung auf Standard. Notizen bleiben unberührt."
                    }),
            )
            .child(
                div().flex().child(
                    button("reset-all", "Alles zurücksetzen …", ButtonKind::Danger, cx)
                        .debug_selector(|| "reset-all".into())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_reset(Confirm::ResetAll, window, cx);
                        })),
                ),
            )
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (ui, small) = cx
            .try_global::<crate::theme::Fonts>()
            .map_or((px(14.), px(12.)), |f| (f.scale.ui, f.scale.ui_small));
        // Felder zeigen Änderungen von außen, solange niemand darin tippt.
        let keys: Vec<&'static str> = self.fields.keys().copied().collect();
        for key in keys {
            if self.focused_field(window, cx) != Some(key) && !self.field_errors.contains_key(key) {
                self.sync_field(key, cx);
            }
        }
        if let Some((ix, top)) = self
            .pending_scroll
            .and_then(|(k, top)| self.child_index(k).map(|ix| (ix, top)))
        {
            // Die Maße der Zeilen gibt es erst nach dem ersten Bild; bis dahin nochmal.
            if top {
                self.scroll.scroll_to_top_of_item(ix);
            } else {
                self.scroll.scroll_to_item(ix);
            }
            if self.scroll.bounds_for_item(ix).is_some() {
                self.pending_scroll = None;
            }
            cx.notify();
        } else {
            self.pending_scroll = None;
        }
        let about = self.category == ABOUT && !self.searching();
        let keys_tab = self.category == KEYS_TAB && !self.searching();
        let general = self.category == GENERAL && !self.searching();
        let mut children: Vec<AnyElement> = Vec::new();
        self.refresh_table(cx);
        if !about {
            if !self.searching() {
                children.push(self.category_header(cx));
            }
            let rows = self.visible();
            if rows.is_empty() && !keys_tab && !general {
                children.push(
                    div()
                        .p_3()
                        .text_color(theme.fg_muted)
                        .child(format!("Keine Einstellung zu „{}“.", self.query.trim()))
                        .into_any_element(),
                );
            }
            // Modus, Auslöser und Intervall der automatischen Sicherung stehen
            // nebeneinander.
            let mut group: Vec<AnyElement> = Vec::new();
            let mut last_section: Option<&'static str> = None;
            for def in rows {
                if !self.searching() {
                    if let Some(section) = browse::section_of(def.key) {
                        if last_section != Some(section) {
                            last_section = Some(section);
                            let first_color =
                                crate::appearance::COLOR_GROUPS.first() == Some(&section);
                            children.push(self.section_header(section, first_color, cx));
                        }
                    }
                }
                let el = self.render_row(def, window, cx);
                if browse::SYNC_OPTIONS.contains(&def.key) {
                    group.push(el);
                } else {
                    children.extend(sync_options_row(std::mem::take(&mut group)));
                    children.push(el);
                }
            }
            children.extend(sync_options_row(group));
            if self.category == "Git" && !self.searching() {
                children.push(self.git_account_block(cx));
                children.push(
                    div()
                        .flex()
                        .px_3()
                        .py_2()
                        .child(
                            button(
                                "open-repo-in-browser",
                                "Repo im Browser öffnen",
                                ButtonKind::Secondary,
                                cx,
                            )
                            .debug_selector(|| "open-repo-in-browser".into())
                            .on_click(cx.listener(
                                |_, _: &ClickEvent, window, cx| {
                                    window.dispatch_action(
                                        Box::new(crate::actions::OpenRepoInBrowser),
                                        cx,
                                    );
                                },
                            )),
                        )
                        .into_any_element(),
                );
            }
        }
        let toolbar = keys_tab.then(|| self.key_toolbar(cx));
        let swap_banner = if keys_tab { self.swap_banner(cx) } else { None };
        let key_table = keys_tab.then(|| self.key_table(cx));
        let banner = self.banner(cx);
        let repo_panel = self.repo_panel(cx);
        let nav = self.nav(cx);
        let note = self.note.clone();
        let body = if about {
            self.about_panel(cx)
        } else if general {
            self.advanced_panel(cx)
        } else {
            div().into_any_element()
        };
        div()
            .id("settings")
            .debug_selector(|| "settings".into())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(ui)
            .text_color(theme.fg_default)
            .on_action(cx.listener(|this, _: &menu::SelectNext, window, cx| {
                if !this.step_font_list(1, window, cx) {
                    this.move_focus(1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &menu::SelectPrev, window, cx| {
                if !this.step_font_list(-1, window, cx) {
                    this.move_focus(-1, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                if !this.confirm(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &menu::Close, window, cx| {
                if !this.cancel(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.close(window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(crate::ui::overlay::HEAD_H))
                    .flex_none()
                    .pl_3()
                    .pr(px(crate::ui::overlay::CLOSE_RESERVE))
                    .border_b_1()
                    .border_color(theme.border_default)
                    .child("Einstellungen")
                    .child(div().flex_1().flex().child(self.search.clone())),
            )
            .children(banner)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .children(repo_panel)
                            .children(toolbar)
                            .children(note.map(|n| {
                                div()
                                    .px_3()
                                    .py_1()
                                    .text_size(small)
                                    .text_color(theme.fg_muted)
                                    .child(n)
                            }))
                            .child(
                                // Auf dem Kürzel-Reiter bleibt für die Einstellungen
                                // des Reiters wenig Platz; die Tabelle füllt den Rest.
                                div()
                                    .when(!keys_tab, |d| d.flex_1().min_h_0())
                                    .when(keys_tab, |d| d.flex_none().max_h(px(188.)))
                                    .flex()
                                    .flex_col()
                                    .child(crate::ui::scrollbar::scroll_pane(
                                        "settings-scrollbar",
                                        &self.scroll,
                                        div()
                                            .id("settings-list")
                                            .debug_selector(|| "settings-list".into())
                                            .flex()
                                            .flex_col()
                                            .overflow_y_scroll()
                                            .track_scroll(&self.scroll)
                                            .children(children)
                                            .child(body),
                                    )),
                            )
                            .children(swap_banner)
                            .children(key_table),
                    ),
            )
            .child(
                div()
                    .h(px(28.))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border_default)
                    .text_size(small)
                    .text_color(theme.fg_muted)
                    .child(div().min_w_0().truncate().child(
                        "Änderungen wirken sofort · ↑↓: Zeilen · ←→: ändern · Eingabe: wählen · Esc: schließen",
                    )),
            )
    }
}

/// Die Zeilen der Sync-Optionen in einer Reihe; umbrochen, wenn der Platz fehlt.
fn sync_options_row(group: Vec<AnyElement>) -> Option<AnyElement> {
    match group.len() {
        0 => None,
        1 => group.into_iter().next(),
        _ => Some(
            div()
                .id("sync-options")
                .debug_selector(|| "sync-options".into())
                .flex()
                .flex_wrap()
                .children(
                    group
                        .into_iter()
                        .map(|el| div().flex_1().min_w(px(300.)).flex().flex_col().child(el)),
                )
                .into_any_element(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::OpenPalette;
    use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};
    use std::cell::Cell;

    struct Host {
        base: FocusHandle,
        stack: Entity<OverlayStack>,
        palettes: Rc<Cell<u32>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .on_action(cx.listener(|this, _: &OpenPalette, _, _| {
                    this.palettes.set(this.palettes.get() + 1)
                }))
                .child(div().track_focus(&self.base).w(px(10.)).h(px(10.)))
                .child(self.stack.clone())
        }
    }

    struct Fx {
        window: WindowHandle<Host>,
        stack: Entity<OverlayStack>,
        base: FocusHandle,
        palettes: Rc<Cell<u32>>,
        dir: tempfile::TempDir,
    }

    impl Fx {
        fn user_file(&self) -> PathBuf {
            self.dir.path().join("cfg").join("settings.toml")
        }

        fn repo_file(&self) -> PathBuf {
            self.dir.path().join("notes/.staged/settings.toml")
        }
    }

    fn fixture(cx: &mut TestAppContext, user_toml: &str) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("cfg").join("settings.toml");
        std::fs::create_dir_all(user.parent().unwrap()).unwrap();
        std::fs::write(&user, user_toml).unwrap();
        let repo = dir.path().join("notes/.staged/settings.toml");
        std::fs::create_dir_all(repo.parent().unwrap()).unwrap();
        cx.update(|cx| {
            crate::theme::set_theme(crate::theme::Theme::dark(), cx);
            crate::theme::register_fonts(cx).unwrap();
            crate::theme::init_fonts(cx);
            let (bindings, _) = crate::keymap::build_keymap(&|_| None, cx);
            cx.bind_keys(bindings);
            let (store, _) = SettingsStore::load(user.clone(), Some(repo.clone()));
            cx.set_global(AppSettings(store));
        });
        let palettes = Rc::new(Cell::new(0));
        let counter = palettes.clone();
        let window = cx.add_window(move |window, cx| {
            let base = cx.focus_handle();
            window.focus(&base, cx);
            Host {
                base,
                stack: cx.new(|_| OverlayStack::new()),
                palettes: counter,
            }
        });
        let (base, stack) = window
            .read_with(cx, |h, _| (h.base.clone(), h.stack.clone()))
            .unwrap();
        Fx {
            window,
            stack,
            base,
            palettes,
            dir,
        }
    }

    fn open(fx: &Fx, cx: &mut TestAppContext, key: Option<&str>) -> Entity<SettingsView> {
        let view = fx
            .window
            .update(cx, |_, window, cx| {
                SettingsView::open(&fx.stack, key, fx.base.clone(), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        // Das Springen zur Zeile braucht ein zweites Bild.
        for _ in 0..3 {
            fx.window
                .update(cx, |_, window, _| window.refresh())
                .unwrap();
            cx.run_until_parked();
        }
        view
    }

    /// Im Test kennt das Textsystem keine Schriften; der Dialog bekommt eine Liste.
    fn install_fonts(view: &Entity<SettingsView>, cx: &mut TestAppContext, names: &[&str]) {
        let names: Vec<SharedString> = names
            .iter()
            .map(|n| SharedString::from(n.to_string()))
            .collect();
        view.update(cx, |v, cx| {
            v.installed = Rc::new(names);
            cx.notify();
        });
        cx.run_until_parked();
    }

    fn goto(view: &Entity<SettingsView>, cx: &mut VisualTestContext, key: &str) {
        view.update_in(cx, |v, window, cx| v.go_to(key, window, cx));
        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
    }

    fn store<R>(cx: &mut VisualTestContext, f: impl FnOnce(&SettingsStore) -> R) -> R {
        cx.update(|_, cx| f(&cx.global::<AppSettings>().0))
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let b = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} nicht zu sehen"));
        cx.simulate_click(b.center(), Modifiers::none());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn change_applies_immediately_and_reset_restores_default(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("editor.wrap"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("origin-editor.wrap").is_none(),
            "keine Herkunftsmarke bei Standard"
        );
        assert!(
            vcx.debug_bounds("reset-editor.wrap").is_none(),
            "Zurücksetzen nur bei Abweichung vom Standard"
        );
        assert!(store(&mut vcx, |s| s.get_bool("editor.wrap")));
        click(&mut vcx, "switch-editor.wrap");
        assert!(
            !store(&mut vcx, |s| s.get_bool("editor.wrap")),
            "sofort geändert"
        );
        assert_eq!(store(&mut vcx, |s| s.source("editor.wrap")), Source::User);
        let on_disk = std::fs::read_to_string(fx.user_file()).unwrap();
        assert!(on_disk.contains("wrap = false"), "{on_disk}");
        click(&mut vcx, "reset-editor.wrap");
        assert!(store(&mut vcx, |s| s.get_bool("editor.wrap")));
        assert_eq!(
            store(&mut vcx, |s| s.source("editor.wrap")),
            Source::Default
        );
        assert!(vcx.debug_bounds("reset-editor.wrap").is_none());
        // Auswahl: ein Klick auf ein Segment schreibt den Wert.
        goto(&view, &mut vcx, "appearance.theme");
        click(&mut vcx, "seg-appearance.theme-2");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.theme").to_string()),
            "dark"
        );
        // Zahl: Plus schreibt sofort, begrenzt auf den Bereich.
        goto(&view, &mut vcx, "appearance.font_size");
        click(&mut vcx, "plus-appearance.font_size");
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.font_size")), 16);
        for _ in 0..5 {
            click(&mut vcx, "plus-appearance.font_size");
        }
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.font_size")), 18);
    }

    #[gpui::test]
    fn many_option_choices_float_a_list_and_leave_the_row_alone(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("background.pattern"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.run_until_parked();
        goto(&view, &mut vcx, "background.pattern");
        let row = vcx.debug_bounds("row-background.pattern").expect("Zeile");
        let dialog = vcx.debug_bounds("settings").map(|b| b.size);
        click(&mut vcx, "select-background.pattern");
        let list = vcx
            .debug_bounds("settings-select-popup")
            .expect("schwebende Liste");
        assert_eq!(
            vcx.debug_bounds("row-background.pattern"),
            Some(row),
            "die Zeile bleibt, wie sie ist"
        );
        assert_eq!(vcx.debug_bounds("settings").map(|b| b.size), dialog);
        assert!(list.size.height > px(40.));
        // Zweite Option per Tastatur wählen: schreibt den Wert, Liste ist zu.
        vcx.simulate_keystrokes("down enter");
        vcx.run_until_parked();
        assert_ne!(
            store(&mut vcx, |s| s.get_str("background.pattern").to_string()),
            "none"
        );
        assert!(vcx.debug_bounds("settings-select-popup").is_none());
    }

    #[gpui::test]
    fn git_settings_offer_the_repo_in_the_browser(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let _view = open(&fx, cx, Some("git.mode"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("open-repo-in-browser").is_some());
    }

    #[gpui::test]
    fn interval_setting_sits_next_to_mode_and_is_clamped(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("git.mode"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.run_until_parked();
        let mode = vcx.debug_bounds("row-git.mode").expect("Modus");
        let trigger = vcx.debug_bounds("row-git.auto_trigger").expect("Auslöser");
        let interval = vcx
            .debug_bounds("row-git.auto_interval_s")
            .expect("Intervall");
        // Nebeneinander: Modus links, direkt daneben das Intervall (gleiche Reihe).
        assert!(
            mode.right() <= interval.left() + px(1.),
            "{mode:?} {interval:?}"
        );
        assert!((mode.top() - interval.top()).abs() < px(2.));
        let box_of = |cx: &mut VisualTestContext, key: &str| {
            cx.debug_bounds(Box::leak(format!("rowbox-{key}").into_boxed_str()))
                .expect("Zeilenhülle")
        };
        assert_eq!(
            box_of(&mut vcx, "git.mode").bottom(),
            box_of(&mut vcx, "git.auto_interval_s").bottom(),
            "Trennlinien von Modus und Intervall auf einer Höhe"
        );
        assert!(trigger.top() >= mode.bottom() - px(1.), "Auslöser darunter");
        // Der Auslöser wählt sich per Klick (er steht schon im Bild); Zahlen
        // werden auf 5 bis 3600 begrenzt.
        click(&mut vcx, "seg-git.auto_trigger-2");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("git.auto_trigger").to_string()),
            "on_close"
        );
        view.update_in(&mut vcx, |v, window, cx| {
            v.activate("git.auto_interval_s", window, cx)
        });
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("99999");
        vcx.simulate_keystrokes("enter");
        assert_eq!(store(&mut vcx, |s| s.get_i64("git.auto_interval_s")), 3600);
        view.update_in(&mut vcx, |v, window, cx| {
            v.activate("git.auto_interval_s", window, cx)
        });
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("1");
        vcx.simulate_keystrokes("enter");
        assert_eq!(store(&mut vcx, |s| s.get_i64("git.auto_interval_s")), 5);
    }

    #[gpui::test]
    fn typed_numbers_apply_on_enter_and_bad_input_shows_an_error(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.page_width"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update_in(&mut vcx, |v, window, cx| {
            v.activate("appearance.page_width", window, cx)
        });
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("900");
        assert_eq!(
            store(&mut vcx, |s| s.get_i64("appearance.page_width")),
            720,
            "während des Tippens bleibt der alte Wert"
        );
        vcx.simulate_keystrokes("enter");
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.page_width")), 900);
        view.update_in(&mut vcx, |v, window, cx| {
            v.activate("appearance.page_width", window, cx)
        });
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("breit");
        vcx.simulate_keystrokes("enter");
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.page_width")), 900);
        assert!(vcx.debug_bounds("error-appearance.page_width").is_some());
    }

    #[gpui::test]
    fn search_finds_setting_by_keyword_across_categories(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.simulate_input("Hover");
        vcx.run_until_parked();
        let keys: Vec<_> = view.read_with(&vcx, |v, _| v.visible().iter().map(|d| d.key).collect());
        assert!(keys.contains(&"menus.submenu_open_delay_ms"), "{keys:?}");
        assert!(vcx
            .debug_bounds("row-menus.submenu_open_delay_ms")
            .is_some());
        assert!(
            vcx.debug_bounds("row-appearance.theme").is_none(),
            "nur Treffer"
        );
        // Treffer aus mehreren Kategorien stehen zusammen.
        let cats: std::collections::HashSet<_> = view.read_with(&vcx, |v, _| {
            v.visible().iter().map(|d| d.category).collect()
        });
        assert!(!cats.is_empty());
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a backspace"));
        vcx.simulate_input("keine ahnung wonach");
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.visible().is_empty()));
    }

    #[gpui::test]
    fn values_the_app_only_remembers_do_not_count_as_changed(cx: &mut TestAppContext) {
        let _fx = fixture(
            cx,
            "[files]\nroot = \"/n\"\n[window]\nwidth = 900\nheight = 700\n[general]\npalette_used = true\n",
        );
        cx.update(|cx| {
            assert_eq!(settings(cx).get("files.root").as_str(), Some("/n"));
            assert!(changed_keys("Allgemein", cx).is_empty());
        });
    }

    #[gpui::test]
    fn open_settings_at_scrolls_to_and_highlights_row(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update_in(&mut vcx, |v, window, cx| {
            v.go_to("keymap.ToggleZen", window, cx)
        });
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(view.read_with(&vcx, |v, _| v.category()), "Tastenkürzel");
        assert_eq!(
            view.read_with(&vcx, |v, _| v.highlighted()),
            Some("keymap.ToggleZen")
        );
        let row = vcx.debug_bounds("row-keymap.ToggleZen").expect("Zeile");
        let list = vcx.debug_bounds("key-table").expect("Liste");
        assert!(
            row.top() >= list.top() && row.bottom() <= list.bottom(),
            "Zeile {row:?} liegt in der Liste {list:?}"
        );
        // Die Hervorhebung verschwindet nach kurzer Zeit.
        vcx.executor().advance_clock(Duration::from_secs(3));
        vcx.run_until_parked();
        assert_eq!(view.read_with(&vcx, |v, _| v.highlighted()), None);
    }

    #[gpui::test]
    fn recording_a_conflicting_shortcut_offers_swap_without_applying(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let _view = open(&fx, cx, Some("keymap.NewNote"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        click(&mut vcx, "keys-keymap.NewNote");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-k"));
        vcx.run_until_parked();
        assert_eq!(
            fx.palettes.get(),
            0,
            "während der Aufnahme löst Strg K nichts aus"
        );
        assert!(
            vcx.debug_bounds("swap-keymap.NewNote").is_some(),
            "Konflikt sofort sichtbar"
        );
        assert_eq!(
            store(&mut vcx, |s| s.source("keymap.NewNote")),
            Source::Default,
            "noch nichts angewendet"
        );
        // Abbrechen lässt alles beim Alten.
        click(&mut vcx, "swap-no-keymap.NewNote");
        assert!(vcx.debug_bounds("swap-keymap.NewNote").is_none());
        assert_eq!(
            store(&mut vcx, |s| s.source("keymap.NewNote")),
            Source::Default
        );
        // Tauschen: NewNote bekommt Strg K, die Palette Strg N.
        click(&mut vcx, "keys-keymap.NewNote");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-k"));
        click(&mut vcx, "swap-yes-keymap.NewNote");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap.NewNote").to_string()),
            "ctrl-k"
        );
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap.OpenPalette").to_string()),
            "ctrl-n"
        );
        // Ein freies Kürzel gilt sofort; Esc bricht eine Aufnahme ab, ohne den Dialog zu schließen.
        click(&mut vcx, "keys-keymap.NewTree");
        vcx.simulate_keystrokes("escape");
        assert_eq!(fx.stack.read_with(&vcx, |s, _| s.len()), 1, "Dialog bleibt");
        assert_eq!(
            store(&mut vcx, |s| s.source("keymap.NewTree")),
            Source::Default
        );
        click(&mut vcx, "keys-keymap.NewTree");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-alt-shift-9"));
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap.NewTree").to_string()),
            "ctrl-alt-shift-9"
        );
        assert!(vcx.debug_bounds("swap-keymap.NewTree").is_none());
    }

    #[gpui::test]
    fn shortcut_table_has_two_slots_per_action_and_resets_per_row_and_all(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("keymap2.NewNote"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        // Zweites Kürzel aufnehmen: gilt sofort, das erste bleibt.
        click(&mut vcx, "keys-keymap2.NewNote");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-alt-shift-8"));
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap2.NewNote").to_string()),
            "ctrl-alt-shift-8"
        );
        assert_eq!(
            store(&mut vcx, |s| s.source("keymap.NewNote")),
            Source::Default
        );
        let overrides = store(&mut vcx, keymap_overrides);
        assert_eq!(
            overrides.get("NewNote#2").map(String::as_str),
            Some("ctrl-alt-shift-8")
        );
        // Zeilen-Zurücksetzen holt beide Plätze zurück.
        goto(&view, &mut vcx, "keymap.NewNote");
        click(&mut vcx, "keys-keymap.NewNote");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-alt-shift-7"));
        click(&mut vcx, "reset-keymap.NewNote");
        for key in ["keymap.NewNote", "keymap2.NewNote"] {
            assert_eq!(store(&mut vcx, |s| s.source(key)), Source::Default, "{key}");
        }
        // Löschen: ein Standard-Zweitkürzel (F1) bleibt gelöst, bis zurückgesetzt.
        goto(&view, &mut vcx, "keymap2.OpenPalette");
        click(&mut vcx, "clear-keymap2.OpenPalette");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap2.OpenPalette").to_string()),
            ""
        );
        assert!(vcx.debug_bounds("clear-keymap2.OpenPalette").is_none());
        // „Alle Tastenkürzel zurücksetzen“ fragt erst nach.
        goto(&view, &mut vcx, "keymap.NewTree");
        click(&mut vcx, "keys-keymap.NewTree");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-alt-shift-6"));
        click(&mut vcx, "reset-keys");
        assert_ne!(
            store(&mut vcx, |s| s.source("keymap.NewTree")),
            Source::Default,
            "erst bestätigen"
        );
        click(&mut vcx, "confirm-yes");
        for key in ["keymap.NewTree", "keymap2.OpenPalette"] {
            assert_eq!(store(&mut vcx, |s| s.source(key)), Source::Default, "{key}");
        }
        let _ = view;
    }

    #[gpui::test]
    fn shortcut_table_filter_narrows_rows_and_a_second_slot_conflict_offers_swap(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("keymap.NewNote"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update(&mut vcx, |v, cx| {
            v.key_query = "papierkorb".into();
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("row-keymap.ShowTrash").is_some());
        assert!(vcx.debug_bounds("row-keymap.NewNote").is_none());
        view.update(&mut vcx, |v, cx| {
            v.key_query.clear();
            cx.notify();
        });
        vcx.run_until_parked();
        click(&mut vcx, "keys-keymap2.NewNote");
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-k"));
        assert!(vcx.debug_bounds("swap-keymap2.NewNote").is_some());
        click(&mut vcx, "swap-yes-keymap2.NewNote");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap2.NewNote").to_string()),
            "ctrl-k"
        );
        // Die Palette bekommt das bisherige zweite Kürzel von NewNote (leer).
        assert_eq!(
            store(&mut vcx, |s| s.get_str("keymap.OpenPalette").to_string()),
            ""
        );
    }

    #[gpui::test]
    fn export_import_roundtrip_shows_the_plan_first_and_never_takes_device_values(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(
            cx,
            "[appearance]\ntheme = \"dark\"\n[window]\nwidth = 900\n[keymap]\nNewNote = \"ctrl-j\"\n",
        );
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let file = fx.dir.path().join("export.toml");
        view.update(&mut vcx, |v, cx| v.export_to(&file, cx));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("ctrl-j") && text.contains("dark") && !text.contains("width"));
        // Import in dieselbe Datei: nichts zu ändern.
        view.update(&mut vcx, |v, cx| v.begin_import(&file, cx));
        assert_eq!(
            view.read_with(&vcx, |v, _| v.import.as_ref().map(|p| p.changes.len())),
            Some(0)
        );
        // Eine Datei mit Änderungen, Fremdem und Zugangsdaten.
        std::fs::write(
            &file,
            "[appearance]\nfont_size = 17\n[git]\ntoken = \"geheim\"\n[window]\nwidth = 400\n",
        )
        .unwrap();
        view.update(&mut vcx, |v, cx| v.begin_import(&file, cx));
        select(&view, &mut vcx, GENERAL);
        view.update(&mut vcx, |v, _| v.scroll_to_bottom());
        for _ in 0..3 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
        assert!(
            vcx.debug_bounds("import-plan").is_some(),
            "Plan vor dem Schreiben"
        );
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.font_size")), 15);
        click(&mut vcx, "import-yes");
        assert_eq!(store(&mut vcx, |s| s.get_i64("appearance.font_size")), 17);
        assert_eq!(store(&mut vcx, |s| s.get_i64("window.width")), 900);
        let on_disk = std::fs::read_to_string(fx.user_file()).unwrap();
        assert!(!on_disk.contains("geheim"), "{on_disk}");
        // Kaputte Datei: Hinweis, kein Plan.
        std::fs::write(&file, "= [[").unwrap();
        view.update(&mut vcx, |v, cx| v.begin_import(&file, cx));
        assert!(view.read_with(&vcx, |v, _| v.import.is_none() && v.note.is_some()));
    }

    fn select(view: &Entity<SettingsView>, vcx: &mut VisualTestContext, tab: &'static str) {
        view.update(vcx, |v, cx| v.select_category(tab, cx));
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn about_tab_shows_version_link_license_and_roadmap(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        select(&view, &mut vcx, ABOUT);
        for id in ["about", "about-github", "about-licenses"] {
            assert!(vcx.debug_bounds(id).is_some(), "{id}");
        }
        assert_eq!(GITHUB_URL, "https://github.com/Vinc0739/staged");
        let seen = Rc::new(Cell::new(0));
        let n = seen.clone();
        let _sub = vcx.update(|_, cx| {
            cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
                if matches!(ev, SettingsEvent::ShowLicenses) {
                    n.set(n.get() + 1);
                }
            })
        });
        click(&mut vcx, "about-licenses");
        assert_eq!(seen.get(), 1);
    }

    #[gpui::test]
    fn tabs_are_the_six_named_ones_and_search_spans_all_of_them(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let vcx = VisualTestContext::from_window(fx.window.into(), cx);
        assert_eq!(
            view.read_with(&vcx, |v, _| v.categories.clone()),
            [
                "Allgemein",
                "Aussehen",
                "Editor",
                "Git",
                "Tastenkürzel",
                "Über"
            ]
        );
        view.update(&mut { vcx }, |v, _| {
            v.query = "git".into();
            let hits: Vec<_> = v.visible().iter().map(|d| d.category).collect();
            assert!(
                hits.contains(&"Git") && hits.contains(&"Editor"),
                "{hits:?}"
            );
        });
    }

    #[gpui::test]
    fn enabling_repo_storage_shows_plan_before_writing(cx: &mut TestAppContext) {
        let fx = fixture(cx, "[appearance]\ntheme = \"dark\"\n");
        std::fs::write(fx.repo_file(), "[appearance]\ntheme = \"light\"\n").unwrap();
        let view = open(&fx, cx, Some("git.settings_in_repo"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let repo_before = std::fs::read_to_string(fx.repo_file()).unwrap();
        click(&mut vcx, "switch-git.settings_in_repo");
        assert!(vcx.debug_bounds("repo-plan").is_some(), "erst der Plan");
        assert!(!store(&mut vcx, |s| s.get_bool("git.settings_in_repo")));
        assert_eq!(
            std::fs::read_to_string(fx.repo_file()).unwrap(),
            repo_before
        );
        // Abbrechen schreibt nichts.
        click(&mut vcx, "plan-cancel");
        assert!(vcx.debug_bounds("repo-plan").is_none());
        assert!(!store(&mut vcx, |s| s.get_bool("git.settings_in_repo")));
        // Meine hochladen.
        click(&mut vcx, "switch-git.settings_in_repo");
        click(&mut vcx, "plan-upload");
        assert!(vcx.debug_bounds("repo-plan").is_none());
        assert!(store(&mut vcx, |s| s.get_bool("git.settings_in_repo")));
        assert!(std::fs::read_to_string(fx.repo_file())
            .unwrap()
            .contains("dark"));
        goto(&view, &mut vcx, "appearance.theme");
        assert!(
            vcx.debug_bounds("in-repo-appearance.theme").is_none(),
            "keine Textmarke „Im Repo“ mehr"
        );
        assert!(
            vcx.debug_bounds("origin-appearance.theme").is_none(),
            "keine Herkunftsmarke pro Zeile"
        );
        // Wieder aus: erst fragen.
        goto(&view, &mut vcx, "git.settings_in_repo");
        click(&mut vcx, "switch-git.settings_in_repo");
        assert!(vcx.debug_bounds("repo-disable").is_some());
        assert!(
            store(&mut vcx, |s| s.get_bool("git.settings_in_repo")),
            "noch an"
        );
        click(&mut vcx, "disable-keep");
        assert!(!store(&mut vcx, |s| s.get_bool("git.settings_in_repo")));
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.theme").to_string()),
            "dark"
        );
    }

    #[gpui::test]
    fn missing_font_shows_warning_and_text_stays_visible(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_ui"));
        install_fonts(
            &view,
            cx,
            &["Geist Mono", "Geist", "Geist Pixel", "Fira Code"],
        );
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        assert!(
            vcx.debug_bounds("warn-appearance.font_ui").is_none(),
            "die mitgelieferte Schrift ist da"
        );
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.font_ui",
                Value::String("Nicht Installiert XY".into()),
                cx,
            )
        });
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("warn-appearance.font_ui").is_some(),
            "Warnung"
        );
        let preview = vcx
            .debug_bounds("preview-appearance.font_ui")
            .expect("Vorschau");
        assert!(
            preview.size.width > px(100.) && preview.size.height > px(10.),
            "Text bleibt sichtbar"
        );
        click(&mut vcx, "use-default-appearance.font_ui");
        assert!(vcx.debug_bounds("warn-appearance.font_ui").is_none());
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.font_ui").to_string()),
            "Geist Mono"
        );
    }

    #[gpui::test]
    fn font_list_shows_standard_first_and_picks_by_click(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_editor"));
        install_fonts(&view, cx, &["Geist Mono", "Fira Code", "JetBrains Mono"]);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        click(&mut vcx, "fonts-appearance.font_editor");
        assert!(vcx
            .debug_bounds("font-list-appearance.font_editor")
            .is_some());
        let names = view.read_with(&vcx, |v, cx| v.font_names("appearance.font_editor", cx));
        assert_eq!(names[0], "Geist Mono", "Standard oben");
        assert!(names.len() > 1, "installierte Schriften folgen");
        view.update_in(&mut vcx, |v, window, cx| {
            v.pick_font("appearance.font_editor", 1, window, cx)
        });
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.font_editor")
                .to_string()),
            names[1]
        );
    }

    #[gpui::test]
    fn font_list_offers_geist_sans_and_pixel_styles_first_with_unchanged_defaults(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_ui"));
        let mut all: Vec<&str> = vec!["Arial", "Fira Code"];
        all.extend(crate::theme::BUNDLED_FAMILIES);
        install_fonts(&view, cx, &all);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        for key in [
            "appearance.font_ui",
            "appearance.font_editor",
            "appearance.font_display",
        ] {
            let names = view.read_with(&vcx, |v, cx| v.font_names(key, cx));
            for f in ["Geist", "Geist Pixel Square", "Geist Pixel Line"] {
                assert!(names.iter().any(|n| n == f), "{key}: {f} fehlt");
            }
            // Gelieferte vor Fremdschriften.
            let pos = |f: &str| names.iter().position(|n| n == f).unwrap();
            assert!(pos("Geist") < pos("Arial") && pos("JetBrains Mono") < pos("Arial"));
        }
        assert_eq!(
            store(&mut vcx, |s| (
                s.get_str("appearance.font_ui").to_string(),
                s.get_str("appearance.font_editor").to_string(),
                s.get_str("appearance.font_display").to_string(),
            )),
            ("Geist Mono".into(), "Geist Mono".into(), "Geist".into())
        );
    }

    #[gpui::test]
    fn font_list_filters_while_typing_picks_with_enter_and_says_no_match(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_editor"));
        install_fonts(
            &view,
            cx,
            &["Geist Mono", "Fira Code", "JetBrains Mono", "Arial"],
        );
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        click(&mut vcx, "fonts-appearance.font_editor");
        // Das Suchfeld oben hat den Fokus: Tippen filtert, Groß/Klein egal, fuzzy.
        vcx.simulate_input("fira");
        vcx.run_until_parked();
        let names = view.read_with(&vcx, |v, cx| v.font_names("appearance.font_editor", cx));
        assert_eq!(names, ["Fira Code"]);
        vcx.simulate_input("x");
        vcx.run_until_parked();
        assert!(vcx
            .debug_bounds("font-empty-appearance.font_editor")
            .is_some());
        vcx.simulate_keystrokes("backspace");
        // Eingabe wählt die erste Zeile.
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.font_editor")
                .to_string()),
            "Fira Code"
        );
        assert!(view.read_with(&vcx, |v, _| v.font_list.is_none()));
        // Fuzzy: „jbm“ findet JetBrains Mono; Esc schließt ohne zu wählen.
        click(&mut vcx, "fonts-appearance.font_editor");
        vcx.simulate_input("jbm");
        vcx.run_until_parked();
        let names = view.read_with(&vcx, |v, cx| v.font_names("appearance.font_editor", cx));
        assert_eq!(names.first().map(String::as_str), Some("JetBrains Mono"));
        vcx.simulate_keystrokes("escape");
        assert!(view.read_with(&vcx, |v, _| v.font_list.is_none()));
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.font_editor")
                .to_string()),
            "Fira Code"
        );
    }

    #[gpui::test]
    fn typing_in_the_closed_font_field_opens_the_list_prefiltered(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_editor"));
        install_fonts(&view, cx, &["Geist Mono", "Fira Code", "Arial"]);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update_in(&mut vcx, |v, window, cx| {
            let f = v.fields["appearance.font_editor"].read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        vcx.simulate_input("ari");
        vcx.run_until_parked();
        assert!(view.read_with(&vcx, |v, _| v.font_list.is_some()));
        let names = view.read_with(&vcx, |v, cx| v.font_names("appearance.font_editor", cx));
        assert_eq!(names, ["Arial"]);
    }

    #[gpui::test]
    fn font_list_height_adapts_to_the_match_count() {
        assert_eq!(font_list_height(2), 2. * FONT_ROW_H);
        assert_eq!(font_list_height(500), FONT_ROW_H * FONT_LIST_ROWS);
        assert_eq!(font_list_height(0), crate::ui::adaptive::EMPTY_H);
    }

    #[gpui::test]
    fn clicking_a_font_row_picks_that_row_not_the_highlighted_one(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.font_editor"));
        install_fonts(&view, cx, &["Geist Mono", "Fira Code", "JetBrains Mono"]);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        click(&mut vcx, "fonts-appearance.font_editor");
        let names = view.read_with(&vcx, |v, cx| v.font_names("appearance.font_editor", cx));
        // Tastatur: Hervorhebung auf Zeile 1.
        view.update_in(&mut vcx, |v, window, cx| {
            let h = v.focus_of("appearance.font_editor", cx);
            window.focus(&h, cx);
            assert!(v.step_font_list(1, window, cx));
        });
        vcx.run_until_parked();
        let selected = |vcx: &mut VisualTestContext| {
            view.read_with(vcx, |v, _| v.font_list.as_ref().map(|l| l.selected))
        };
        assert_eq!(selected(&mut vcx), Some(1));
        // Maus über Zeile 2 bewegt die Hervorhebung.
        let two = vcx.debug_bounds("font-row-2").expect("Zeile 2");
        vcx.simulate_mouse_move(two.center(), None, Modifiers::none());
        vcx.run_until_parked();
        assert_eq!(selected(&mut vcx), Some(2), "Hover bewegt die Hervorhebung");
        // Pfeil danach bewegt von dort weiter.
        view.update_in(&mut vcx, |v, window, cx| {
            v.step_font_list(-1, window, cx);
        });
        assert_eq!(selected(&mut vcx), Some(1));
        // Klick auf Zeile 2 wählt Zeile 2, nicht die hervorgehobene 1.
        click(&mut vcx, "font-row-2");
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.font_editor")
                .to_string()),
            names[2]
        );
        assert!(
            view.read_with(&vcx, |v, _| v.font_list.is_none()),
            "Liste schließt nach der Wahl"
        );
    }

    #[gpui::test]
    fn colour_rows_edit_by_swatch_and_hex_and_reset_one_or_all(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        select(&view, &mut vcx, "Aussehen");
        view.update(&mut vcx, |v, cx| v.select_color_theme(true, cx));
        vcx.run_until_parked();
        for group in crate::appearance::COLOR_GROUPS {
            let id: &'static str = Box::leak(format!("section-{group}").into_boxed_str());
            assert!(vcx.debug_bounds(id).is_some(), "{group}");
        }
        assert!(vcx.debug_bounds("section-Hintergrund und Muster").is_some());
        for t in crate::appearance::COLOR_TOKENS {
            let id: &'static str = Box::leak(format!("color-{}", t.key_dark).into_boxed_str());
            assert!(vcx.debug_bounds(id).is_some(), "{}", t.key_dark);
        }
        assert!(
            vcx.debug_bounds("reset-colors").is_none(),
            "ohne eigene Farben nichts zurückzusetzen"
        );
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.accent",
                Value::String("#ABCDEF".into()),
                cx,
            )
        });
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            "#abcdef"
        );
        // Live: das Theme der App folgt dem Dialog nur über den Arbeitsbereich, hier zählt der Speicher.
        goto(&view, &mut vcx, "appearance.colors.dark.accent");
        // Die Farbfläche öffnet den gemeinsamen Farbwähler; eine Voreinstellung
        // und „Übernehmen“ setzen den Wert.
        click(&mut vcx, "color-appearance.colors.dark.accent");
        assert!(vcx.debug_bounds("color-popover").is_some());
        click(&mut vcx, "settings-color-Voreinstellungen-0");
        assert!(vcx.debug_bounds("color-popover").is_none(), "schließt");
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            crate::ui::color_picker::PRESETS[0].1.to_lowercase()
        );
        let before = store(&mut vcx, |s| {
            s.get_str("appearance.colors.dark.accent").to_string()
        });
        // „Keine“ stellt die Farbe des Ursprungs wieder her.
        click(&mut vcx, "color-appearance.colors.dark.accent");
        click(&mut vcx, "color-none");
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            "#4493f8",
            "Farbe des Ursprungs"
        );
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.accent",
                Value::String(before.clone()),
                cx,
            )
        });
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.accent",
                Value::String("rot".into()),
                cx,
            )
        });
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("error-appearance.colors.dark.accent")
                .is_some(),
            "Fehler sichtbar"
        );
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            before
        );
        // Zurücksetzen je Farbe.
        click(&mut vcx, "reset-appearance.colors.dark.accent");
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            "#4493f8",
            "Farbe des Ursprungs"
        );
        // Zurücksetzen aller Farben, nicht der anderen Einstellungen.
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.bg_canvas",
                Value::String("#111111".into()),
                cx,
            );
            v.set_value(
                "appearance.colors.dark.danger",
                Value::String("#222222".into()),
                cx,
            );
            v.set_value("background.pattern", Value::String("grid".into()), cx);
        });
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("reset-colors").is_some());
        view.update(&mut vcx, |v, cx| v.reset_colors(cx));
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.bg_canvas")
                .to_string()),
            "#121212"
        );
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.danger")
                .to_string()),
            "#f85149"
        );
        assert_eq!(
            store(&mut vcx, |s| s.get_str("background.pattern").to_string()),
            "grid"
        );
    }

    #[gpui::test]
    fn colours_are_edited_per_theme_with_a_toggle_that_switches_the_app_at_once(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(cx, "[appearance]\ntheme = \"dark\"\n");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        select(&view, &mut vcx, "Aussehen");
        assert!(vcx.debug_bounds("colors-theme").is_some(), "Umschalter da");
        assert!(
            view.read_with(&vcx, |v, _| v.colors_dark()),
            "aktives Theme"
        );
        assert!(vcx.debug_bounds("theme-preview").is_none(), "aktiv: Live");
        assert!(vcx
            .debug_bounds("color-appearance.colors.dark.accent")
            .is_some());
        assert!(vcx
            .debug_bounds("color-appearance.colors.light.accent")
            .is_none());
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.accent",
                Value::String("#112233".into()),
                cx,
            );
            v.set_value(
                "appearance.colors.light.accent",
                Value::String("#445566".into()),
                cx,
            );
        });
        goto(&view, &mut vcx, "appearance.colors.dark.bg_canvas");
        click(&mut vcx, "colors-theme-1");
        vcx.run_until_parked();
        assert!(!view.read_with(&vcx, |v, _| v.colors_dark()));
        assert!(vcx
            .debug_bounds("color-appearance.colors.light.accent")
            .is_some());
        assert!(vcx
            .debug_bounds("color-appearance.colors.dark.accent")
            .is_none());
        assert!(
            vcx.debug_bounds("theme-preview").is_none(),
            "keine Vorschau"
        );
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.theme").to_string()),
            "light",
            "der Wechsel gilt sofort"
        );
        // Zurücksetzen gilt nur für das gewählte Theme.
        assert!(vcx.debug_bounds("reset-colors").is_some());
        view.update(&mut vcx, |v, cx| v.reset_colors(cx));
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.light.accent")
                .to_string()),
            "#0969da"
        );
        assert_eq!(
            store(&mut vcx, |s| s
                .get_str("appearance.colors.dark.accent")
                .to_string()),
            "#112233"
        );
        // Ein Sprung zu einer Farbe des anderen Themes schaltet um.
        view.update_in(&mut vcx, |v, window, cx| {
            v.go_to("appearance.colors.dark.danger", window, cx)
        });
        assert!(view.read_with(&vcx, |v, _| v.colors_dark()));
    }

    #[gpui::test]
    fn picking_a_theme_previews_it_and_only_enter_keeps_it(cx: &mut TestAppContext) {
        let fx = fixture(cx, "[appearance]\ntheme = \"light\"\n");
        let view = open(&fx, cx, Some("appearance.theme_dark"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let canvas = |vcx: &mut VisualTestContext| vcx.update(|_, cx| cx.theme().bg_canvas);
        let before = canvas(&mut vcx);
        click(&mut vcx, "select-appearance.theme_dark");
        assert!(vcx.debug_bounds("theme-picker").is_some());
        vcx.simulate_input("drac");
        vcx.run_until_parked();
        let dracula = crate::theme::hsla_of([0x28, 0x2a, 0x36, 255]);
        assert_eq!(canvas(&mut vcx), dracula, "Vorschau in der ganzen App");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.theme_dark").to_string()),
            "",
            "noch nichts gespeichert"
        );
        vcx.simulate_keystrokes("escape");
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("theme-picker").is_none());
        assert_eq!(canvas(&mut vcx), before, "Esc stellt zurück");

        click(&mut vcx, "select-appearance.theme_dark");
        vcx.simulate_input("drac");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        store(&mut vcx, |s| {
            assert_eq!(s.get_str("appearance.theme_dark"), "Dracula");
            assert_eq!(s.get_str("appearance.theme"), "light", "der Modus bleibt");
            assert!(crate::theme::color_overrides(s, true)
                .contains(&("bg_canvas".into(), "#282a36".into())));
        });
        // Zurücksetzen der Zeile führt zum Standard.
        click(&mut vcx, "reset-appearance.theme_dark");
        store(&mut vcx, |s| {
            assert!(crate::theme::color_overrides(s, true).is_empty())
        });
        let _ = view;
    }

    #[gpui::test]
    fn reopening_the_theme_picker_while_it_fades_out_keeps_no_preview(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("appearance.theme_dark"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        vcx.update(|_, cx| crate::ui::motion::Motion::animated().install(cx));
        let before = vcx.update(|_, cx| cx.theme().bg_canvas);
        let pick = |vcx: &mut VisualTestContext| {
            view.update_in(vcx, |v, window, cx| v.open_theme_picker(true, window, cx));
            vcx.run_until_parked();
        };
        pick(&mut vcx);
        vcx.simulate_input("drac");
        assert_ne!(vcx.update(|_, cx| cx.theme().bg_canvas), before);
        vcx.simulate_keystrokes("escape");
        pick(&mut vcx);
        fx.stack.read_with(&vcx, |s, _| {
            assert_eq!(
                (s.len(), s.closing_len()),
                (2, 1),
                "die alte blendet noch aus"
            )
        });
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.simulate_keystrokes("escape");
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert_eq!(fx.stack.read_with(&vcx, |s, _| s.len()), 1);
        assert_eq!(vcx.update(|_, cx| cx.theme().bg_canvas), before);
    }

    #[gpui::test]
    fn changing_a_colour_of_a_builtin_theme_makes_a_custom_copy(cx: &mut TestAppContext) {
        let fx = fixture(cx, "[appearance]\ntheme_dark = \"Dracula\"\n");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let accent = "appearance.colors.dark.accent";
        view.update(&mut vcx, |v, cx| {
            v.set_value(accent, Value::String("#112233".into()), cx)
        });
        let own = store(&mut vcx, |s| {
            assert_eq!(s.get_str("appearance.theme_dark"), "Dracula (angepasst)");
            assert_eq!(s.get_str("appearance.colors.dark.bg_canvas"), "#282a36");
            themes::custom(s)
        });
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].base.as_deref(), Some("Dracula"));
        // Weitere Änderungen landen im selben Theme, Zurücksetzen kennt den Ursprung.
        view.update(&mut vcx, |v, cx| {
            v.set_value(
                "appearance.colors.dark.danger",
                Value::String("#445566".into()),
                cx,
            );
            assert_eq!(v.changed_colors(true, cx).len(), 2);
            v.reset_key(accent, cx);
            assert_eq!(
                v.changed_colors(true, cx),
                ["appearance.colors.dark.danger"]
            );
        });
        store(&mut vcx, |s| {
            assert_eq!(s.get_str(accent), "#bd93f9");
            assert_eq!(themes::custom(s).len(), 1);
        });
    }

    #[gpui::test]
    fn an_import_recolours_the_chosen_theme_and_its_origin_follows_the_folder(
        cx: &mut TestAppContext,
    ) {
        let fx = fixture(cx, "[appearance]\ntheme_dark = \"Nord\"\n");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update(&mut vcx, |v, cx| v.copy_theme(true, "Meins".into(), cx));
        let file = fx.dir.path().join("import.toml");
        std::fs::write(
            &file,
            "[appearance]\ntheme_dark = \"Meins\"\n[appearance.colors.dark]\naccent = \"#112233\"\n",
        )
        .unwrap();
        view.update(&mut vcx, |v, cx| {
            v.begin_import(&file, cx);
            v.apply_import(cx);
        });
        let own = store(&mut vcx, |s| {
            assert_eq!(s.get_str("appearance.theme_dark"), "Meins");
            themes::custom(s)
        });
        assert_eq!(own.len(), 1);
        assert!(own[0].colors.contains(&("accent".into(), "#112233".into())));
        // Im Repo liegt ein gleichnamiges Theme mit anderem Ursprung.
        let text = themes::to_toml(&ThemeData {
            base: Some("Dracula".into()),
            ..own[0].clone()
        });
        let dir = fx.repo_file().with_file_name("themes");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("theme-meins.toml"), text).unwrap();
        let base = |vcx: &mut VisualTestContext| {
            view.update(vcx, |v, cx| v.current_theme(true, cx).0.base)
        };
        assert_eq!(base(&mut vcx).as_deref(), Some("Nord"));
        vcx.update(|_, cx| {
            cx.update_global::<AppSettings, _>(|s, _| {
                s.0.set("git.settings_in_repo", Value::Boolean(true))
                    .unwrap()
            })
        });
        assert_eq!(base(&mut vcx).as_deref(), Some("Dracula"));
    }

    #[test]
    fn an_empty_pattern_colour_shows_the_muted_text_colour() {
        let t = crate::theme::Theme::dark();
        let key = "background.pattern_color";
        assert_eq!(swatch(key, "", &t), t.fg_muted);
        let red = crate::theme::hsla_of([255, 0, 0, 255]);
        assert_eq!(swatch(key, "#ff0000", &t), red);
    }

    #[gpui::test]
    fn custom_themes_are_named_renamed_copied_imported_and_deleted(cx: &mut TestAppContext) {
        let fx = fixture(cx, "[appearance]\ntheme_dark = \"Nord\"\n");
        let view = open(&fx, cx, Some("appearance.theme_dark"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let names = |vcx: &mut VisualTestContext| -> Vec<String> {
            store(vcx, |s| {
                themes::custom(s).into_iter().map(|t| t.name).collect()
            })
        };
        let chosen = |vcx: &mut VisualTestContext| {
            store(vcx, |s| s.get_str("appearance.theme_dark").to_string())
        };
        // Über das Menü: „Neues Theme …“ schlägt einen freien Namen vor.
        click(&mut vcx, "menu-appearance.theme_dark");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(names(&mut vcx), ["Nord 2"]);
        assert_eq!(chosen(&mut vcx), "Nord 2");
        view.update_in(&mut vcx, |v, window, cx| {
            v.theme_action(ThemeAction::Rename, true, window, cx)
        });
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a"));
        vcx.simulate_input("nord 2");
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(names(&mut vcx), ["nord 2"], "nur Großschreibung geändert");
        view.update(&mut vcx, |v, cx| v.rename_theme(true, "Fjord".into(), cx));
        assert_eq!(names(&mut vcx), ["Fjord"]);
        view.update_in(&mut vcx, |v, window, cx| {
            v.theme_action(ThemeAction::Duplicate, true, window, cx)
        });
        assert_eq!(names(&mut vcx), ["Fjord", "Fjord (Kopie)"]);
        // Import: eigenes Theme mit freiem Namen, im Modus der Datei; der andere bleibt.
        let file = fx.dir.path().join("x.toml");
        std::fs::write(
            &file,
            "name = \"Fjord\"\nmode = \"light\"\n[colors]\naccent = \"#123456\"\n",
        )
        .unwrap();
        view.update(&mut vcx, |v, cx| v.import_theme_file(&file, true, cx));
        store(&mut vcx, |s| {
            assert_eq!(s.get_str("appearance.theme_light"), "Fjord 2");
            assert_eq!(s.get_str("appearance.colors.light.accent"), "#123456");
        });
        assert_eq!(chosen(&mut vcx), "Fjord (Kopie)");
        view.update(&mut vcx, |v, cx| v.delete_theme(true, cx));
        assert_eq!(chosen(&mut vcx), themes::STANDARD);
        assert_eq!(names(&mut vcx), ["Fjord", "Fjord 2"]);
    }

    #[gpui::test]
    fn dragging_a_slider_previews_in_memory_and_writes_once_on_release(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        select(&view, &mut vcx, "Aussehen");
        let events = Rc::new(std::cell::RefCell::new((0usize, 0usize)));
        let seen = events.clone();
        let _sub = vcx.update(|_, cx| {
            cx.subscribe(&view, move |_, ev: &SettingsEvent, _| match ev {
                SettingsEvent::Changed { .. } => seen.borrow_mut().0 += 1,
                SettingsEvent::Preview { .. } => seen.borrow_mut().1 += 1,
                _ => {}
            })
        });
        let before = std::fs::read_to_string(fx.user_file()).unwrap_or_default();
        for v in 1..=40 {
            view.update(&mut vcx, |v_, cx| {
                v_.preview_slider("background.opacity", v, cx)
            });
        }
        // Gleicher Wert nochmal: keine weitere Meldung.
        view.update(&mut vcx, |v_, cx| {
            v_.preview_slider("background.opacity", 40, cx)
        });
        assert_eq!(*events.borrow(), (0, 40), "Ziehen schreibt nichts");
        assert_eq!(
            std::fs::read_to_string(fx.user_file()).unwrap_or_default(),
            before
        );
        assert_eq!(store(&mut vcx, |s| s.get_i64("background.opacity")), 30);
        view.update(&mut vcx, |v_, cx| v_.commit_slider(cx));
        assert_eq!(events.borrow().0, 1, "genau ein Schreibvorgang");
        assert_eq!(store(&mut vcx, |s| s.get_i64("background.opacity")), 40);
        // Ohne Loslassen speichert die Verzögerung, ebenfalls einmal.
        view.update(&mut vcx, |v_, cx| {
            v_.preview_slider("background.opacity", 55, cx)
        });
        vcx.executor().advance_clock(SLIDER_COMMIT_DELAY * 2);
        vcx.run_until_parked();
        assert_eq!(events.borrow().0, 2);
        assert_eq!(store(&mut vcx, |s| s.get_i64("background.opacity")), 55);
    }

    #[gpui::test]
    fn background_controls_slider_and_image_import(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        select(&view, &mut vcx, "Aussehen");
        for id in [
            "slider-background.opacity",
            "slider-background.pattern_opacity",
            "pick-background-image",
            "row-background.pattern",
            "row-background.pattern_spacing",
            "row-background.pattern_color",
        ] {
            assert!(vcx.debug_bounds(id).is_some(), "{id}");
        }
        assert!(vcx.debug_bounds("remove-background-image").is_none());
        // Ein Klick auf die Mitte der Spur setzt etwa 50.
        goto(&view, &mut vcx, "background.opacity");
        let b = vcx.debug_bounds("slider-background.opacity").unwrap();
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        let v = store(&mut vcx, |s| s.get_i64("background.opacity"));
        assert!((45..=55).contains(&v), "{v}");
        // Bild: ungültig bleibt draußen und zeigt den Grund.
        let bad = fx.dir.path().join("x.gif");
        std::fs::write(&bad, b"GIF89a").unwrap();
        view.update(&mut vcx, |v, cx| v.import_image(bad, cx));
        vcx.run_until_parked();
        assert_eq!(
            store(&mut vcx, |s| s.get_str("background.image").to_string()),
            ""
        );
        assert!(vcx.debug_bounds("error-background.image").is_some());
        // Gültig: kopiert in den App-Ordner, Pfad gemerkt, „Entfernen“ räumt auf.
        let good = fx.dir.path().join("bild.png");
        std::fs::write(&good, [0x89, b'P', b'N', b'G', 1, 2, 3]).unwrap();
        view.update(&mut vcx, |v, cx| v.import_image(good, cx));
        vcx.executor().run_until_parked();
        for _ in 0..50 {
            vcx.run_until_parked();
            if !store(&mut vcx, |s| s.get_str("background.image").to_string()).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let path = store(&mut vcx, |s| s.get_str("background.image").to_string());
        assert!(
            path.ends_with("backgrounds/background.png")
                || path.ends_with("backgrounds\\background.png"),
            "{path}"
        );
        assert!(std::path::Path::new(&path).exists());
        vcx.run_until_parked();
        click(&mut vcx, "remove-background-image");
        assert_eq!(
            store(&mut vcx, |s| s.get_str("background.image").to_string()),
            ""
        );
        assert!(!std::path::Path::new(&path).exists());
    }

    #[gpui::test]
    fn shortcut_table_is_virtual_with_a_header_and_caches_its_rows(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, Some("keymap.NewNote"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        for _ in 0..3 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
        let head = vcx.debug_bounds("key-table-head").expect("Kopfzeile");
        let row = vcx.debug_bounds("row-keymap.NewNote").expect("Zeile");
        assert_eq!(row.size.width, head.size.width, "Spalten wie der Kopf");
        assert_eq!(row.size.height, px(KEY_ROW_H), "feste Zeilenhöhe");
        // Spalten stehen links bündig untereinander.
        let c1 = vcx.debug_bounds("keys-keymap.NewNote").expect("Primär");
        let c2 = vcx.debug_bounds("keys-keymap.NewTree").expect("Primär 2");
        assert_eq!(c1.left(), c2.left());
        // Auch in einem schmalen Fenster steht da, was die Zeile tut.
        let wide = vcx.debug_bounds("key-table-head").unwrap().size.width;
        let tall = vcx.update(|window, _| window.viewport_size().height);
        vcx.simulate_resize(size(px(700.), tall));
        vcx.run_until_parked();
        let head = vcx.debug_bounds("key-table-head").unwrap();
        assert!(head.size.width < wide);
        let label = vcx.debug_bounds("keylabel-keymap.NewNote").unwrap();
        assert!(label.size.width >= px(KEY_LABEL_MIN_W), "{label:?}");
        let cell = vcx.debug_bounds("keys-keymap.NewNote").unwrap();
        assert!(cell.left() >= label.right() && cell.size.width > px(40.));
        // Ein Bild später rechnet nichts neu: gleicher Stand, gleiche Zeilen.
        let stamp = view.read_with(&vcx, |v, _| v.table_stamp);
        let rows = view.read_with(&vcx, |v, _| v.key_rows.clone());
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(view.read_with(&vcx, |v, _| v.table_stamp), stamp);
        assert_eq!(view.read_with(&vcx, |v, _| v.key_rows.clone()), rows);
        // Eine Änderung baut neu und markiert die Zeile (samt Konflikt).
        view.update(&mut vcx, |v, cx| {
            v.set_value("keymap.NewTree", Value::String("ctrl-n".into()), cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_ne!(view.read_with(&vcx, |v, _| v.table_stamp), stamp);
        let (changed, conflicts) = view.read_with(&vcx, |v, _| {
            let find = |id: &str| v.key_rows.iter().find(|r| r.action.id == id).cloned();
            (
                find("NewTree").unwrap().changed,
                find("NewNote").unwrap().conflict,
            )
        });
        assert!(changed && conflicts);
        assert!(vcx.debug_bounds("conflict-keymap.NewNote").is_some());
    }

    #[gpui::test]
    fn every_registry_entry_has_a_control_row(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        let mut seen = 0;
        for category in browse::categories() {
            view.update(&mut vcx, |v, cx| v.select_category(category, cx));
            vcx.run_until_parked();
            for def in browse::defs_in(category) {
                if let Some(dark) = crate::appearance::color_key_theme(def.key) {
                    view.update(&mut vcx, |v, cx| v.select_color_theme(dark, cx));
                    vcx.run_until_parked();
                }
                let id: &'static str = Box::leak(format!("row-{}", def.key).into_boxed_str());
                assert!(
                    vcx.debug_bounds(id).is_some(),
                    "{} fehlt in „{category}“",
                    def.key
                );
                seen += 1;
            }
        }
        let shortcuts = REGISTRY
            .iter()
            .filter(|d| d.key.starts_with("keymap"))
            .count();
        assert_eq!(seen + shortcuts, REGISTRY.len());
        // Die Tabelle kennt eine Zeile je Aktion (ohne interne Menütasten), baut
        // aber nur die sichtbaren.
        view.update(&mut vcx, |v, cx| v.select_category(KEYS_TAB, cx));
        for _ in 0..3 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
        let wanted = crate::action_table::ACTIONS
            .iter()
            .filter(|a| !a.id.starts_with("menu::"))
            .count();
        assert_eq!(view.read_with(&vcx, |v, _| v.key_rows.len()), wanted);
        let drawn = crate::action_table::ACTIONS
            .iter()
            .filter(|a| !a.id.starts_with("menu::"))
            .filter(|a| {
                let id: &'static str = Box::leak(format!("row-keymap.{}", a.id).into_boxed_str());
                vcx.debug_bounds(id).is_some()
            })
            .count();
        assert!(
            drawn > 0 && drawn < wanted / 2,
            "{drawn} von {wanted} gebaut; Tabelle {:?}, Liste {:?}",
            vcx.debug_bounds("key-table"),
            vcx.debug_bounds("settings-list")
        );
        // Der Reiter „Allgemein“ zeigt Datei, Neuladen und Zurücksetzen.
        view.update(&mut vcx, |v, cx| v.select_category(GENERAL, cx));
        vcx.run_until_parked();
        for id in ["reveal-file", "reload-file", "reset-all", "settings-path"] {
            assert!(vcx.debug_bounds(id).is_some(), "{id}");
        }
    }

    #[gpui::test]
    fn advanced_page_resets_everything_after_confirmation_and_reloads(cx: &mut TestAppContext) {
        let fx = fixture(
            cx,
            "[editor]\nwrap = false\n[appearance]\ntheme = \"dark\"\n",
        );
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        view.update(&mut vcx, |v, cx| v.select_category(GENERAL, cx));
        vcx.run_until_parked();
        view.update(&mut vcx, |v, _| v.scroll_to_bottom());
        for _ in 0..3 {
            vcx.update(|window, _| window.refresh());
            vcx.run_until_parked();
        }
        click(&mut vcx, "reset-all");
        assert!(
            store(&mut vcx, |s| !s.get_bool("editor.wrap")),
            "erst bestätigen"
        );
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        click(&mut vcx, "confirm-yes");
        assert!(store(&mut vcx, |s| s.get_bool("editor.wrap")));
        assert_eq!(
            store(&mut vcx, |s| s.get_str("appearance.theme").to_string()),
            "system"
        );
        // „Datei neu laden“ meldet dem Arbeitsbereich ein Neuladen.
        let reloads = Rc::new(Cell::new(0));
        let r = reloads.clone();
        let _sub = vcx.update(|_, cx| {
            cx.subscribe(&view, move |_, ev: &SettingsEvent, _| {
                if matches!(ev, SettingsEvent::Reload) {
                    r.set(r.get() + 1);
                }
            })
        });
        click(&mut vcx, "reload-file");
        assert_eq!(reloads.get(), 1);
    }

    #[gpui::test]
    fn invalid_file_banner_names_the_line_and_offers_to_open(cx: &mut TestAppContext) {
        let fx = fixture(cx, "[appearance\ntheme = 1\n");
        let _view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        assert!(vcx.debug_bounds("settings-banner").is_some());
        assert!(vcx.debug_bounds("banner-open-0").is_some());
        std::fs::write(fx.user_file(), "[appearance]\ntheme = \"dark\"\n").unwrap();
        vcx.update(|_, cx| {
            cx.update_global::<AppSettings, _>(|s, _| {
                s.0.reload();
            })
        });
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("settings-banner").is_none(),
            "Banner geht mit dem Fehler"
        );
    }

    #[gpui::test]
    fn keyboard_moves_between_rows_and_escape_and_ctrl_k_keep_working(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        // Tippen im Suchfeld, auch Zeichen, die AltGr erzeugt.
        vcx.simulate_input("@€ wrap");
        assert_eq!(
            view.read_with(&vcx, |v, cx| v.search.read(cx).text().to_string()),
            "@€ wrap"
        );
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-a backspace"));
        // Pfeil runter geht zur ersten Zeile, Eingabe löst sie aus, Pfeil rauf zurück.
        let first = view.read_with(&vcx, |v, _| v.visible()[0].key);
        vcx.simulate_keystrokes("down");
        let in_first = vcx
            .update(|window, cx| view.update(cx, |v, cx| v.focus_of(first, cx).is_focused(window)));
        assert!(in_first, "erste Zeile hat den Fokus");
        vcx.simulate_keystrokes("up");
        let in_search = vcx.update(|window, cx| {
            view.read(cx)
                .search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        });
        assert!(in_search);
        // Strg K erreicht die Palette, auch mit offenem Dialog.
        vcx.simulate_keystrokes(&crate::test_keys::keys("ctrl-k"));
        assert_eq!(fx.palettes.get(), 1);
        // Pfeile ändern eine Zeile mit Schalter ohne Maus.
        goto(&view, &mut vcx, "editor.cursor_blink");
        vcx.simulate_keystrokes("space");
        assert!(!store(&mut vcx, |s| s.get_bool("editor.cursor_blink")));
        vcx.simulate_keystrokes("left");
        assert!(store(&mut vcx, |s| s.get_bool("editor.cursor_blink")));
        // Esc schließt den Dialog.
        vcx.simulate_keystrokes("escape");
        assert_eq!(fx.stack.read_with(&vcx, |s, _| s.len()), 0);
    }

    #[gpui::test]
    fn reopening_restores_last_category(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let view = open(&fx, cx, None);
        let cat = view.update(cx, |v, cx| {
            let c = *v.categories.last().unwrap();
            v.select_category(c, cx);
            c
        });
        fx.window
            .update(cx, |_, window, cx| {
                fx.stack.update(cx, |s, cx| s.pop(window, cx))
            })
            .unwrap();
        drop(view);
        cx.run_until_parked();
        let again = open(&fx, cx, None);
        assert_eq!(again.read_with(cx, |v, _| v.category()), cat);
    }

    #[gpui::test]
    fn deferred_settings_are_marked_clearly(cx: &mut TestAppContext) {
        let fx = fixture(cx, "");
        let _view = open(&fx, cx, Some("editor.spellcheck"));
        let mut vcx = VisualTestContext::from_window(fx.window.into(), cx);
        assert!(vcx.debug_bounds("deferred-editor.spellcheck").is_some());
        assert!(vcx.debug_bounds("deferred-editor.wrap").is_none());
    }

    #[test]
    fn dialog_sources_have_no_shadows_or_round_corners() {
        // Der Dialog selbst liegt im Overlay (shadow-popover); eigene Schatten gibt es nicht.
        let src = include_str!("settings.rs");
        let body = src.split("#[cfg(test)]\nmod tests").next().unwrap();
        for needle in [
            concat!("shadow", "("),
            concat!("box_", "shadow"),
            concat!("rounded", "_"),
        ] {
            assert!(!body.contains(needle), "{needle}");
        }
    }
}
