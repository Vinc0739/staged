//! Links im Arbeitsbereich: der Index der Notizen im Hintergrund, Folgen von
//! Links, „Verlinkt von“, Links nachführen beim Umbenennen und Verschieben.

use super::*;
use crate::editor::linkenv::{LinkEnv, LinkEvent};
use crate::notes::link_index::{
    apply_edits, map_moved, plan_link_updates, LinkIndex, MAX_FILES, MAX_FILE_BYTES,
};
use crate::notes::link_suggest::{entries, NoteEntry};
use crate::notes::links::{find_heading, split_anchor, LinkTarget, NoteIndex};
use crate::notes::storage::{is_hidden_path, is_hidden_readme};
use crate::views::outline::{BacklinkRow, PanelTab};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Ruhe nach Dateiänderungen, bevor der Index nachzieht.
const REINDEX_DEBOUNCE: Duration = Duration::from_millis(300);

/// Eine geänderte Datei: Pfad, Text vorher, Text nachher.
type Changed = (PathBuf, String, String);

pub(super) struct LinkState {
    pub index: Arc<Mutex<LinkIndex>>,
    pub rev: u64,
    pub indexing: bool,
    pub dirty: HashSet<PathBuf>,
    /// Der Index ist weiter als das, was veröffentlicht wurde (ein Flush wurde
    /// durch einen neuen verdrängt, bevor er veröffentlichen konnte).
    pub unpublished: Arc<AtomicBool>,
    pub build: Option<Task<()>>,
    pub flush: Option<Task<()>>,
    pub back: Option<Task<()>>,
    pub moves: Vec<Task<()>>,
    /// Letzte nachgeführte Dateien, für „Rückgängig“.
    pub undo: Option<Vec<Changed>>,
    /// Anzahl der Notizen, die auf die gezeigte verweisen.
    pub backlinks: usize,
}

/// „nein“ nur, wenn der Baum wirklich befragt wurde.
fn tree_label(found: Option<bool>) -> &'static str {
    match found {
        Some(true) => "ja",
        Some(false) => "nein",
        None => "nicht geprüft",
    }
}

impl Default for LinkState {
    fn default() -> Self {
        LinkState {
            index: Arc::new(Mutex::new(LinkIndex::default())),
            rev: 0,
            indexing: false,
            dirty: HashSet::new(),
            unpublished: Arc::new(AtomicBool::new(false)),
            build: None,
            flush: None,
            back: None,
            moves: Vec::new(),
            undo: None,
            backlinks: 0,
        }
    }
}

/// Text einer Notiz für den Index (nicht zu groß).
fn read_note(path: &Path) -> Option<String> {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.len() <= MAX_FILE_BYTES)?;
    std::fs::read_to_string(path).ok()
}

/// Text einer Notiz, die wirklich im Notizordner liegt: Symlinks und Pfade, die
/// über einen Symlink aus dem Ordner führen, werden nicht gelesen.
fn read_note_in(root: &Path, path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let real = path.canonicalize().ok()?;
    if !real.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    read_note(path)
}

fn is_md(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

fn build_full(root: &Path) -> LinkIndex {
    let never = std::sync::atomic::AtomicBool::new(false);
    let mut index = LinkIndex::new(root);
    for file in collect_notes(root, None, MAX_FILES + 1, &never) {
        match read_note(&file) {
            Some(text) => index.set(&file, &text),
            None => index.set_unreadable(&file),
        };
    }
    index
}

fn title_of(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let s = rel.display().to_string();
    s.strip_suffix(".md").map(str::to_string).unwrap_or(s)
}

impl Workspace {
    /// Neuer Notizordner: Index leeren und im Hintergrund neu aufbauen.
    pub(super) fn links_root_changed(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let idx = Arc::new(Mutex::new(LinkIndex::new(&root)));
        self.links = LinkState {
            index: idx.clone(),
            rev: self.links.rev + 1,
            indexing: true,
            ..LinkState::default()
        };
        self.links_publish_env(cx);
        self.links.build = Some(cx.spawn(async move |this, cx| {
            let scan = root.clone();
            let built = cx
                .background_executor()
                .spawn(async move { build_full(&scan) })
                .await;
            this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.links.index, &idx) {
                    return;
                }
                if let Ok(mut g) = idx.lock() {
                    *g = built;
                }
                this.links.indexing = false;
                this.links_publish(cx);
                // Was während des Aufbaus gemeldet wurde, nachholen.
                let late: Vec<PathBuf> = this.links.dirty.iter().cloned().collect();
                this.links_files_changed(&late, cx);
            })
            .ok();
        }));
    }

    /// Setzt die Notizliste als Global und aktualisiert „Verlinkt von“.
    fn links_publish(&mut self, cx: &mut Context<Self>) {
        self.links.rev += 1;
        self.links_publish_env(cx);
        self.refresh_backlinks(cx);
        cx.refresh_windows();
    }

    fn links_publish_env(&mut self, cx: &mut Context<Self>) {
        let notes: Arc<NoteIndex> = match self.links.index.lock() {
            Ok(mut g) => g.note_index(),
            Err(_) => return,
        };
        let list: Arc<Vec<NoteEntry>> = Arc::new(entries(&notes));
        cx.set_global(LinkEnv {
            index: notes,
            entries: list,
            recent: self.recent.clone(),
            rev: self.links.rev,
        });
    }

    /// Die Liste „zuletzt geöffnet“ für die Vorschläge nachziehen.
    pub(super) fn links_recent_changed(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<LinkEnv>() {
            let recent = self.recent.clone();
            cx.update_global::<LinkEnv, _>(|e, _| e.recent = recent);
        }
    }

    /// Der Watcher hat Änderungen gemeldet: betroffene Notizen neu einlesen.
    pub(super) fn links_files_changed(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.links.dirty.extend(
            paths
                .iter()
                .filter(|p| {
                    p.starts_with(&root)
                        && !is_hidden_path(&root, p)
                        && !is_hidden_readme(&root, p)
                        && (is_md(p) || p.extension().is_none())
                })
                .cloned(),
        );
        if self.links.dirty.is_empty() || self.links.indexing {
            return;
        }
        let idx = self.links.index.clone();
        let unpublished = self.links.unpublished.clone();
        let publish_flag = unpublished.clone();
        self.links.flush = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REINDEX_DEBOUNCE).await;
            let Ok(batch) = this.update(cx, |this, _| {
                this.links.dirty.drain().collect::<Vec<PathBuf>>()
            }) else {
                return;
            };
            let scan_root = root.clone();
            let target = idx.clone();
            cx.background_executor()
                .spawn(async move {
                    enum Seen {
                        Text(String),
                        Unreadable,
                        Gone,
                    }
                    let mut full = false;
                    let mut seen = Vec::new();
                    for p in batch {
                        if p.is_dir() {
                            full = true;
                            break;
                        }
                        seen.push(if !p.exists() {
                            (p, Seen::Gone)
                        } else if !is_md(&p) {
                            continue;
                        } else {
                            match read_note_in(&scan_root, &p) {
                                Some(t) => (p, Seen::Text(t)),
                                None => (p, Seen::Unreadable),
                            }
                        });
                    }
                    if full {
                        let built = build_full(&scan_root);
                        if let Ok(mut g) = target.lock() {
                            *g = built;
                        }
                        unpublished.store(true, Ordering::SeqCst);
                        return;
                    }
                    let Ok(mut g) = target.lock() else {
                        return;
                    };
                    let mut changed = false;
                    for (p, s) in seen {
                        changed |= match s {
                            Seen::Text(t) => g.set(&p, &t),
                            Seen::Unreadable => g.set_unreadable(&p),
                            Seen::Gone => g.remove(&p) | g.remove_under(&p),
                        };
                    }
                    if changed {
                        unpublished.store(true, Ordering::SeqCst);
                    }
                })
                .await;
            // Ein verdrängter Flush hat den Index schon geschrieben, aber nicht
            // veröffentlicht: der nächste holt das nach.
            if publish_flag.swap(false, Ordering::SeqCst) {
                this.update(cx, |this, cx| {
                    if Arc::ptr_eq(&this.links.index, &idx) {
                        this.links_publish(cx);
                    }
                })
                .ok();
            }
        }));
    }

    // -------------------------------------------------------- Verlinkt von

    /// Berechnet im Hintergrund, wer auf die gezeigte Notiz verweist.
    pub(super) fn refresh_backlinks(&mut self, cx: &mut Context<Self>) {
        let (Some(root), Some(shown)) = (self.root.clone(), self.shown.clone()) else {
            self.links.backlinks = 0;
            self.outline
                .update(cx, |o, cx| o.set_backlinks(Vec::new(), false, cx));
            return;
        };
        let idx = self.links.index.clone();
        let indexing = self.links.indexing;
        let debug = crate::debug::enabled(cx);
        self.links.back = Some(cx.spawn(async move |this, cx| {
            let target = shown.clone();
            let index = idx.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    index
                        .lock()
                        .map(|mut g| g.backlinks(&target))
                        .unwrap_or_default()
                })
                .await;
            let current = this
                .read_with(cx, |this, _| this.shown.as_deref() == Some(shown.as_path()))
                .unwrap_or(false);
            let keys = if debug && current {
                let target = shown.clone();
                cx.background_executor()
                    .spawn(async move {
                        idx.lock()
                            .map(|g| g.debug_keys(&target, cfg!(windows), 8))
                            .unwrap_or_default()
                    })
                    .await
            } else {
                Vec::new()
            };
            let rows: Vec<BacklinkRow> = found
                .into_iter()
                .map(|b| BacklinkRow {
                    title: title_of(&b.from, &root),
                    path: b.from,
                    line: b.line,
                    snippet: b.snippet,
                })
                .collect();
            this.update(cx, |this, cx| {
                if this.shown.as_deref() != Some(shown.as_path()) {
                    return;
                }
                crate::debug::set_link_keys(keys, cx);
                this.links.backlinks = rows.len();
                this.outline
                    .update(cx, |o, cx| o.set_backlinks(rows, indexing, cx));
            })
            .ok();
        }));
    }

    /// „Backlinks anzeigen“: Reiter „Verlinkt von“ im Abschnitt der Seitenleiste.
    pub(super) fn show_backlinks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.is_none() {
            self.say(Notice::info("Es ist keine Notiz geöffnet.", vec![]), cx);
            return;
        }
        self.outline
            .update(cx, |o, cx| o.set_tab(PanelTab::Backlinks, cx));
        if !self.outline_visible {
            self.toggle_outline(window, cx);
        } else {
            self.sidebar_visible = true;
            let focus = self.outline.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        self.refresh_backlinks(cx);
        cx.notify();
    }

    pub(super) fn open_backlink(
        &mut self,
        path: &Path,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump_to(path, Some(line), OpenMode::Permanent, window, cx);
    }

    // --------------------------------------------------------- Folgen

    /// Öffnet `path` und springt, wenn `line` gesetzt ist, dorthin; Zurück
    /// führt wieder an die Stelle davor.
    fn jump_to(
        &mut self,
        path: &Path,
        line: Option<usize>,
        mode: OpenMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jump = line.map(|line| PendingJump {
            path: path.to_path_buf(),
            line,
            start: 0,
            end: 0,
        });
        if self.shown.as_deref() == Some(path) {
            if let Some(j) = jump {
                self.remember_cursor(cx);
                self.history.visit_again(path);
                self.apply_jump(&j, window, cx);
            }
            return;
        }
        self.pending_jump = jump;
        if !self.open_path_as(path, None, mode, cx) {
            self.pending_jump = None;
            self.say(
                Notice::info(
                    format!("Die Notiz „{}“ ließ sich nicht öffnen.", path.display()),
                    vec![],
                ),
                cx,
            );
        }
    }

    /// Das Ziel einer Überschrift in `path` (Zeile).
    fn anchor_line(&self, path: &Path, anchor: Option<&str>, cx: &App) -> Option<usize> {
        let anchor = anchor.filter(|a| !a.is_empty())?;
        let text = if self.shown.as_deref() == Some(path) {
            self.editor
                .as_ref()
                .map(|e| e.read(cx).note().read(cx).buffer().text())
        } else {
            // Nur Notizen im Notizordner: ein Link darf keine fremde Datei lesen.
            read_note_in(self.root.as_deref()?, path)
        }?;
        find_heading(&text, anchor)
    }

    /// Folgt dem Link bei `offset` in der gezeigten Notiz.
    pub(super) fn follow_link_at(
        &mut self,
        offset: usize,
        new_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(editor), Some(root), Some(from)) =
            (self.editor.clone(), self.root.clone(), self.shown.clone())
        else {
            return;
        };
        let text = editor.read(cx).note().read(cx).buffer().text();
        let Some(link) = link_at(&text, offset) else {
            self.say(
                Notice::info("Unter dem Cursor steht kein Link.", vec![]),
                cx,
            );
            return;
        };
        let index: Arc<NoteIndex> = match cx.try_global::<LinkEnv>() {
            Some(e) => e.index.clone(),
            None => Arc::new(NoteIndex::new(
                &root,
                collect_notes(
                    &root,
                    None,
                    MAX_FILES,
                    &std::sync::atomic::AtomicBool::new(false),
                ),
            )),
        };
        let anchor = split_anchor(&link.target).1.map(str::to_string);
        let mode = if new_tab {
            OpenMode::Permanent
        } else {
            OpenMode::Preview
        };
        match index.resolve_link(&link, &from) {
            LinkTarget::Note(path) => {
                // Die Seite eines Ordners entsteht beim ersten Öffnen.
                if crate::notes::links::is_folder_page(&path) {
                    // Erst nachsehen, ohne einem Link zu folgen.
                    match std::fs::symlink_metadata(&path) {
                        Ok(m) if m.file_type().is_symlink() => {
                            return self.say(
                                Notice::info(
                                    "Die Seite dieses Ordners ist ein Link und wird nicht geöffnet.",
                                    vec![],
                                ),
                                cx,
                            );
                        }
                        Ok(_) => {}
                        Err(_) => {
                            if let Err(e) = crate::notes::storage::write_atomic_new(&path, b"") {
                                return self.say(Notice::info(format!("{e:#}"), vec![]), cx);
                            }
                        }
                    }
                }
                if crate::debug::enabled(cx) {
                    let found = self
                        .sidebar
                        .as_ref()
                        .map(|sb| sb.read(cx).tree().find(&path).is_some());
                    self.say(
                        Notice::info(
                            format!(
                                "Link „{}“ → {} · von {} · im Baum: {} · Schlüssel {}",
                                link.target,
                                path.display(),
                                from.display(),
                                tree_label(found),
                                crate::notes::links::path_key(&path, cfg!(windows)),
                            ),
                            vec![],
                        ),
                        cx,
                    );
                }
                let line = self.anchor_line(&path, anchor.as_deref(), cx);
                self.jump_to(&path, line, mode, window, cx);
            }
            LinkTarget::External(url) => cx.open_url(&url),
            LinkTarget::Unsupported(target) => self.say(
                Notice::info(
                    format!("„{target}“ wird nicht geöffnet (nur http, https und mailto)."),
                    vec![],
                ),
                cx,
            ),
            LinkTarget::Ambiguous(candidates) => {
                let entries = candidates
                    .into_iter()
                    .map(|p| {
                        let line = self.anchor_line(&p, anchor.as_deref(), cx);
                        let detail = title_of(&p, &root);
                        (p, line, detail)
                    })
                    .collect();
                self.pick_notes(entries, window, cx);
            }
            LinkTarget::Missing(target) if crate::notes::links::is_folder_form(&target) => self
                .say(
                    Notice::info(format!("Den Ordner „{target}“ gibt es nicht."), vec![]),
                    cx,
                ),
            LinkTarget::Missing(target) => {
                let dir = from.parent().unwrap_or(&root).to_path_buf();
                if !crate::notes::links::is_note_target(&target) {
                    use crate::notes::links::Attachment;
                    match crate::notes::links::attachment(&root, &dir, &target) {
                        Some(Attachment::Open(file)) => return cx.open_with_system(&file),
                        Some(Attachment::Reveal(file)) => {
                            if let Err(e) = crate::reveal::reveal(&file) {
                                self.say(Notice::info(e.to_string(), vec![]), cx);
                            }
                            return;
                        }
                        Some(Attachment::Refuse) => {
                            return self.say(
                                Notice::info(
                                    format!("„{target}“ liegt außerhalb des Notizordners und wird nicht geöffnet."),
                                    vec![],
                                ),
                                cx,
                            )
                        }
                        None => {}
                    }
                }
                self.say(
                    Notice::new(
                        format!("Notiz nicht gefunden: „{target}“."),
                        vec![NoticeAction::new(
                            "Ordner öffnen",
                            NoticeActionKind::RevealPath(dir),
                        )],
                    ),
                    cx,
                );
            }
        }
    }

    /// F12: dem Link am Cursor folgen.
    pub(super) fn follow_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.clone() else {
            return;
        };
        let head = editor.read(cx).note().read(cx).buffer().selection().head;
        self.follow_link_at(head, false, window, cx);
    }

    pub(super) fn on_link_event(
        &mut self,
        ev: &LinkEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            LinkEvent::Follow { offset, new_tab } => {
                self.follow_link_at(*offset, *new_tab, window, cx)
            }
            LinkEvent::CreateNote { name, from } => self.create_linked_note(name, from, cx),
        }
    }

    /// Legt `name.md` neben `from` an (für „Neue Notiz anlegen“ im Popup).
    fn create_linked_note(&mut self, name: &str, from: &Path, cx: &mut Context<Self>) {
        let Some(dir) = from.parent() else {
            return;
        };
        let clean: String = name
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            .collect();
        let clean = clean.trim();
        if clean.is_empty() {
            return;
        }
        let path = dir.join(format!("{clean}.md"));
        if path.exists() {
            return;
        }
        match crate::notes::storage::write_atomic_new(&path, format!("# {clean}\n").as_bytes()) {
            Ok(()) => {
                if let Some(sb) = self.sidebar.clone() {
                    sb.update(cx, |sb, cx| sb.refresh(cx));
                }
                let paths = vec![path];
                self.links_files_changed(&paths, cx);
            }
            Err(e) => self.say(
                Notice::new(
                    format!("Die Notiz konnte nicht angelegt werden ({e})."),
                    vec![],
                ),
                cx,
            ),
        }
    }

    // ------------------------------------------------ Umbenennen, Verschieben

    /// Notizen wurden umbenannt oder verschoben: Index nachziehen und, wenn
    /// eingeschaltet, Links in anderen Notizen anpassen.
    pub(super) fn links_paths_moved(
        &mut self,
        moves: &[(PathBuf, PathBuf)],
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let update = cx
            .try_global::<AppSettings>()
            .is_none_or(|s| s.0.get_bool("notes.update_links_on_rename"));
        let moves = moves.to_vec();
        let idx = self.links.index.clone();
        let task = cx.spawn(async move |this, cx| {
            let work = idx.clone();
            let plan: Vec<(PathBuf, String, String, usize)> = cx
                .background_executor()
                .spawn(async move {
                    let Ok(mut g) = work.lock() else {
                        return Vec::new();
                    };
                    let mut old_files: Vec<PathBuf> = Vec::new();
                    for (from, _) in &moves {
                        old_files.extend(g.files_under(from));
                    }
                    let targets: HashSet<PathBuf> = old_files.iter().cloned().collect();
                    let mut cand: HashSet<PathBuf> =
                        g.sources_linking_to(&targets).into_iter().collect();
                    cand.extend(old_files);
                    for (from, to) in &moves {
                        g.moved(from, to);
                    }
                    let notes_now = g.note_index().notes().to_vec();
                    drop(g);
                    if !update {
                        return Vec::new();
                    }
                    let files: Vec<PathBuf> = cand.iter().map(|c| map_moved(c, &moves)).collect();
                    plan_link_updates(&root, &moves, &notes_now, &files, &read_note)
                        .into_iter()
                        .filter_map(|u| {
                            let old = read_note(&u.path)?;
                            let new = apply_edits(&old, &u.edits);
                            Some((u.path, old, new, u.edits.len()))
                        })
                        .collect()
                })
                .await;
            this.update(cx, |this, cx| {
                if Arc::ptr_eq(&this.links.index, &idx) {
                    this.links_publish(cx);
                    this.apply_link_updates(plan, cx);
                }
            })
            .ok();
        });
        self.links.moves.retain(|_| true);
        self.links.moves.push(task);
        if self.links.moves.len() > 8 {
            drop(self.links.moves.remove(0));
        }
    }

    /// Schreibt die Änderungen (offene Notizen über ihren Puffer) und meldet.
    fn apply_link_updates(
        &mut self,
        plan: Vec<(PathBuf, String, String, usize)>,
        cx: &mut Context<Self>,
    ) {
        if plan.is_empty() {
            return;
        }
        let mut total = 0;
        let mut done: Vec<Changed> = Vec::new();
        for (path, old, new, count) in plan {
            if self.write_link_text(&path, &old, &new, cx) {
                total += count;
                done.push((path, old, new));
            }
        }
        if done.is_empty() {
            return;
        }
        self.links.undo = Some(done);
        let text = if total == 1 {
            "1 Link aktualisiert".to_string()
        } else {
            format!("{total} Links aktualisiert")
        };
        self.say(
            Notice::info(
                text,
                vec![NoticeAction::new(
                    "Rückgängig",
                    NoticeActionKind::UndoLinkUpdate,
                )],
            ),
            cx,
        );
    }

    /// Ersetzt den Text einer Notiz `expect` durch `new`; `false`, wenn sie
    /// sich inzwischen geändert hat.
    fn write_link_text(
        &mut self,
        path: &Path,
        expect: &str,
        new: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(view) = self.tab_views.get(path).map(|t| t.view.clone()) {
            let note = view.read(cx).note().clone();
            let body = note.read(cx).buffer().text();
            let Some(prefix) = expect
                .len()
                .checked_sub(body.len())
                .filter(|_| expect.ends_with(&body))
            else {
                return false;
            };
            let Some(new_body) = new.get(prefix..).filter(|_| new.len() >= prefix) else {
                return false;
            };
            note.update(cx, |n, cx| {
                n.edit(cx, |b| {
                    b.replace(0..b.len(), new_body);
                    b.seal();
                })
            });
            return true;
        }
        if std::fs::read_to_string(path).ok().as_deref() != Some(expect) {
            return false;
        }
        crate::notes::storage::write_atomic(path, new.as_bytes()).is_ok()
    }

    /// „Rückgängig“ an der Meldung „N Links aktualisiert“.
    pub(super) fn undo_link_update(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.links.undo.take() else {
            return;
        };
        let mut restored = 0;
        for (path, old, new) in &done {
            if self.write_link_text(path, new, old, cx) {
                restored += 1;
            }
        }
        let text = if restored == done.len() {
            "Links zurückgesetzt.".to_string()
        } else {
            format!(
                "Links in {restored} von {} Notizen zurückgesetzt; die übrigen wurden inzwischen geändert.",
                done.len()
            )
        };
        self.say(Notice::info(text, vec![]), cx);
    }
}

#[cfg(test)]
mod tree_label_tests {
    #[test]
    fn a_missing_sidebar_is_not_reported_as_missing_note() {
        assert_eq!(super::tree_label(None), "nicht geprüft");
        assert_eq!(super::tree_label(Some(false)), "nein");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn notes_behind_symlinks_out_of_the_folder_are_not_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("notes");
        let outside = tmp.path().join("secret");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("Geheim.md"), "geheim\n").unwrap();
        std::fs::write(root.join("Echt.md"), "echt\n").unwrap();
        std::os::unix::fs::symlink(outside.join("Geheim.md"), root.join("Link.md")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Ordner")).unwrap();
        assert_eq!(
            read_note_in(&root, &root.join("Echt.md")).as_deref(),
            Some("echt\n")
        );
        assert_eq!(read_note_in(&root, &root.join("Link.md")), None);
        assert_eq!(read_note_in(&root, &root.join("Ordner/Geheim.md")), None);
    }
}
