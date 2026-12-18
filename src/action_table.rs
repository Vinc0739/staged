//! Reine Aktionstabelle ohne GPUI: Metadaten (Beschriftung, Kategorie,
//! Standardkürzel, Kontext) für Palette, Hotkey-Übersicht, Keymap und das
//! Einstellungsschema. Die GPUI-Action-Typen stehen in `actions.rs`.

/// Metadaten einer Action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionInfo {
    /// Stabiler Name, zugleich Schlüssel in `keymap.<id>`.
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    /// Standardkürzel (ein Eintrag oder leer), z. B. `ctrl-k`. `ctrl` steht
    /// für die Haupttaste der Plattform (auf dem Mac Cmd).
    pub default_keys: &'static [&'static str],
    /// GPUI-Tastenkontext, in dem das Kürzel gilt; `None` gilt überall.
    pub context: Option<&'static str>,
    /// Ob die Action in der Befehlspalette erscheint.
    pub in_palette: bool,
    pub keywords: &'static [&'static str],
}

/// Erzeugt `ACTIONS` und `KEYMAP_KEYS` aus einer Tabelle.
macro_rules! action_table {
    ($( ($id:literal, $label:literal, $cat:expr, $keys:expr, $ctx:expr, $pal:literal, $kw:expr) ),* $(,)?) => {
        /// Alle Actions der App.
        pub static ACTIONS: &[ActionInfo] = &[
            $( ActionInfo {
                id: $id,
                label: $label,
                category: $cat,
                default_keys: $keys,
                context: $ctx,
                in_palette: $pal,
                keywords: $kw,
            } ),*
        ];

        /// Einstellungsschlüssel `keymap.<id>`, parallel zu `ACTIONS`
        /// (statisch, damit `Kind::Keybinding` ohne Leck auskommt).
        pub static KEYMAP_KEYS: &[&str] = &[ $( concat!("keymap.", $id) ),* ];

        /// Einstellungsschlüssel `keymap2.<id>` für das zweite Kürzel.
        pub static KEYMAP2_KEYS: &[&str] = &[ $( concat!("keymap2.", $id) ),* ];
    };
}

const NAV: &str = "Navigation";
const TABS: &str = "Tabs";
const NOTE: &str = "Notizen";
const VIEW: &str = "Ansicht";
const DOC: &str = "Dokument";
const GIT: &str = "Sichern";
const MENU: &str = "Menü";
const EDIT: &str = "Bearbeiten";
const INSERT: &str = "Einfügen";

/// Tasten je Betriebssystem (`ctrl` heißt auf dem Mac Cmd).
macro_rules! per_os {
    ($mac:expr, $other:expr) => {
        if cfg!(target_os = "macos") {
            $mac
        } else {
            $other
        }
    };
}

action_table! {
    ("OpenPalette", "Befehlspalette öffnen", NAV, &["ctrl-k", "f1", "ctrl-shift-p"], None, true, &["befehle", "palette", "suche"]),
    ("ShowLicenses", "Über Staged: Lizenzen", NAV, &["ctrl-alt-l"], None, true, &["über", "lizenz", "lizenzen", "phosphor", "schrift", "licenses"]),
    ("ShowHotkeys", "Tastenkürzel anzeigen", NAV, &["ctrl-/"], None, true, &["hotkeys", "kürzel", "hilfe"]),
    ("OpenSettings", "Einstellungen öffnen", NAV, &["ctrl-,"], None, true, &["optionen", "konfiguration", "settings"]),
    ("ShowFirstSteps", "Erste Schritte anzeigen", NAV, &["ctrl-alt-u"], None, true, &["erste", "schritte", "einführung", "willkommen", "anleitung", "hilfe", "onboarding"]),
    ("OpenStart", "Startseite öffnen", NAV, &["ctrl-alt-home"], None, true, &["start", "startseite", "willkommen", "home", "übersicht", "logo"]),
    ("QuickOpen", "Notiz schnell öffnen", NAV, &["ctrl-p"], None, true, &["suchen", "springen", "datei"]),
    ("NewNote", "Neue Notiz", NOTE, &["ctrl-n"], None, true, &["anlegen", "erstellen", "note"]),
    ("NewTree", "Neuer Ordner", NOTE, &["ctrl-shift-n"], None, true, &["anlegen", "ordner", "tree"]),
    ("ToggleSidebar", "Seitenleiste ein- oder ausblenden", VIEW, &["ctrl-shift-b"], None, true, &["baum", "sidebar", "seitenleiste"]),
    ("SplitRight", "Seite rechts teilen", VIEW, &["ctrl-\\"], None, true, &["split", "teilen", "nebeneinander"]),
    ("SplitDown", "Seite unten teilen", VIEW, &["ctrl-shift-\\"], None, true, &["split", "teilen", "untereinander"]),
    ("FocusNextPane", "Nächste Seite fokussieren", VIEW, &["ctrl-2"], None, true, &["fokus", "pane", "wechseln"]),
    ("ClosePane", "Seite schließen", VIEW, &["ctrl-alt-w"], None, true, &["schließen", "pane", "close"]),
    ("ImportDocument", "Dokument importieren", NOTE, &["ctrl-shift-i"], None, true, &["pdf", "powerpoint", "import", "öffnen"]),
    ("CopyPageText", "Text der Seite kopieren", DOC, &[], Some("Document"), true, &["kopieren", "pdf", "text"]),
    ("CopyAllText", "Gesamten Text kopieren", DOC, &[], Some("Document"), true, &["kopieren", "pdf", "alles"]),
    ("ZoomIn", "Vergrößern", DOC, &["ctrl-="], Some("Document"), true, &["zoom", "größer"]),
    ("ZoomOut", "Verkleinern", DOC, &["ctrl--"], Some("Document"), true, &["zoom", "kleiner"]),
    ("FitWidth", "Auf Breite einpassen", DOC, &[], Some("Document"), true, &["zoom", "breite", "einpassen"]),
    ("FocusSidebar", "Seitenleiste fokussieren", NAV, &["ctrl-0"], None, true, &["fokus", "baum", "sidebar"]),
    ("FocusEditor", "Editor fokussieren", NAV, &["ctrl-1"], None, true, &["fokus", "text", "schreiben"]),
    ("FocusNextRegion", "Nächsten Bereich fokussieren", NAV, &["f6"], None, true, &["fokus", "bereich", "wechseln", "f6"]),
    ("FocusPrevRegion", "Vorherigen Bereich fokussieren", NAV, &["shift-f6"], None, true, &["fokus", "bereich", "zurück", "f6"]),
    ("FocusMenuBar", "Menüleiste fokussieren", NAV, &["f10"], None, true, &["menü", "menüleiste", "titelleiste", "alt", "f10"]),
    ("ShowContextMenu", "Kontextmenü öffnen", NAV, &["shift-f10"], None, true, &["menü", "rechtsklick", "kontext"]),
    ("GoBack", "Zurück", NAV, per_os!(&["ctrl-["], &["alt-left"]), None, true, &["verlauf", "zurück", "back"]),
    ("GoForward", "Vor", NAV, per_os!(&["ctrl-]"], &["alt-right"]), None, true, &["verlauf", "vor", "forward"]),
    ("SyncNow", "Jetzt abgleichen", GIT, &["ctrl-shift-s"], None, true, &["git", "sync", "speichern", "hochladen"]),
    ("ConnectGit", "Mit GitHub oder GitLab verbinden…", GIT, &[], None, true, &["git", "anmelden", "login", "repo", "repository", "github", "gitlab", "token"]),
    ("DisconnectGit", "Repo trennen (Dateien bleiben)", GIT, &[], None, true, &["git", "trennen", "remote", "repo", "disconnect"]),
    ("ManageGitFolder", "Notizen-Ordner verwalten…", GIT, &[], None, true, &["ordner", "repo", "remote", "verwalten", "wechseln", "explorer", "übersicht", "konto"]),
    ("GitLogout", "Von Git abmelden", GIT, &[], None, true, &["git", "abmelden", "logout", "token", "konto"]),
    ("GitSwitchAccount", "Git-Konto wechseln…", GIT, &[], None, true, &["git", "konto", "account", "wechseln", "anmelden"]),
    ("GitSwitchRepo", "Repo wechseln…", GIT, &[], None, true, &["repo", "wechseln", "ordner", "zuletzt"]),
    ("GitManageRepoOnGitHub", "Repo auf GitHub verwalten", GIT, &[], None, true, &["repo", "github", "einstellungen", "löschen", "browser"]),
    ("GitManagePermissions", "Berechtigungen auf GitHub verwalten", GIT, &[], None, true, &["github", "app", "berechtigungen", "installation", "repos", "freigeben"]),
    ("GitPull", "Pull: Änderungen aus dem Repo holen", GIT, &[], None, true, &["git", "pull", "fetch", "abrufen", "holen"]),
    ("GitPush", "Push: Commits hochladen", GIT, &[], None, true, &["git", "push", "hochladen", "senden"]),
    ("ToggleInlineDiff", "Inline-Diff umschalten", GIT, &[], None, true, &["git", "diff", "inline", "alt", "original", "änderung", "zeilen", "vergleich"]),
    ("OpenFileDiff", "Diff dieser Notiz öffnen", GIT, &[], None, true, &["git", "diff", "änderung", "zeilen", "notiz", "vergleich"]),
    ("SyncModeAuto", "Sicherung: Automatisch", GIT, &[], None, true, &["git", "sync", "modus", "automatisch", "auto", "sichern"]),
    ("SyncModeManual", "Sicherung: Manuell", GIT, &[], None, true, &["git", "sync", "modus", "manuell", "von hand", "sichern"]),
    ("SyncTriggerInterval", "Auslöser: Intervall", GIT, &[], None, true, &["git", "sync", "auslöser", "trigger", "intervall", "takt", "automatisch"]),
    ("SyncTriggerOnSave", "Auslöser: Nach jedem Speichern", GIT, &[], None, true, &["git", "sync", "auslöser", "trigger", "speichern", "automatisch"]),
    ("SyncTriggerOnClose", "Auslöser: Beim Schließen", GIT, &[], None, true, &["git", "sync", "auslöser", "trigger", "schließen", "beenden", "commit", "automatisch"]),
    ("SetSyncInterval", "Sicherungs-Intervall einstellen…", GIT, &[], None, true, &["git", "sync", "intervall", "sekunden", "takt", "automatisch"]),
    ("ToggleChanges", "Änderungen (Diff, Commit) ein- oder ausblenden", GIT, &[], None, true, &["git", "diff", "änderungen", "commit", "verlauf", "history"]),
    ("GitFetch", "Fetch: Stand des Repos abrufen", GIT, &[], None, true, &["git", "fetch", "abrufen", "aktualisieren", "branches"]),
    ("GitCommit", "Commit: Änderungen mit Nachricht sichern…", GIT, &[], None, true, &["git", "commit", "sichern", "nachricht", "speichern"]),
    ("OpenRepoInBrowser", "Repo im Browser öffnen", GIT, &[], None, true, &["git", "repo", "browser", "github", "gitlab", "web", "öffnen"]),
    ("SwitchBranch", "Branch wechseln…", GIT, &["ctrl-alt-b"], None, true, &["git", "branch", "zweig", "version", "wechseln", "checkout", "switch"]),
    ("NewBranch", "Neuer Branch…", GIT, &["ctrl-alt-shift-b"], None, true, &["git", "branch", "zweig", "version", "anlegen", "neu", "erstellen"]),
    ("RenameBranch", "Branch umbenennen…", GIT, &[], None, true, &["git", "branch", "zweig", "umbenennen", "name"]),
    ("DeleteBranch", "Branch löschen…", GIT, &[], None, true, &["git", "branch", "zweig", "löschen", "entfernen"]),
    ("ShowHistory", "History anzeigen (Commits, Diff)", GIT, &["ctrl-shift-h"], None, true, &["git", "history", "verlauf", "commits", "diff", "änderungen", "log"]),
    ("ShowNoteHistory", "History dieser Notiz anzeigen", GIT, &["ctrl-alt-h"], None, true, &["git", "history", "verlauf", "notiz", "version", "wiederherstellen", "diff"]),
    ("RestoreFileVersion", "Datei-Version wiederherstellen…", GIT, &["ctrl-alt-shift-r"], None, true, &["git", "history", "wiederherstellen", "version", "zurückholen", "restore"]),
    ("RevertCommit", "Commit rückgängig machen…", GIT, &[], None, true, &["git", "history", "rückgängig", "revert", "commit"]),
    ("ShowTrash", "Papierkorb anzeigen", NOTE, &["ctrl-shift-delete"], None, true, &["gelöscht", "wiederherstellen", "trash", "papierkorb"]),
    ("RestoreFromTrash", "Zuletzt Gelöschtes wiederherstellen", NOTE, &[], None, true, &["rückgängig", "papierkorb", "wiederherstellen", "undo"]),
    ("EmptyTrash", "Papierkorb leeren…", NOTE, &[], None, true, &["papierkorb", "endgültig", "löschen", "leeren"]),
    ("Rename", "Umbenennen", NOTE, &["f2"], Some("Tree"), true, &["namen", "ändern", "rename"]),
    ("Delete", "Löschen", NOTE, &["delete"], Some("Tree"), true, &["entfernen", "papierkorb", "delete"]),
    ("Duplicate", "Duplizieren", NOTE, &[], Some("Tree"), true, &["kopieren", "kopie", "duplicate"]),
    ("MoveEntry", "Verschieben nach…", NOTE, &[], Some("Tree"), true, &["ordner", "ziel", "move"]),
    ("CutEntry", "Ausschneiden", NOTE, &["ctrl-x"], Some("Tree"), true, &["verschieben", "ausschneiden", "cut"]),
    ("PasteEntry", "Einfügen", NOTE, &["ctrl-v"], Some("Tree"), true, &["verschieben", "einfügen", "paste", "ablegen"]),
    ("MoveUp", "Eintrag nach oben", NOTE, &["ctrl-up"], Some("Tree"), true, &["reihenfolge", "hoch", "verschieben"]),
    ("MoveDown", "Eintrag nach unten", NOTE, &["ctrl-down"], Some("Tree"), true, &["reihenfolge", "runter", "verschieben"]),
    ("PickIcon", "Icon wählen…", NOTE, &[], Some("Tree"), true, &["symbol", "emoji", "icon"]),
    ("RevealInFiles", "Im Dateimanager zeigen", NOTE, &[], Some("Tree"), true, &["finder", "explorer", "ordner öffnen"]),
    ("ShowProperties", "Eigenschaften", NOTE, &["alt-enter"], Some("Tree"), true, &["info", "pfad", "details"]),
    ("CloseTab", "Tab schließen", TABS, &["ctrl-w"], None, true, &["schließen","tab","close"]),
    ("ReopenClosedTab", "Geschlossenen Tab wieder öffnen", TABS, &["ctrl-shift-t"], None, true, &["tab","wiederherstellen","reopen","rückgängig"]),
    ("NextTab", "Nächster Tab (zuletzt benutzt)", TABS, per_os!(&["ctrl-alt-right"], &["ctrl-tab"]), None, true, &["tab","wechseln","mru","weiter"]),
    ("PrevTab", "Vorheriger Tab (zuletzt benutzt)", TABS, per_os!(&["ctrl-alt-left"], &["ctrl-shift-tab"]), None, true, &["tab","wechseln","mru","zurück"]),
    ("TabRight", "Tab rechts", TABS, &["ctrl-pagedown"], None, true, &["tab","nachbar","rechts"]),
    ("TabLeft", "Tab links", TABS, &["ctrl-pageup"], None, true, &["tab","nachbar","links"]),
    ("GotoTab1", "Zu Tab 1 wechseln", TABS, &["alt-1"], None, true, &["tab","springen","nummer","1"]),
    ("GotoTab2", "Zu Tab 2 wechseln", TABS, &["alt-2"], None, true, &["tab","springen","nummer","2"]),
    ("GotoTab3", "Zu Tab 3 wechseln", TABS, &["alt-3"], None, true, &["tab","springen","nummer","3"]),
    ("GotoTab4", "Zu Tab 4 wechseln", TABS, &["alt-4"], None, true, &["tab","springen","nummer","4"]),
    ("GotoTab5", "Zu Tab 5 wechseln", TABS, &["alt-5"], None, true, &["tab","springen","nummer","5"]),
    ("GotoTab6", "Zu Tab 6 wechseln", TABS, &["alt-6"], None, true, &["tab","springen","nummer","6"]),
    ("GotoTab7", "Zu Tab 7 wechseln", TABS, &["alt-7"], None, true, &["tab","springen","nummer","7"]),
    ("GotoTab8", "Zu Tab 8 wechseln", TABS, &["alt-8"], None, true, &["tab","springen","nummer","8"]),
    ("GotoTab9", "Zum letzten Tab wechseln", TABS, &["alt-9"], None, true, &["tab","springen","nummer","9"]),
    ("ShowAllTabs", "Alle Tabs anzeigen…", TABS, &["alt-0"], None, true, &["tab","liste","alle"]),
    ("PinTab", "Tab anheften oder lösen", TABS, &["ctrl-alt-p"], None, true, &["tab","anheften","pin","fixieren"]),
    ("CloseOtherTabs", "Andere Tabs schließen", TABS, &["ctrl-alt-t"], None, true, &["tab","schließen","andere"]),
    ("CloseTabsToRight", "Tabs rechts schließen", TABS, &["ctrl-alt-r"], None, true, &["tab","schließen","rechts"]),
    ("CloseAllTabs", "Alle Tabs schließen", TABS, &["ctrl-shift-w"], None, true, &["tab","schließen","alle"]),
    ("MoveTabLeft", "Tab nach links schieben", TABS, &["ctrl-shift-pageup"], None, true, &["tab","reihenfolge","verschieben"]),
    ("MoveTabRight", "Tab nach rechts schieben", TABS, &["ctrl-shift-pagedown"], None, true, &["tab","reihenfolge","verschieben"]),
    ("CopyPath", "Pfad der Notiz kopieren", NAV, &["ctrl-shift-c"], None, true, &["pfad","kopieren","adresse","zwischenablage"]),
    ("RevealInTree", "Notiz im Baum zeigen", NAV, &["ctrl-shift-e"], None, true, &["baum","zeigen","finden","explorer"]),
    ("GlobalSearch", "In allen Notizen suchen…", NAV, &["ctrl-shift-f"], None, true, &["suche","volltext","finden","grep","search"]),
    ("GotoLine", "Gehe zu Zeile…", NAV, &["ctrl-g"], None, true, &["zeile","springen","nummer","goto"]),
    ("GotoHeading", "Gehe zu Überschrift…", NAV, &["ctrl-shift-o"], None, true, &["überschrift","gliederung","springen","outline","heading"]),
    ("TogglePageWidth", "Seitenbreite umschalten", NAV, &["ctrl-alt-shift-w"], None, true, &["breite","voll","fest","ränder","seite","spalte"]),
    ("ToggleOutline", "Gliederung ein- oder ausblenden", NAV, &["ctrl-alt-o"], None, true, &["gliederung","überschriften","outline","seitenleiste"]),
    ("ToggleToolbar", "Werkzeugleiste ein- oder ausblenden", VIEW, &["ctrl-alt-k"], None, true, &["werkzeugleiste","toolbar","leiste","andocken"]),
    ("ToggleSelectionToolbar", "Formatleiste bei Auswahl ein- oder ausblenden", VIEW, &[], None, true, &["formatleiste","auswahl","markieren","toolbar","tooltip"]),
    ("DockToolbarLeft", "Werkzeugleiste nach links", VIEW, &[], None, true, &["werkzeugleiste","toolbar","leiste","andocken"]),
    ("DockToolbarRight", "Werkzeugleiste nach rechts", VIEW, &[], None, true, &["werkzeugleiste","toolbar","leiste","andocken"]),
    ("DockToolbarTop", "Werkzeugleiste nach oben", VIEW, &[], None, true, &["werkzeugleiste","toolbar","leiste","andocken"]),
    ("DockToolbarBottom", "Werkzeugleiste nach unten", VIEW, &[], None, true, &["werkzeugleiste","toolbar","leiste","andocken"]),
    ("RecentNotes", "Zuletzt geöffnete Notizen…", NAV, &["ctrl-r"], None, true, &["zuletzt","verlauf","geöffnet","recent"]),
    ("FollowLink", "Zu Verlinkung gehen", NAV, &["f12"], None, true, &["link","verweis","öffnen","folgen","wiki","notiz"]),
    ("ShowBacklinks", "Backlinks anzeigen", NAV, &["shift-f12"], None, true, &["backlinks","rückverweise","links","verweise","verlinkt","erwähnungen"]),
    ("CopyBreadcrumb", "Pfadanzeige kopieren", NAV, &["ctrl-alt-c"], None, true, &["breadcrumb","pfad","kopieren","ordner"]),
    ("SaveAll", "Alle Notizen speichern", NOTE, &["ctrl-s", "ctrl-alt-s"], None, true, &["speichern","alle","sichern"]),
    ("ToggleFullscreen", "Vollbild ein- oder ausschalten", VIEW, &["f11"], None, true, &["vollbild","fullscreen","fenster"]),
    ("PageBackgroundDefault", "Seitenhintergrund: Wie in den Einstellungen", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "wie", "global", "standard"]),
    ("PageBackgroundNone", "Seitenhintergrund: Keins", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "keins"]),
    ("PageBackgroundDots", "Seitenhintergrund: Punkte", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "punkte"]),
    ("PageBackgroundGrid", "Seitenhintergrund: Raster", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "raster"]),
    ("PageBackgroundLines", "Seitenhintergrund: Linien", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "linien"]),
    ("PageBackgroundCrosses", "Seitenhintergrund: Kreuze", VIEW, &[], None, true, &["hintergrund", "muster", "seite", "background", "kreuze"]),
    ("ToggleViewMode", "Ansicht wechseln: Vorschau, Markdown, Render", VIEW, &["ctrl-alt-v"], None, true, &["markdown","vorschau","quelltext","ansicht","modus","preview","source"]),
    ("ToggleDebug", "Debug-Modus ein- oder ausschalten", VIEW, &["ctrl-alt-shift-d"], None, true, &["debug","entwickler","sicherheitszone","safe triangle"]),
    ("ToggleZen", "Zen-Modus ein- oder ausschalten", VIEW, &["shift-f11"], None, true, &["zen","fokus","ablenkungsfrei","ruhe"]),
    ("EditorZoomIn", "Editor vergrößern", VIEW, &["ctrl-=", "ctrl-shift-=", "ctrl-+"], Some("Editor"), true, &["zoom","schrift","größer","editor"]),
    ("EditorZoomOut", "Editor verkleinern", VIEW, &["ctrl--"], Some("Editor"), true, &["zoom","schrift","kleiner","editor"]),
    ("EditorZoomReset", "Editor-Zoom zurücksetzen", VIEW, &["ctrl-alt-z"], None, true, &["zoom","schrift","zurücksetzen","editor"]),
    ("UiZoomIn", "Oberfläche vergrößern", VIEW, &["ctrl-alt-pageup"], None, true, &["zoom","oberfläche","größer","menüs"]),
    ("UiZoomOut", "Oberfläche verkleinern", VIEW, &["ctrl-alt-pagedown"], None, true, &["zoom","oberfläche","kleiner","menüs"]),
    ("UiZoomReset", "Oberflächen-Zoom zurücksetzen", VIEW, &["ctrl-alt-shift-z"], None, true, &["zoom","oberfläche","zurücksetzen","menüs"]),
    ("editor::Undo", "Rückgängig", EDIT, &["ctrl-z"], Some("Editor"), true, &["undo","zurück","widerrufen"]),
    ("editor::Redo", "Wiederholen", EDIT, per_os!(&["ctrl-shift-z", "ctrl-y"], &["ctrl-y", "ctrl-shift-z"]), Some("Editor"), true, &["redo","wiederherstellen"]),
    ("editor::Cut", "Ausschneiden", EDIT, &["ctrl-x"], Some("Editor"), true, &["cut","kopieren","verschieben"]),
    ("editor::Copy", "Kopieren", EDIT, &["ctrl-c"], Some("Editor"), true, &["copy","zwischenablage"]),
    ("editor::Paste", "Einfügen", EDIT, &["ctrl-v"], Some("Editor"), true, &["paste","zwischenablage"]),
    ("editor::SelectAll", "Alles auswählen", EDIT, &["ctrl-a"], Some("Editor"), true, &["markieren","alles"]),
    ("editor::Indent", "Einrücken", EDIT, &["tab"], Some("Editor"), true, &["tab","einrückung","liste"]),
    ("editor::Outdent", "Ausrücken", EDIT, &["shift-tab"], Some("Editor"), true, &["tab","einrückung","liste"]),
    ("editor::DeleteWordLeft", "Wort davor löschen", EDIT, &["ctrl-backspace"], Some("Editor"), false, &["löschen","wort"]),
    ("editor::DeleteWordRight", "Wort danach löschen", EDIT, &["ctrl-delete"], Some("Editor"), false, &["löschen","wort"]),
    ("editor::MoveWordLeft", "Ein Wort zurück", EDIT, per_os!(&["alt-left"], &["ctrl-left"]), Some("Editor"), false, &["wort","cursor"]),
    ("editor::MoveWordRight", "Ein Wort vor", EDIT, per_os!(&["alt-right"], &["ctrl-right"]), Some("Editor"), false, &["wort","cursor"]),
    ("editor::MoveHome", "Zeilenanfang", EDIT, per_os!(&["ctrl-left"], &["home"]), Some("Editor"), false, &["zeile","anfang","pos1"]),
    ("editor::MoveEnd", "Zeilenende", EDIT, per_os!(&["ctrl-right"], &["end"]), Some("Editor"), false, &["zeile","ende"]),
    ("editor::MoveDocStart", "Textanfang", EDIT, per_os!(&["ctrl-up"], &["ctrl-home"]), Some("Editor"), false, &["anfang","dokument"]),
    ("editor::MoveDocEnd", "Textende", EDIT, per_os!(&["ctrl-down"], &["ctrl-end"]), Some("Editor"), false, &["ende","dokument"]),
    ("editor::MovePageUp", "Eine Seite hoch", EDIT, &["pageup"], Some("Editor"), false, &["bild","seite"]),
    ("editor::MovePageDown", "Eine Seite runter", EDIT, &["pagedown"], Some("Editor"), false, &["bild","seite"]),
    ("editor::SelectWordLeft", "Wort zurück auswählen", EDIT, per_os!(&["alt-shift-left"], &["ctrl-shift-left"]), Some("Editor"), false, &["markieren","wort"]),
    ("editor::SelectWordRight", "Wort vor auswählen", EDIT, per_os!(&["alt-shift-right"], &["ctrl-shift-right"]), Some("Editor"), false, &["markieren","wort"]),
    ("editor::SelectHome", "Bis Zeilenanfang auswählen", EDIT, per_os!(&["ctrl-shift-left"], &["shift-home"]), Some("Editor"), false, &["markieren","zeile"]),
    ("editor::SelectEnd", "Bis Zeilenende auswählen", EDIT, per_os!(&["ctrl-shift-right"], &["shift-end"]), Some("Editor"), false, &["markieren","zeile"]),
    ("editor::SelectDocStart", "Bis Textanfang auswählen", EDIT, per_os!(&["ctrl-shift-up"], &["ctrl-shift-home"]), Some("Editor"), false, &["markieren","anfang"]),
    ("editor::SelectDocEnd", "Bis Textende auswählen", EDIT, per_os!(&["ctrl-shift-down"], &["ctrl-shift-end"]), Some("Editor"), false, &["markieren","ende"]),
    ("editor::SelectPageUp", "Eine Seite hoch auswählen", EDIT, &["shift-pageup"], Some("Editor"), false, &["markieren","seite"]),
    ("editor::SelectPageDown", "Eine Seite runter auswählen", EDIT, &["shift-pagedown"], Some("Editor"), false, &["markieren","seite"]),
    ("editor::DuplicateLine", "Zeile duplizieren", EDIT, &["ctrl-shift-d"], Some("Editor"), true, &["zeile","kopie","duplizieren"]),
    ("editor::DeleteLine", "Zeile löschen", EDIT, &["ctrl-shift-k"], Some("Editor"), true, &["zeile","entfernen"]),
    ("editor::MoveLineUp", "Zeile nach oben", EDIT, &["alt-up"], Some("Editor"), true, &["zeile","verschieben","hoch"]),
    ("editor::MoveLineDown", "Zeile nach unten", EDIT, &["alt-down"], Some("Editor"), true, &["zeile","verschieben","runter"]),
    ("editor::ToggleBold", "Fett", EDIT, &["ctrl-b"], Some("Editor"), true, &["bold","markdown","formatieren","stark"]),
    ("editor::ToggleItalic", "Kursiv", EDIT, &["ctrl-i"], Some("Editor"), true, &["italic","markdown","formatieren","schräg"]),
    ("editor::TextColor", "Textfarbe…", EDIT, &[], Some("Editor"), true, &["farbe","textfarbe","color","schrift","bunt","span"]),
    ("editor::TextBackground", "Texthintergrund…", EDIT, &[], Some("Editor"), true, &["farbe","hintergrund","markieren","highlight","background","span","marker"]),
    ("editor::ToggleStrike", "Durchgestrichen", EDIT, &["ctrl-shift-x"], Some("Editor"), true, &["strike","markdown","formatieren","streichen"]),
    ("editor::ToggleCode", "Code (im Text)", EDIT, &["ctrl-e"], Some("Editor"), true, &["code","markdown","formatieren","inline"]),
    ("editor::BulletList", "Aufzählung", EDIT, &["ctrl-shift-8"], Some("Editor"), true, &["liste","markdown","punkte","bullet"]),
    ("editor::NumberedList", "Nummerierte Liste", EDIT, &["ctrl-shift-7"], Some("Editor"), true, &["liste","markdown","nummern"]),
    ("editor::QuoteBlock", "Zitat", EDIT, &["ctrl-shift-9"], Some("Editor"), true, &["zitat","markdown","quote"]),
    ("editor::InsertLink", "Web-Link einfügen", EDIT, &["ctrl-shift-l"], Some("Editor"), true, &["link","markdown","verweis","adresse"]),
    ("editor::ToggleCheckbox", "Aufgabe abhaken", EDIT, &["ctrl-enter"], Some("Editor"), true, &["checkbox","aufgabe","todo","kästchen"]),
    ("editor::PasteAsPlainText", "Einfügen ohne Formatierung", EDIT, &["ctrl-shift-v"], Some("Editor"), true, &["paste","klartext","zwischenablage"]),
    ("editor::Heading1", "Überschrift 1", EDIT, &[], Some("Editor"), true, &["titel","markdown","h1"]),
    ("editor::Heading2", "Überschrift 2", EDIT, &[], Some("Editor"), true, &["titel","markdown","h2"]),
    ("editor::Heading3", "Überschrift 3", EDIT, &[], Some("Editor"), true, &["titel","markdown","h3"]),
    ("editor::Heading4", "Überschrift 4", EDIT, &[], Some("Editor"), true, &["titel","markdown","h4"]),
    ("editor::Heading5", "Überschrift 5", EDIT, &[], Some("Editor"), true, &["titel","markdown","h5"]),
    ("editor::Heading6", "Überschrift 6", EDIT, &[], Some("Editor"), true, &["titel","markdown","h6"]),
    ("editor::Find", "Suchen", EDIT, &["ctrl-f"], Some("Editor"), true, &["find","finden","text"]),
    ("editor::Replace", "Ersetzen", EDIT, &["ctrl-h"], Some("Editor"), true, &["replace","suchen","text"]),
    ("editor::FindNext", "Nächster Treffer", EDIT, &["f3"], Some("Editor"), true, &["suchen","weiter","treffer"]),
    ("editor::FindPrev", "Vorheriger Treffer", EDIT, &["shift-f3"], Some("Editor"), true, &["suchen","zurück","treffer"]),
    ("editor::InsertText", "Absatz einfügen", INSERT, &[], Some("Editor"), true, &["absatz","text","normal"]),
    ("editor::InsertBulletList", "Aufzählung einfügen", INSERT, &[], Some("Editor"), true, &["liste","punkte","bullet"]),
    ("editor::InsertNumberedList", "Nummerierung einfügen", INSERT, &[], Some("Editor"), true, &["liste","zahlen","numbered"]),
    ("editor::InsertTaskList", "Aufgabenliste einfügen", INSERT, &[], Some("Editor"), true, &["todo","checkbox","aufgabe"]),
    ("editor::InsertQuote", "Zitat einfügen", INSERT, &[], Some("Editor"), true, &["zitat","quote","blockquote"]),
    ("editor::InsertCodeBlock", "Code-Block einfügen", INSERT, &[], Some("Editor"), true, &["code","programm","codeblock"]),
    ("editor::InsertDivider", "Trennlinie einfügen", INSERT, &[], Some("Editor"), true, &["linie","strich","hr"]),
    ("editor::TableRowAbove", "Zeile darüber einfügen", INSERT, &[], Some("Editor"), true, &["zeile","table","tabelle"]),
    ("editor::TableRowBelow", "Zeile darunter einfügen", INSERT, &[], Some("Editor"), true, &["zeile","table","tabelle"]),
    ("editor::TableColLeft", "Spalte links einfügen", INSERT, &[], Some("Editor"), true, &["spalte","table","tabelle"]),
    ("editor::TableColRight", "Spalte rechts einfügen", INSERT, &[], Some("Editor"), true, &["spalte","table","tabelle"]),
    ("editor::TableDeleteRow", "Tabellenzeile löschen", INSERT, &[], Some("Editor"), true, &["zeile","löschen","tabelle"]),
    ("editor::TableDeleteCol", "Tabellenspalte löschen", INSERT, &[], Some("Editor"), true, &["spalte","löschen","tabelle"]),
    ("editor::TableAlignLeft", "Spalte linksbündig", INSERT, &[], Some("Editor"), true, &["spalte","ausrichtung","links","tabelle"]),
    ("editor::TableAlignCenter", "Spalte zentriert", INSERT, &[], Some("Editor"), true, &["spalte","ausrichtung","mitte","tabelle"]),
    ("editor::TableAlignRight", "Spalte rechtsbündig", INSERT, &[], Some("Editor"), true, &["spalte","ausrichtung","rechts","tabelle"]),
    ("editor::CodeToggleLines", "Code-Zeilennummern", INSERT, &[], Some("Editor"), true, &["code","zeilen","nummern"]),
    ("editor::CodeLanguage", "Code-Sprache wählen", INSERT, &[], Some("Editor"), true, &["code","sprache"]),
    ("editor::CodeTabWidth", "Code-Tabbreite wechseln", INSERT, &[], Some("Editor"), true, &["code","tab","breite","einrückung"]),
    ("editor::CodeCopy", "Codeblock kopieren", INSERT, &[], Some("Editor"), true, &["code","kopieren"]),
    ("editor::MathAlignLeft", "Formel linksbündig", INSERT, &[], Some("Editor"), true, &["formel","mathe","ausrichten","links"]),
    ("editor::MathAlignCenter", "Formel zentriert", INSERT, &[], Some("Editor"), true, &["formel","mathe","ausrichten","mitte"]),
    ("editor::MathAlignRight", "Formel rechtsbündig", INSERT, &[], Some("Editor"), true, &["formel","mathe","ausrichten","rechts"]),
    ("editor::MathCommands", "LaTeX-Befehle", INSERT, &[], Some("Editor"), true, &["formel","latex","befehle"]),
    ("editor::TableToggleRefs", "A1-Namen zeigen", INSERT, &[], Some("Editor"), true, &["a1","spalte","zeile","beschriftung","tabelle"]),
    ("editor::InsertMath", "Formel einfügen", INSERT, &[], Some("Editor"), true, &["formel","latex","mathe","gleichung"]),
    ("editor::InsertTable", "Tabelle einfügen", INSERT, &[], Some("Editor"), true, &["tabelle","table","raster"]),
    ("editor::InsertImage", "Bild oder Datei einfügen", INSERT, &[], Some("Editor"), true, &["bild","datei","foto","image"]),
    ("editor::InsertWebLink", "Link hinzufügen", INSERT, &[], Some("Editor"), true, &["link","website","url","adresse","http"]),
    ("editor::InsertPageLink", "Link einfügen…", INSERT, &["ctrl-shift-j"], Some("Editor"), true, &["notiz","seite","link","wiki","verlinken","verweis"]),
    ("editor::OpenLinkInNewTab", "Link in neuem Tab öffnen", NAV, &["ctrl-f12"], Some("Editor"), true, &["link","tab","öffnen","verweis"]),
    ("editor::RemoveLink", "Link entfernen", EDIT, &[], Some("Editor"), true, &["link","verweis","löschen","entlinken"]),
    ("editor::InsertIcon", "Icon einfügen…", INSERT, &[], Some("Editor"), true, &["symbol","phosphor","icon"]),
    ("editor::InsertEmoji", "Emoji einfügen…", INSERT, &[], Some("Editor"), true, &["smiley","gesicht","emoji"]),
    ("editor::InsertDateTime", "Datum und Uhrzeit einfügen", INSERT, &[], Some("Editor"), true, &["datum","uhrzeit","zeit","heute"]),
    ("editor::NextChange", "Nächste Änderung", EDIT, &["alt-f5"], Some("Editor"), true, &["git", "änderung", "marke", "zeile", "springen", "gutter"]),
    ("editor::PrevChange", "Vorherige Änderung", EDIT, &["shift-alt-f5"], Some("Editor"), true, &["git", "änderung", "marke", "zeile", "springen", "gutter"]),
    ("editor::ShowChange", "Änderung anzeigen", EDIT, &["alt-f3"], Some("Editor"), true, &["git", "änderung", "marke", "original", "popover", "gutter"]),
    ("editor::RevertChange", "Änderung zurücksetzen", EDIT, &[], Some("Editor"), true, &["git", "änderung", "zurücksetzen", "revert", "zeilen", "gutter"]),
    ("menu::SelectNext", "Nächster Menüeintrag", MENU, &["down"], Some("Menu"), false, &["menü", "runter"]),
    ("menu::SelectPrev", "Vorheriger Menüeintrag", MENU, &["up"], Some("Menu"), false, &["menü", "hoch"]),
    ("menu::Open", "Untermenü öffnen", MENU, &["right"], Some("Menu"), false, &["menü", "untermenü"]),
    ("menu::Close", "Menü schließen", MENU, &["escape"], Some("Menu"), false, &["menü", "schließen"]),
    ("menu::Confirm", "Menüeintrag auswählen", MENU, &["enter"], Some("Menu"), false, &["menü", "bestätigen"]),
}

/// Längste Beschriftung in Menüzeilen (Zeichen). Längere Beschreibungen
/// bleiben in Palette und Tooltip erhalten.
#[cfg(test)]
pub const MENU_LABEL_MAX: usize = 24;

/// Kurzfassungen für Menüs; die volle Beschreibung (`label`) bleibt in der
/// Befehlspalette. Aktionen ohne Eintrag zeigen ihr `label` (höchstens
/// `MENU_LABEL_MAX` Zeichen, das prüft ein Test).
static MENU_LABELS: &[(&str, &str)] = &[
    ("MoveTabLeft", "Tab nach links"),
    ("MoveTabRight", "Tab nach rechts"),
    ("ToggleSidebar", "Seitenleiste umschalten"),
    ("FocusNextPane", "Nächste Seite wählen"),
    ("FocusNextRegion", "Nächster Bereich"),
    ("FocusPrevRegion", "Voriger Bereich"),
    ("ConnectGit", "Git-Konto verbinden…"),
    ("DisconnectGit", "Repo trennen"),
    ("ManageGitFolder", "Ordner/Repo verwalten…"),
    ("GitLogout", "Abmelden"),
    ("GitSwitchAccount", "Konto wechseln…"),
    ("GitManageRepoOnGitHub", "GitHub-Repo verwalten"),
    ("GitManagePermissions", "Berechtigungen verwalten"),
    ("GitPull", "Pull: Änderungen holen"),
    ("SyncTriggerOnSave", "Auslöser: Beim Speichern"),
    ("SetSyncInterval", "Sicherungs-Intervall…"),
    ("ToggleChanges", "Änderungen ein/aus"),
    ("GitFetch", "Fetch: Stand abrufen"),
    ("GitCommit", "Commit: Sichern…"),
    ("ShowHistory", "History anzeigen"),
    ("ShowNoteHistory", "History dieser Notiz"),
    ("RestoreFileVersion", "Version zurückholen…"),
    ("RevertCommit", "Commit rückgängig…"),
    ("RestoreFromTrash", "Gelöschtes zurückholen"),
    ("ReopenClosedTab", "Tab wieder öffnen"),
    ("NextTab", "Nächster Tab (benutzt)"),
    ("PrevTab", "Voriger Tab (benutzt)"),
    ("ToggleOutline", "Gliederung umschalten"),
    ("ToggleToolbar", "Ein- oder ausblenden"),
    ("ToggleSelectionToolbar", "Formatleiste bei Auswahl"),
    ("DockToolbarLeft", "Links"),
    ("DockToolbarRight", "Rechts"),
    ("DockToolbarTop", "Oben"),
    ("DockToolbarBottom", "Unten"),
    ("RecentNotes", "Zuletzt geöffnet…"),
    ("ToggleFullscreen", "Vollbild umschalten"),
    ("PageBackgroundDefault", "Hintergrund: Standard"),
    ("PageBackgroundDots", "Hintergrund: Punkte"),
    ("PageBackgroundGrid", "Hintergrund: Raster"),
    ("PageBackgroundLines", "Hintergrund: Linien"),
    ("PageBackgroundCrosses", "Hintergrund: Kreuze"),
    ("ToggleViewMode", "Ansicht wechseln"),
    ("ToggleZen", "Zen-Modus umschalten"),
    ("ToggleDebug", "Debug-Modus umschalten"),
    ("UiZoomReset", "UI-Zoom zurücksetzen"),
    ("editor::SelectHome", "Bis Zeilenanfang wählen"),
    ("editor::SelectPageUp", "Seite hoch auswählen"),
    ("editor::SelectPageDown", "Seite runter auswählen"),
    ("editor::PasteAsPlainText", "Als Text einfügen"),
    ("editor::InsertDateTime", "Datum und Zeit einfügen"),
];

impl ActionInfo {
    /// Beschriftung für Menüzeilen: kurz, damit sie neben dem Kürzel Platz hat.
    pub fn menu_label(&self) -> &'static str {
        MENU_LABELS
            .iter()
            .find(|(id, _)| *id == self.id)
            .map_or(self.label, |(_, short)| short)
    }
}

/// Sucht die Metadaten zu einer Id.
pub fn find(id: &str) -> Option<&'static ActionInfo> {
    ACTIONS.iter().find(|a| a.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn there_is_no_merge_action_yet() {
        // Zusammenführen gehört zu einer späteren Aufgabe: weder Aktion noch
        // Menü- oder Palettenbegriff darf es vorwegnehmen.
        for a in ACTIONS {
            let text = format!("{} {} {:?}", a.id, a.label, a.keywords).to_lowercase();
            assert!(
                !text.contains("merge") && !text.contains("zusammenführ"),
                "{}",
                a.id
            );
        }
    }

    #[test]
    fn ids_are_unique_and_keys_parallel() {
        let ids: HashSet<_> = ACTIONS.iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), ACTIONS.len());
        assert_eq!(KEYMAP_KEYS.len(), ACTIONS.len());
        for (a, k) in ACTIONS.iter().zip(KEYMAP_KEYS) {
            assert_eq!(*k, format!("keymap.{}", a.id));
        }
    }

    #[test]
    fn required_actions_and_defaults_exist() {
        let expect = [
            ("ShowHotkeys", "ctrl-/"),
            ("OpenSettings", "ctrl-,"),
            ("QuickOpen", "ctrl-p"),
            ("NewNote", "ctrl-n"),
            ("NewTree", "ctrl-shift-n"),
            ("ToggleSidebar", "ctrl-shift-b"),
            ("SplitRight", "ctrl-\\"),
            ("SplitDown", "ctrl-shift-\\"),
            ("FocusNextPane", "ctrl-2"),
            ("ClosePane", "ctrl-alt-w"),
            ("CloseTab", "ctrl-w"),
            ("ReopenClosedTab", "ctrl-shift-t"),
            ("ShowTrash", "ctrl-shift-delete"),
            ("GotoTab1", "alt-1"),
            ("GotoTab9", "alt-9"),
            ("ImportDocument", "ctrl-shift-i"),
            ("FocusSidebar", "ctrl-0"),
            ("FocusEditor", "ctrl-1"),
            ("FocusNextRegion", "f6"),
            ("FocusPrevRegion", "shift-f6"),
            ("ShowContextMenu", "shift-f10"),
            ("GoBack", per_os!("ctrl-[", "alt-left")),
            ("GoForward", per_os!("ctrl-]", "alt-right")),
            ("SyncNow", "ctrl-shift-s"),
            ("Rename", "f2"),
            ("ShowProperties", "alt-enter"),
            ("Delete", "delete"),
        ];
        assert_eq!(
            find("OpenPalette").unwrap().default_keys,
            &["ctrl-k", "f1", "ctrl-shift-p"]
        );
        for (id, keys) in expect {
            assert_eq!(find(id).unwrap().default_keys, &[keys], "{id}");
        }
        for id in [
            "CopyPageText",
            "CopyAllText",
            "ZoomIn",
            "ZoomOut",
            "FitWidth",
            "ToggleChanges",
            "menu::SelectNext",
            "menu::SelectPrev",
            "menu::Open",
            "menu::Close",
            "menu::Confirm",
        ] {
            assert!(find(id).is_some(), "{id}");
        }
    }

    #[test]
    fn every_action_is_reachable_via_palette_or_flagged() {
        for a in ACTIONS {
            if !a.in_palette {
                assert!(
                    a.id.starts_with("menu::") || a.id.starts_with("editor::"),
                    "{} nicht in der Palette",
                    a.id
                );
            } else {
                assert!(!a.label.is_empty() && !a.category.is_empty());
            }
        }
    }

    #[test]
    fn menu_labels_are_short_and_the_full_label_stays_for_the_palette() {
        for a in ACTIONS {
            let n = a.menu_label().chars().count();
            assert!(
                n <= MENU_LABEL_MAX,
                "{}: Menübeschriftung {:?} hat {n} Zeichen",
                a.id,
                a.menu_label()
            );
        }
        for (id, short) in MENU_LABELS {
            let a = find(id).unwrap_or_else(|| panic!("{id} unbekannt"));
            assert!(short.chars().count() < a.label.chars().count(), "{id}");
            assert_ne!(*short, a.label);
        }
        assert_eq!(
            find("ToggleChanges").unwrap().label,
            "Änderungen (Diff, Commit) ein- oder ausblenden"
        );
    }
}
