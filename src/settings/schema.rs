//! Einstellungs-Schema: Definitionen, Register und Validierung.

use std::sync::LazyLock;

use toml::Value;

use crate::action_table::{ACTIONS, KEYMAP2_KEYS, KEYMAP_KEYS};
use crate::keyspec::is_valid_keys;
use crate::settings::store::SetError;

/// Art eines Werts samt Wertebereich.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// Paare aus (gespeichertem Wert, Anzeigename).
    Choice(&'static [(&'static str, &'static str)]),
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    Font,
    /// Farbe als `#rrggbb` oder `#rrggbbaa`; leer = Standard des Themes.
    Color,
    Text,
    Path,
    /// Tastenkürzel für die benannte Action.
    Keybinding(&'static str),
}

/// Ob ein Schlüssel in die Repo-Datei wandern darf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Syncable,
    DeviceOnly,
}

#[derive(Clone, Debug)]
pub struct SettingDef {
    pub key: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: Kind,
    pub default: Value,
    pub scope: Scope,
    pub keywords: &'static [&'static str],
}

/// Sucht die Definition zu einem Schlüssel.
pub fn find(key: &str) -> Option<&'static SettingDef> {
    REGISTRY.iter().find(|d| d.key == key)
}

/// Prüft einen Wert gegen die Definition. Liefert den normalisierten Wert und
/// ob er dafür in den erlaubten Bereich geklemmt werden musste.
pub fn validate(def: &SettingDef, value: &Value) -> Result<(Value, bool), SetError> {
    let wrong_type = |expected: &'static str| SetError::WrongType {
        key: def.key.to_string(),
        expected,
    };
    match def.kind {
        Kind::Bool => match value {
            Value::Boolean(_) => Ok((value.clone(), false)),
            _ => Err(wrong_type("Wahrheitswert")),
        },
        Kind::Choice(options) => match value {
            // Alter Wert aus 0.1.x: gilt in seiner Schicht weiter als „In der Nähe“.
            Value::String(s) if def.key == "editor.toolbar_mode" && s == "blocks" => {
                Ok((Value::String("near".into()), false))
            }
            Value::String(s) if options.iter().any(|(v, _)| v == s) => Ok((value.clone(), false)),
            Value::String(s) => Err(SetError::InvalidChoice {
                key: def.key.to_string(),
                value: s.clone(),
            }),
            _ => Err(wrong_type("Auswahl")),
        },
        Kind::Int { min, max } => match value {
            Value::Integer(i) => {
                let c = (*i).clamp(min, max);
                Ok((Value::Integer(c), c != *i))
            }
            _ => Err(wrong_type("ganze Zahl")),
        },
        Kind::Float { min, max } => {
            let f = match value {
                Value::Float(f) => *f,
                Value::Integer(i) => *i as f64,
                _ => return Err(wrong_type("Zahl")),
            };
            if f.is_nan() {
                return Err(wrong_type("Zahl"));
            }
            let c = f.clamp(min, max);
            Ok((Value::Float(c), c != f))
        }
        Kind::Font => match value {
            Value::String(s) if !s.trim().is_empty() => Ok((value.clone(), false)),
            _ => Err(wrong_type("Schriftname")),
        },
        Kind::Keybinding(_) => match value {
            // Leer löst das Kürzel; alles andere muss GPUI und die Keymap verstehen.
            Value::String(s) if s.trim().is_empty() || is_valid_keys(s) => {
                Ok((value.clone(), false))
            }
            Value::String(s) => Err(SetError::InvalidKeys {
                key: def.key.to_string(),
                value: s.clone(),
            }),
            _ => Err(wrong_type("Text")),
        },
        Kind::Color => match value {
            Value::String(s) if s.trim().is_empty() => Ok((Value::String(String::new()), false)),
            Value::String(s) => match crate::appearance::normalize_color(s) {
                Some(c) => Ok((Value::String(c), false)),
                None => Err(SetError::InvalidColor {
                    key: def.key.to_string(),
                    value: s.clone(),
                }),
            },
            _ => Err(wrong_type("Farbe")),
        },
        Kind::Text | Kind::Path => match value {
            Value::String(_) => Ok((value.clone(), false)),
            _ => Err(wrong_type("Text")),
        },
    }
}

const THEME: &[(&str, &str)] = &[("system", "System"), ("light", "Hell"), ("dark", "Dunkel")];
const PATTERN: &[(&str, &str)] = crate::appearance::PATTERN_CHOICES;
const MOTION: &[(&str, &str)] = &[("system", "System"), ("on", "An"), ("off", "Aus")];
const CURSOR_STYLE: &[(&str, &str)] = &[
    ("bar", "Strich"),
    ("block", "Block"),
    ("underline", "Unterstrich"),
];
const LINK_CLICK: &[(&str, &str)] = &[("click", "Klick"), ("ctrl_click", "Strg+Klick")];
const TOOLBAR_MODE: &[(&str, &str)] = &[
    ("near", "In der Nähe"),
    ("always", "Immer"),
    ("never", "Nie"),
];
const TOOLBAR_DOCK: &[(&str, &str)] = &[
    ("left", "Links"),
    ("right", "Rechts"),
    ("top", "Oben"),
    ("bottom", "Unten"),
];
const SEPARATOR: &[(&str, &str)] = &[(";", "Semikolon (;)"), (",", "Komma (,)")];
const MENU_SIZE: &[(&str, &str)] = &[("small", "Klein"), ("normal", "Normal"), ("large", "Groß")];
const TREE_SORT: &[(&str, &str)] = &[
    ("name", "Name"),
    ("modified", "Geändert"),
    ("manual", "Manuell"),
];
const DELETE_MODE: &[(&str, &str)] = &[("internal", "Intern"), ("system", "System")];
const GIT_MODE: &[(&str, &str)] = &[("auto", "Automatisch"), ("manual", "Manuell")];
const GIT_TRIGGER: &[(&str, &str)] = &[
    ("interval", "Intervall"),
    ("on_save", "Nach jedem Speichern"),
    ("on_close", "Beim Schließen"),
];
const INLINE_DIFF: &[(&str, &str)] = &[("off", "Aus"), ("hover", "Bei Hover"), ("always", "Immer")];
const GUTTER: &[(&str, &str)] = &[("off", "Aus"), ("subtle", "Dezent"), ("strong", "Deutlich")];
const LINE_NUMBERS: &[(&str, &str)] = &[
    ("absolute", "Ganze Zeilennummer"),
    ("relative", "Abstand zur aktuellen Zeile"),
];
const GIT_CONFLICT: &[(&str, &str)] = &[
    ("keep_both", "Beide behalten"),
    ("mine", "Meine"),
    ("repo", "Repo-Version"),
    ("ask", "Nachfragen"),
];
const GIT_PROVIDER: &[(&str, &str)] = &[
    ("", "Nicht verbunden"),
    ("github", "GitHub"),
    ("gitlab", "GitLab (kommt später)"),
];
const VISIBILITY: &[(&str, &str)] = &[("private", "Privat"), ("public", "Öffentlich")];

fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

#[allow(clippy::too_many_arguments)]
fn def(
    key: &'static str,
    category: &'static str,
    label: &'static str,
    help: &'static str,
    kind: Kind,
    default: Value,
    scope: Scope,
    keywords: &'static [&'static str],
) -> SettingDef {
    SettingDef {
        key,
        category,
        label,
        help,
        kind,
        default,
        scope,
        keywords,
    }
}

/// Die vollständige Liste aller Einstellungen. Geheimnisse (Tokens,
/// Passwörter) gehören nicht hierher, sie liegen im Schlüsselbund.
pub static REGISTRY: LazyLock<Vec<SettingDef>> = LazyLock::new(build_registry);

#[rustfmt::skip]
fn build_registry() -> Vec<SettingDef> {
    use Kind::*;
    use Scope::{DeviceOnly, Syncable};
    const DAR: &str = "Aussehen";
    const EDI: &str = "Editor";
    const MEN: &str = "Allgemein";
    const TAS: &str = "Tastenkürzel";
    const BAU: &str = "Allgemein";
    const GIT: &str = "Git";
    const FEN: &str = "Allgemein";
    let font = |key, label, help, default| {
        def(key, DAR, label, help, Font, s(default), Syncable, &["schrift", "font", "schriftart"])
    };
    let mut defs = vec![
        // Darstellung
        def("appearance.theme", DAR, "Modus", "Hell, dunkel oder dem System folgen.", Choice(THEME), s("system"), Syncable, &["theme", "farbschema", "hell", "dunkel", "dark", "light", "farben"]),
        def("appearance.theme_dark", DAR, "Dunkles Theme", "Gilt, wenn die App dunkel ist.", Text, s(""), Syncable, &["theme", "farbschema", "farben", "dunkel", "dark", "dracula", "nord", "catppuccin", "vorlage"]),
        def("appearance.theme_light", DAR, "Helles Theme", "Gilt, wenn die App hell ist.", Text, s(""), Syncable, &["theme", "farbschema", "farben", "hell", "light", "solarized", "catppuccin", "vorlage"]),
        font("appearance.font_ui", "Schrift der Oberfläche", "Schrift für Menüs, Leisten und Dialoge.", "Geist Mono"),
        font("appearance.font_editor", "Schrift im Editor", "Schrift für den Notiztext.", "Geist Mono"),
        font("appearance.font_display", "Schrift für Überschriften", "Schrift für große Titel.", "Geist"),
        font("appearance.font_mono", "Festbreitenschrift", "Schrift für Code und Tabellen.", "Geist Mono"),
        def("appearance.font_size", DAR, "Schriftgröße", "Grundgröße des Textes in Punkt.", Int { min: 12, max: 18 }, Value::Integer(15), Syncable, &["größe", "size", "zoom"]),
        def("appearance.line_spacing", DAR, "Zeilenabstand", "Abstand zwischen den Zeilen als Vielfaches der Schriftgröße.", Float { min: 1.0, max: 2.4 }, Value::Float(1.6), Syncable, &["zeilenhöhe", "line height", "abstand"]),
        def("appearance.full_width", DAR, "Volle Breite", "Der Text füllt die ganze Fläche bis zu den Rändern, statt in der festen Seitenbreite zu stehen.", Bool, Value::Boolean(false), Syncable, &["breite", "voll", "ränder", "fläche", "seitenbreite", "width", "full"]),
        def("appearance.page_width", DAR, "Seitenbreite", "Maximale Breite des Textes in Pixeln.", Int { min: 480, max: 1200 }, Value::Integer(720), Syncable, &["breite", "width", "spalte"]),
        def("appearance.sidebar_width", DAR, "Breite der Seitenleiste", "Breite des Notizbaums in Pixeln.", Int { min: 200, max: 480 }, Value::Integer(272), Syncable, &["sidebar", "seitenleiste", "baum"]),
        def("appearance.show_outline", DAR, "Gliederung zeigen", "Die Überschriften der Notiz als Abschnitt unter dem Notizbaum.", Bool, Value::Boolean(false), Syncable, &["gliederung", "outline", "überschriften"]),
        def("appearance.editor_zoom", DAR, "Zoom im Editor", "Größe von Text und Überschriften der Notiz in Prozent.", Int { min: 50, max: 250 }, Value::Integer(100), Syncable, &["zoom", "größe", "editor", "schrift"]),
        def("appearance.ui_zoom", DAR, "Zoom der Oberfläche", "Größe von Menüs, Leisten und Dialogen in Prozent.", Int { min: 70, max: 150 }, Value::Integer(100), Syncable, &["zoom", "größe", "oberfläche", "menü"]),
        def("appearance.reduce_motion", DAR, "Weniger Bewegung", "Animationen verringern oder dem System folgen.", Choice(MOTION), s("system"), Syncable, &["animation", "motion", "barrierefreiheit"]),
        // Hintergrund
        def("background.image", DAR, "Hintergrundbild", "Eigenes Bild (PNG, JPG oder WebP, höchstens 8 MB). Staged kopiert es in den App-Ordner; die Datei bleibt auf diesem Gerät.", Path, s(""), DeviceOnly, &["bild", "hintergrund", "image", "background", "foto"]),
        def("background.opacity", DAR, "Deckkraft des Bildes", "0 zeigt das Bild gar nicht, 100 voll. Der Text bleibt immer lesbar darüber.", Int { min: 0, max: 100 }, Value::Integer(30), Syncable, &["deckkraft", "transparenz", "opacity", "bild", "hintergrund"]),
        def("background.pattern", DAR, "Muster", "Muster hinter dem Text; einzelne Seiten können im Kopf der Datei mit background: ein eigenes wählen.", Choice(PATTERN), s("none"), Syncable, &["muster", "punkte", "raster", "linien", "kreuze", "hintergrund", "pattern"]),
        def("background.pattern_spacing", DAR, "Abstand des Musters", "Abstand der Punkte, Linien und Kreuze in Pixeln.", Int { min: 8, max: 64 }, Value::Integer(24), Syncable, &["abstand", "muster", "raster", "spacing"]),
        def("background.pattern_color", DAR, "Farbe des Musters", "Hex-Farbe, z. B. #8b949e. Leer nimmt die Farbe des gedämpften Textes.", Color, s(""), Syncable, &["farbe", "muster", "hintergrund", "color"]),
        def("background.pattern_opacity", DAR, "Deckkraft des Musters", "0 bis 100 Prozent.", Int { min: 0, max: 100 }, Value::Integer(18), Syncable, &["deckkraft", "muster", "transparenz", "opacity"]),
        // Editor
        def("editor.autosave_ms", EDI, "Automatisch speichern nach", "Pause nach dem Tippen in Millisekunden, bevor gespeichert wird.", Int { min: 200, max: 5000 }, Value::Integer(800), Syncable, &["autosave", "speichern"]),
        def("editor.wrap", EDI, "Zeilenumbruch", "Lange Zeilen am Rand umbrechen.", Bool, Value::Boolean(true), Syncable, &["umbruch", "wrap"]),
        def("editor.cursor_blink", EDI, "Blinkender Cursor", "Der Textcursor blinkt, solange nichts markiert ist.", Bool, Value::Boolean(true), Syncable, &["cursor", "blinken", "caret"]),
        def("editor.adapt_text_colors", EDI, "Textfarben dem Theme anpassen", "Farben aus „Textfarbe“ und „Texthintergrund“ werden im dunklen Theme heller und im hellen dunkler dargestellt, damit sie lesbar bleiben. Aus: genau so, wie sie in der Notiz stehen. Die Notiz selbst ändert sich nie.", Bool, Value::Boolean(false), Syncable, &["farbe", "textfarbe", "hintergrund", "theme", "dunkel", "hell", "lesbar", "anpassen"]),
        def("editor.selection_toolbar", EDI, "Formatleiste bei Auswahl", "Markierter Text zeigt eine schwebende Leiste für Fett, Kursiv, Code und Link.", Bool, Value::Boolean(true), Syncable, &["leiste", "toolbar", "auswahl", "format", "markieren"]),
        def("editor.toolbar_mode", EDI, "Werkzeugleiste", "Leiste mit Format, Einfügen und den Werkzeugen des Blocks unter dem Cursor (Tabelle, Code, Formel). „Immer“ hält sie am Rand und nimmt dem Editor Platz. „In der Nähe“ blendet sie ein, wenn die Maus an die Kante kommt. „Nie“ blendet sie aus.", Choice(TOOLBAR_MODE), s("near"), Syncable, &["leiste", "toolbar", "immer", "nähe", "nie", "block", "tabelle", "code", "formel"]),
        def("editor.sticky_title", EDI, "Seitentitel fixieren", "Der Titel der Seite bleibt beim Scrollen oben stehen. Aus: er steht am Anfang der Seite und scrollt mit.", Bool, Value::Boolean(false), Syncable, &["titel", "kopf", "fixieren", "sticky", "scrollen", "header"]),
        def("editor.toolbar_dock", EDI, "Platz der Werkzeugleiste", "Kante, an der die Leiste sitzt: links, rechts, oben oder unten.", Choice(TOOLBAR_DOCK), s("left"), Syncable, &["leiste", "toolbar", "links", "rechts", "oben", "unten", "andocken"]),
        def("editor.cursor_style", EDI, "Cursor-Form", "Strich, Block oder Unterstrich.", Choice(CURSOR_STYLE), s("bar"), Syncable, &["cursor", "block", "strich", "unterstrich", "caret"]),
        def("editor.link_click", EDI, "Links öffnen mit", "Strg+Klick (auf dem Mac Cmd+Klick) folgt einem Link immer. Mit „Klick“ öffnet in der Render-Ansicht schon ein einfacher Klick den Link.", Choice(LINK_CLICK), s("click"), Syncable, &["link", "klick", "verweis", "öffnen", "wiki"]),
        def("editor.line_numbers", EDI, "Zeilennummern zählen", "Wie die Zeilennummern in Code- und Formelblöcken zählen. „Ganze Zeilennummer“ zählt 1, 2, 3 …. „Abstand zur aktuellen Zeile“ zeigt bei jeder anderen Zeile, wie weit sie von der Cursor-Zeile entfernt ist; die Cursor-Zeile zeigt ihre ganze Nummer. Ein- und ausgeschaltet werden die Nummern je Block.", Choice(LINE_NUMBERS), s("absolute"), Syncable, &["zeilennummern", "zeilen", "nummern", "relativ", "absolut", "abstand", "code", "formel"]),
        def("editor.tab_width", EDI, "Tabulatorbreite", "Anzahl der Leerzeichen pro Einrückung.", Int { min: 2, max: 8 }, Value::Integer(4), Syncable, &["tab", "einrückung", "indent"]),
        def("editor.git_gutter", EDI, "Änderungsmarken am Rand", "Zeigt links neben dem Text, welche Zeilen sich gegenüber dem letzten Commit geändert haben. Dezent ist schmal und blass, Deutlich kräftiger.", Choice(GUTTER), s("subtle"), Syncable, &["git", "gutter", "änderung", "markierung", "rand", "zeilen", "diff"]),
        def("editor.inline_diff", EDI, "Inline-Diff", "Zeigt den alten Text geänderter Zeilen direkt über ihnen (rot) und färbt neue Zeilen grün. „Bei Hover“ zeigt nur die Änderung, über der der Zeiger im Randstreifen steht. Der alte Text ist nicht wählbar und gehört nicht zur Notiz.", Choice(INLINE_DIFF), s("off"), Syncable, &["git", "diff", "inline", "alt", "original", "änderung", "zeilen", "vergleich"]),
        def("editor.git_gutter_deleted", EDI, "Gelöschte Zeilen markieren", "Ein kleines Dreieck zwischen den Zeilen zeigt, wo Zeilen entfernt wurden.", Bool, Value::Boolean(true), Syncable, &["git", "gutter", "gelöscht", "dreieck", "entfernt"]),
        def("editor.table_refs", EDI, "Tabellen beschriften", "Zeigt A, B, C über den Spalten und 1, 2, 3 vor den Zeilen, so wie Formeln die Zellen nennen (B2).", Bool, Value::Boolean(false), Syncable, &["tabelle", "zellen", "a1", "spalte", "formel"]),
        def("editor.list_continue", EDI, "Listen fortsetzen", "Beim Zeilenumbruch in einer Liste den nächsten Punkt anlegen.", Bool, Value::Boolean(true), Syncable, &["liste", "list", "aufzählung"]),
        def("editor.spellcheck", EDI, "Rechtschreibprüfung", "Fehlerhafte Wörter markieren.", Bool, Value::Boolean(true), Syncable, &["rechtschreibung", "spell", "korrektur"]),
        def("editor.decimal_comma", EDI, "Dezimalkomma", "In Tabellen das Komma als Dezimaltrenner lesen.", Bool, Value::Boolean(true), Syncable, &["komma", "dezimal", "zahlen", "tabelle"]),
        def("editor.formula_separator", EDI, "Trenner in Formeln", "Zeichen, das Argumente in Tabellenformeln trennt.", Choice(SEPARATOR), s(";"), Syncable, &["formel", "formula", "semikolon"]),
        // Menüs und Navigation
        def("menus.close_on_leave", MEN, "Beim Verlassen schließen", "Menü schließen, sobald die Maus es verlässt.", Bool, Value::Boolean(false), Syncable, &["menü", "maus", "schließen", "hover"]),
        def("menus.leave_grace_ms", MEN, "Gnadenfrist beim Verlassen", "Wartezeit in Millisekunden, bevor ein verlassenes Menü schließt.", Int { min: 0, max: 1500 }, Value::Integer(300), Syncable, &["verzögerung", "delay", "menü", "hover"]),
        def("menus.submenu_open_delay_ms", MEN, "Verzögerung für Untermenüs", "Wartezeit in Millisekunden, bevor ein Untermenü aufklappt.", Int { min: 0, max: 600 }, Value::Integer(120), Syncable, &["untermenü", "submenu", "verzögerung", "hover", "mausbewegung"]),
        def("menus.safe_triangle", MEN, "Sicherer Weg zum Untermenü", "Untermenü offen halten, wenn die Maus diagonal darauf zufährt.", Bool, Value::Boolean(true), Syncable, &["dreieck", "triangle", "untermenü"]),
        def("menus.show_shortcuts", MEN, "Kürzel in Menüs zeigen", "Tastenkürzel neben den Einträgen anzeigen.", Bool, Value::Boolean(true), Syncable, &["kürzel", "shortcut", "tastenkürzel"]),
        def("menus.type_ahead", MEN, "Direkt tippen zum Springen", "Tippen springt zum passenden Menüeintrag.", Bool, Value::Boolean(true), Syncable, &["tippen", "suche", "type ahead"]),
        def("menus.size", MEN, "Menügröße", "Größe der Einträge in Menüs.", Choice(MENU_SIZE), s("normal"), Syncable, &["größe", "size", "menü"]),
        // Tastatur
        def("keys.chord_timeout_ms", TAS, "Zeitfenster für Tastenfolgen", "Wartezeit in Millisekunden zwischen den Teilen einer Tastenfolge.", Int { min: 300, max: 3000 }, Value::Integer(1000), Syncable, &["chord", "folge", "timeout"]),
        def("keys.vim_motions", TAS, "Vim-Bewegungen", "Bewegen mit h, j, k, l im Editor.", Bool, Value::Boolean(false), Syncable, &["vim", "bewegung", "motions"]),
        // Baum und Dateien
        def("tree.sort", BAU, "Sortierung", "Reihenfolge der Einträge im Baum.", Choice(TREE_SORT), s("name"), Syncable, &["sortieren", "sort", "reihenfolge"]),
        def("tree.show_counts", BAU, "Anzahl anzeigen", "Zahl der enthaltenen Notizen bei Ordnern zeigen.", Bool, Value::Boolean(false), Syncable, &["zähler", "count", "anzahl"]),
        def("files.root", BAU, "Notizordner", "Ordner auf diesem Gerät, in dem die Notizen liegen.", Path, s(""), DeviceOnly, &["ordner", "pfad", "path", "root", "verzeichnis"]),
        def("files.delete_mode", BAU, "Löschen", "Intern: gelöschte Einträge liegen im Papierkorb von Staged im Notizordner (unter .staged/trash), gleich auf allen Systemen. System: der Papierkorb des Betriebssystems.", Choice(DELETE_MODE), s("internal"), DeviceOnly, &["papierkorb", "trash", "löschen", "delete"]),
        def("files.trash_retention_days", BAU, "Papierkorb behalten", "Tage, nach denen Einträge im internen Papierkorb endgültig gelöscht werden. 0 behält sie für immer.", Int { min: 0, max: 3650 }, Value::Integer(30), DeviceOnly, &["papierkorb", "trash", "aufbewahren", "tage", "leeren"]),
        def("notes.update_links_on_rename", BAU, "Links beim Umbenennen nachführen", "Wird eine Notiz oder ein Ordner umbenannt oder verschoben, passt Staged die Links in anderen Notizen an. Gelöschte Notizen lassen Links ins Leere zeigen.", Bool, Value::Boolean(true), Syncable, &["link", "umbenennen", "verschieben", "wiki", "verweis"]),
        def("tree.confirm_delete", BAU, "Vor dem Löschen nachfragen", "Löschen von Notizen bestätigen lassen.", Bool, Value::Boolean(true), Syncable, &["löschen", "delete", "bestätigen"]),
        // Git und Sichern
        def("git.mode", GIT, "Sicherungsmodus", "Änderungen automatisch oder von Hand sichern.", Choice(GIT_MODE), s("auto"), Syncable, &["git", "sync", "sichern", "automatisch"]),
        def("git.auto_interval_s", GIT, "Intervall", "Sekunden zwischen automatischen Sicherungen (5 bis 3600); gilt beim Auslöser „Intervall“.", Int { min: 5, max: 3600 }, Value::Integer(30), Syncable, &["intervall", "interval", "sekunden", "git"]),
        def("git.auto_trigger", GIT, "Auslöser der automatischen Sicherung", "Wann Staged im Modus „Automatisch“ sichert: im Intervall, nach jedem Speichern oder erst beim Schließen einer Notiz und der App.", Choice(GIT_TRIGGER), s("interval"), Syncable, &["auslöser", "trigger", "schließen", "speichern", "intervall", "commit", "git"]),
        def("git.conflict", GIT, "Bei Konflikten", "Wie Änderungen zusammengeführt werden, die sich widersprechen.", Choice(GIT_CONFLICT), s("keep_both"), Syncable, &["konflikt", "conflict", "merge"]),
        def("git.provider", GIT, "Anbieter", "Dienst, bei dem das Repository liegt.", Choice(GIT_PROVIDER), s(""), DeviceOnly, &["github", "gitlab", "provider", "git"]),
        def("git.repo_name", GIT, "Repository-Name", "Name des Repositorys beim Anbieter.", Text, s(""), DeviceOnly, &["repo", "repository", "git"]),
        def("git.remote_visibility", GIT, "Sichtbarkeit", "Ob das Repository privat oder öffentlich angelegt wird.", Choice(VISIBILITY), s("private"), DeviceOnly, &["privat", "öffentlich", "private", "public"]),
        def("git.branch", GIT, "Branch", "Der Branch, auf dem Staged sichert und abgleicht. Wechseln, anlegen und löschen geht im Menü Git unter Branch; ein hier geänderter Name wechselt den Branch, falls es ihn gibt.", Text, s(""), DeviceOnly, &["branch", "zweig", "version", "git", "wechseln"]),
        def("git.tree_status", GIT, "Git-Zustand im Notizbaum", "Färbt Notizen und Ordner im Baum nach ihrem Git-Zustand und zeigt M, A, D oder U dahinter. Ordner zeigen nur einen Punkt.", Bool, Value::Boolean(true), Syncable, &["baum", "git", "status", "farbe", "markierung", "punkt", "tree"]),
        def("git.settings_in_repo", GIT, "Einstellungen im Repo ablegen", "Einstellungen zusammen mit den Notizen im Repository sichern.", Bool, Value::Boolean(false), DeviceOnly, &["einstellungen", "repo", "sync", "teilen"]),
        def("git.github_app_slug", MEN, "GitHub-App (Kurzname)", "Kurzname der GitHub App, über die Staged auf deine Repos zugreift (Teil der Adresse github.com/apps/<Kurzname>). Nur ändern, wenn du eine eigene App betreibst; Standard: staged-notes. Die Umgebungsvariable STAGED_GITHUB_APP_SLUG hat Vorrang.", Text, s(""), DeviceOnly, &["github", "app", "slug", "installation", "installieren"]),
        def("updates.check", MEN, "Nach Updates suchen", "Einmal am Tag bei GitHub nachsehen, ob es eine neue Version gibt, und darauf hinweisen. Es wird nichts heruntergeladen oder installiert.", Bool, Value::Boolean(true), DeviceOnly, &["update", "aktualisieren", "version", "release", "neu"]),
        // Fenster
        def("general.show_start_view", FEN, "Startansicht zeigen", "Zeigt ohne offene Notiz eine Startansicht mit Schnellzugriff, zuletzt geöffneten Notizen und dem Git-Stand.", Bool, Value::Boolean(true), Syncable, &["start", "willkommen", "welcome", "leer", "übersicht"]),
        def("general.first_steps_hidden", FEN, "Erste Schritte ausblenden", "Blendet die Karte „Erste Schritte“ auf der Startseite aus. Sie erscheint wieder über „Erste Schritte anzeigen“ im Hilfemenü.", Bool, Value::Boolean(false), DeviceOnly, &["erste", "schritte", "einführung", "willkommen", "onboarding", "karte"]),
        def("general.palette_used", FEN, "Befehlspalette schon geöffnet", "Merkt, dass die Befehlspalette einmal geöffnet war; hakt den Schritt in „Erste Schritte“ ab.", Bool, Value::Boolean(false), DeviceOnly, &["palette", "erste", "schritte"]),
        def("notes.show_root_readme", FEN, "README im Wurzelordner anzeigen", "README im Wurzelordner anzeigen", Bool, Value::Boolean(false), Syncable, &["readme", "wurzel", "root", "versteckt", "baum"]),
        def("general.alt_opens_menu", FEN, "Alt öffnet die Menüleiste", "Alt-Taste öffnet die Menüleiste", Bool, Value::Boolean(false), Syncable, &["alt", "menü", "menüleiste", "menu", "altgr"]),
        def("window.width", FEN, "Fensterbreite", "Zuletzt gemerkte Breite des Fensters.", Int { min: 320, max: 16384 }, Value::Integer(1280), DeviceOnly, &["fenster", "window", "breite"]),
        def("window.height", FEN, "Fensterhöhe", "Zuletzt gemerkte Höhe des Fensters.", Int { min: 240, max: 16384 }, Value::Integer(800), DeviceOnly, &["fenster", "window", "höhe"]),
        def("window.maximized", FEN, "Fenster maximiert", "Ob das Fenster maximiert startet.", Bool, Value::Boolean(false), DeviceOnly, &["maximiert", "maximized", "vollbild"]),
    ];
    // Jede Farbe des Themes einzeln; leer lässt den Standard.
    // Pro Theme (Dunkel und Hell) getrennt.
    defs.extend(crate::appearance::COLOR_TOKENS.iter().flat_map(|t| {
        [t.key_dark, t.key_light].map(|key| {
            def(key, DAR, t.label, "Hex-Farbe, z. B. #1f2328. Eine Änderung an einem mitgelieferten Theme legt ein eigenes an.", Color, s(""), Syncable, &["farbe", "color", "theme", "hex", "farben", "aussehen", "akzent", "accent"])
        })
    }));
    // Pro Action ein Tastenkürzel; Schlüssel und Namen sind statisch (action_table).
    defs.extend(ACTIONS.iter().zip(KEYMAP_KEYS).map(|(a, key)| {
        def(key, TAS, a.label, "Tastenkürzel für diese Aktion; leer lässt sie ohne Kürzel.", Keybinding(a.id), s(a.default_keys.first().copied().unwrap_or("")), Syncable, a.keywords)
    }));
    // Zweites Kürzel pro Action (`keymap2.<id>`).
    defs.extend(ACTIONS.iter().zip(KEYMAP2_KEYS).map(|(a, key)| {
        def(key, TAS, a.label, "Zweites Tastenkürzel für diese Aktion; leer lässt den Platz frei.", Keybinding(a.id), s(a.default_keys.get(1).copied().unwrap_or("")), Syncable, a.keywords)
    }));
    defs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_a_keybinding_entry_per_action() {
        for a in ACTIONS {
            let key = format!("keymap.{}", a.id);
            let d = find(&key).unwrap_or_else(|| panic!("fehlt: {key}"));
            assert_eq!(d.kind, Kind::Keybinding(a.id));
            assert_eq!(d.category, "Tastenkürzel");
            assert_eq!(d.label, a.label);
            assert_eq!(d.scope, Scope::Syncable);
            assert_eq!(d.default, s(a.default_keys.first().copied().unwrap_or("")));
        }
    }

    #[test]
    fn keybinding_values_are_validated_with_the_keymap_parser() {
        let def = find("keymap.NewNote").unwrap();
        assert!(validate(def, &s("ctrl-shift-n")).is_ok());
        assert!(validate(def, &s("ctrl-k ctrl-s")).is_ok(), "Tastenfolge");
        assert!(validate(def, &s("")).is_ok(), "leer löst das Kürzel");
        for bad in ["ctrl-", "strg-n", "ctrl-shift-", "ctrl-nope"] {
            assert_eq!(
                validate(def, &s(bad)),
                Err(SetError::InvalidKeys {
                    key: "keymap.NewNote".into(),
                    value: bad.into()
                }),
                "{bad}"
            );
        }
        assert!(validate(def, &Value::Integer(3)).is_err());
    }

    #[test]
    fn colour_settings_normalize_and_reject_garbage() {
        let def = find("appearance.colors.dark.accent").unwrap();
        assert_eq!(def.kind, Kind::Color);
        assert_eq!(def.default, s(""));
        assert_eq!(validate(def, &s("#ABC")).unwrap().0, s("#aabbcc"));
        assert_eq!(validate(def, &s("")).unwrap().0, s(""));
        assert_eq!(validate(def, &s("  ")).unwrap().0, s(""));
        assert!(matches!(
            validate(def, &s("rot")),
            Err(SetError::InvalidColor { .. })
        ));
        assert!(validate(def, &Value::Integer(1)).is_err());
        assert_eq!(
            crate::appearance::COLOR_TOKENS
                .iter()
                .filter(|t| find(t.key_dark).is_some() && find(t.key_light).is_some())
                .count(),
            crate::appearance::COLOR_TOKENS.len()
        );
        assert!(
            find("appearance.accent").is_none(),
            "alter Akzent-Schlüssel entfernt"
        );
    }

    #[test]
    fn background_settings_have_sane_ranges() {
        for key in ["background.opacity", "background.pattern_opacity"] {
            assert_eq!(find(key).unwrap().kind, Kind::Int { min: 0, max: 100 });
        }
        assert_eq!(
            find("background.pattern_spacing").unwrap().kind,
            Kind::Int { min: 8, max: 64 }
        );
        assert_eq!(find("background.image").unwrap().scope, Scope::DeviceOnly);
        assert_eq!(find("background.pattern").unwrap().default, s("none"));
    }

    #[test]
    fn registry_keys_stay_unique() {
        let mut keys: Vec<_> = REGISTRY.iter().map(|d| d.key).collect();
        keys.sort_unstable();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }
}
