//! Links im Editor: Hervorhebung (auch kaputter Links), das Popup beim
//! Tippen von `[[`, Hover-Hinweis, Rechtsklick-Menü und Folgen von Links.

use super::*;
use crate::editor::linkenv::{LinkEnv, LinkEvent};
use crate::notes::headings::{outline, OutlineItem};
use crate::notes::link_suggest::{
    self, LinkPopup, PopupInput, Suggestion, Sync as PopupSync, MAX_SUGGESTIONS,
};
use crate::notes::links::{self, Link, LinkKind, LinkTarget, NoteIndex};

/// Der Link unter der Maus.
pub(super) struct HoverLink {
    range: Range<usize>,
    tip: SharedString,
}

/// Zwischengespeicherte Vorschläge zu einer Eingabe.
pub(super) struct LinkRows {
    input: PopupInput,
    env_rev: u64,
    rows: Rc<Vec<Suggestion>>,
    /// Notiz, zu der die Überschriften gehören.
    note: Option<PathBuf>,
}

impl EventEmitter<LinkEvent> for EditorView {}

/// Ob das Ziel des Links nirgends hinführt.
pub(super) fn is_broken(index: &NoteIndex, link: &Link, from: &Path) -> bool {
    match index.resolve_link(link, from) {
        LinkTarget::Missing(_) => {
            link.kind == LinkKind::Wiki || links::is_note_target(&link.target)
        }
        LinkTarget::Unsupported(_) => true,
        _ => false,
    }
}

/// Zusätzliche Spans für Wiki- und `<…>`-Links; kaputte Links bekommen
/// `LinkBroken`. `broken` sagt `None`, wenn es nichts zu prüfen gibt.
pub(super) fn decorate(
    text: &str,
    list: &[Link],
    broken: &dyn Fn(&Link) -> Option<bool>,
) -> Vec<StyledSpan> {
    let mut out = Vec::new();
    for l in list {
        let r = l.range.clone();
        if l.kind != LinkKind::Markdown {
            out.push(StyledSpan {
                range: r.clone(),
                kind: if l.kind == LinkKind::Wiki {
                    SpanKind::NoteLink
                } else {
                    SpanKind::Link
                },
            });
        }
        if l.kind == LinkKind::Wiki && r.len() >= 4 {
            let inner = &text[r.start + 2..r.end - 2];
            let marks = [r.start..r.start + 2, r.end - 2..r.end];
            for m in marks {
                out.push(StyledSpan {
                    range: m,
                    kind: SpanKind::Marker,
                });
            }
            if let Some(a) = links::wiki_alias_start(inner) {
                out.push(StyledSpan {
                    range: r.start + 2..r.start + 2 + a,
                    kind: SpanKind::Marker,
                });
            }
        }
        if broken(l) == Some(true) {
            out.push(StyledSpan {
                range: r,
                kind: SpanKind::LinkBroken,
            });
        }
    }
    out
}

/// Text des Hover-Hinweises zu einem aufgelösten Link.
pub(super) fn tooltip_text(target: &LinkTarget, anchor: Option<&str>, root: &Path) -> String {
    match target {
        LinkTarget::Note(p) => {
            let rel = p.strip_prefix(root).unwrap_or(p).display().to_string();
            match anchor.filter(|a| !a.is_empty()) {
                Some(a) => format!("{rel} › {a}"),
                None => rel,
            }
        }
        LinkTarget::External(u) => u.clone(),
        LinkTarget::Unsupported(_) => "Dieser Link wird nicht geöffnet".to_string(),
        LinkTarget::Ambiguous(c) => format!("Mehrdeutig: {} Notizen passen", c.len()),
        LinkTarget::Missing(_) => "Notiz nicht gefunden".to_string(),
    }
}

impl EditorView {
    /// Alle Links der Notiz (zwischengespeichert je Stand des Textes).
    pub(super) fn link_list(&mut self, cx: &App) -> Rc<Vec<Link>> {
        let rev = self.note.read(cx).buffer().revision();
        if let Some((r, l)) = &self.link_list {
            if *r == rev {
                return l.clone();
            }
        }
        let list = Rc::new(links::links(&self.note.read(cx).buffer().text()));
        self.link_list = Some((rev, list.clone()));
        list
    }

    // ------------------------------------------------------------- Popup

    /// Öffnet das Popup, wenn mit dem eben getippten `[` zwei `[[` vor dem
    /// Cursor stehen (nicht entwertet, nicht im Code).
    pub(super) fn link_popup_open(&mut self, cx: &mut Context<Self>) {
        let start = {
            let b = self.note.read(cx).buffer();
            let sel = b.selection();
            let head = sel.head;
            if !sel.is_empty() || head < 2 || b.slice(head - 2..head) != "[[" {
                return;
            }
            let before = b.slice(b.line_start(b.line_of(head))..head - 2);
            if before.ends_with(['\\', '!']) || before.matches('`').count() % 2 == 1 {
                return;
            }
            head - 2
        };
        let in_code = self.spans(cx).1.iter().any(|s| {
            matches!(s.kind, SpanKind::CodeBlock | SpanKind::Code) && s.range.contains(&start)
        });
        if !in_code {
            self.link_popup = LinkPopup::open(start, "");
            self.link_rows = None;
            self.link_scroll.scroll_to_item(0);
            cx.notify();
        }
    }

    /// Nach einem getippten `]]`: den Pfad darin bereinigen (eigener Schritt
    /// für Strg+Z).
    pub(super) fn link_tidy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = cx.try_global::<LinkEnv>().map(|e| e.index.clone()) else {
            return;
        };
        let from = self.note.read(cx).path().to_path_buf();
        let from_dir = from.parent().unwrap_or(index.root());
        let b = self.note.read(cx).buffer();
        let head = b.selection().head;
        if head < 2 || b.slice(head - 2..head) != "]]" {
            return;
        }
        let text = b.text();
        let Some(link) = links::links(&text)
            .into_iter()
            .find(|l| l.kind == LinkKind::Wiki && l.range.end == head)
        else {
            return;
        };
        let raw = &text[link.target_range.clone()];
        let path = &raw[..raw.find('#').unwrap_or(raw.len())];
        let Some(tidy) = index.tidy_path(path, from_dir) else {
            return;
        };
        let range = link.target_range.start..link.target_range.start + path.len();
        let at = head - path.len() + tidy.len();
        self.apply_outcome(
            ops::Outcome {
                edits: vec![ops::Edit { range, text: tidy }],
                selection: Selection::caret(at),
            },
            window,
            cx,
        );
    }

    /// Hält das Popup zum Text passend; schließt es, wenn `[[` weg ist, der
    /// Cursor die Zeile verlässt oder `|` getippt wurde.
    pub(super) fn link_popup_sync(&mut self, cx: &App) {
        let Some(p) = self.link_popup.as_mut() else {
            return;
        };
        let b = self.note.read(cx).buffer();
        let sel = b.selection();
        let ok = sel.is_empty()
            && p.start + 2 <= sel.head
            && sel.head <= b.len()
            && b.slice(p.start..p.start + 2) == "[["
            && b.line_of(p.start) == b.line_of(sel.head);
        let sync = if ok {
            p.sync(&b.slice(p.start + 2..sel.head))
        } else {
            PopupSync::Close
        };
        match sync {
            PopupSync::Close => self.link_popup = None,
            PopupSync::Changed => {
                self.link_rows = None;
                self.link_scroll.scroll_to_item(0);
            }
            PopupSync::Unchanged => {}
        }
    }

    fn headings_of(&mut self, path: &Path, cx: &App) -> Rc<Vec<OutlineItem>> {
        let own = self.note.read(cx).path();
        if own == path {
            return Rc::new(outline(&self.note.read(cx).buffer().text()));
        }
        if let Some((p, h)) = &self.link_headings {
            if p == path {
                return h.clone();
            }
        }
        let size_ok = std::fs::metadata(path).is_ok_and(|m| m.len() <= 4 << 20);
        let items = size_ok
            .then(|| std::fs::read_to_string(path).ok())
            .flatten()
            .map(|t| outline(&t))
            .unwrap_or_default();
        let items = Rc::new(items);
        self.link_headings = Some((path.to_path_buf(), items.clone()));
        items
    }

    /// Die Zeilen des Popups zur Eingabe.
    pub(super) fn link_rows(&mut self, cx: &App) -> Rc<Vec<Suggestion>> {
        let Some(input) = self.link_popup.as_ref().map(|p| p.input.clone()) else {
            return Rc::default();
        };
        let env_rev = crate::editor::linkenv::env_rev(cx);
        if let Some(r) = &self.link_rows {
            if r.input == input && r.env_rev == env_rev {
                return r.rows.clone();
            }
        }
        let from = self.note.read(cx).path().to_path_buf();
        let (rows, note) = match &input {
            PopupInput::Note { query } => {
                let rows = match cx.try_global::<LinkEnv>() {
                    Some(e) => link_suggest::suggest(
                        query,
                        &e.entries,
                        &e.index,
                        &e.recent,
                        &from,
                        MAX_SUGGESTIONS,
                    ),
                    None => link_suggest::rank_notes(query, &[], &[], None, 0),
                };
                (rows, None)
            }
            PopupInput::Heading { note, query } => {
                let target = if note.is_empty() {
                    Some(from.clone())
                } else {
                    cx.try_global::<LinkEnv>().and_then(|e| {
                        match e
                            .index
                            .resolve_wiki(note, from.parent().unwrap_or(Path::new("")))
                        {
                            LinkTarget::Note(p) => Some(p),
                            _ => None,
                        }
                    })
                };
                match target {
                    Some(p) => {
                        let h = self.headings_of(&p, cx);
                        (link_suggest::rank_headings(query, &h), Some(p))
                    }
                    None => (Vec::new(), None),
                }
            }
        };
        let rows = Rc::new(rows);
        self.link_rows = Some(LinkRows {
            input,
            env_rev,
            rows: rows.clone(),
            note,
        });
        rows
    }

    pub(super) fn link_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let n = self.link_rows(cx).len();
        if let Some(p) = self.link_popup.as_mut() {
            p.step(delta, n);
            self.link_scroll.scroll_to_item(p.selected);
        }
        cx.notify();
        true
    }

    pub(super) fn link_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.link_rows(cx);
        let Some(sel) = self.link_popup.as_ref().map(|p| p.selected) else {
            return false;
        };
        if rows.get(sel).is_none() {
            self.link_popup = None;
            cx.notify();
            return false;
        }
        self.link_pick(sel, window, cx);
        true
    }

    /// Setzt die gewählte Zeile als Link anstelle von `[[…` ein.
    pub(super) fn link_pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.link_rows(cx);
        let note = self.link_rows.as_ref().and_then(|r| r.note.clone());
        let (Some(pick), Some(popup)) = (rows.get(ix).cloned(), self.link_popup.take()) else {
            return;
        };
        self.link_rows = None;
        // In einen Ordner gehen: nur die Eingabe ändert sich, das Popup bleibt.
        if let Suggestion::Path {
            typed, open: true, ..
        } = &pick
        {
            let text = format!("[[{typed}");
            let at = popup.start + text.len();
            let end = self
                .note
                .read(cx)
                .buffer()
                .selection()
                .head
                .max(popup.start);
            let range = popup.start..end;
            self.link_popup = Some(popup);
            self.apply_outcome(
                ops::Outcome {
                    edits: vec![ops::Edit { range, text }],
                    selection: Selection::caret(at),
                },
                window,
                cx,
            );
            self.link_popup_sync(cx);
            return;
        }
        let from = self.note.read(cx).path().to_path_buf();
        let text = match cx.try_global::<LinkEnv>() {
            Some(e) => link_suggest::insertion(&pick, note.as_deref(), &e.index, &from),
            None => format!("[[{}]]", pick.label()),
        };
        if let Suggestion::Create { name } = &pick {
            cx.emit(LinkEvent::CreateNote {
                name: name.clone(),
                from: from.clone(),
            });
        }
        let (head, end) = {
            let b = self.note.read(cx).buffer();
            let head = b.selection().head.max(popup.start);
            let end = if b.slice(head..(head + 2).min(b.len())) == "]]" {
                head + 2
            } else {
                head
            };
            (head, end)
        };
        let _ = head;
        let at = popup.start + text.len();
        self.apply_outcome(
            ops::Outcome {
                edits: vec![ops::Edit {
                    range: popup.start..end,
                    text,
                }],
                selection: Selection::caret(at),
            },
            window,
            cx,
        );
        self.edit(cx, |b| b.seal());
    }

    /// „Link einfügen…“: `[[]]` an die Stelle setzen und das Popup öffnen.
    pub(super) fn open_link_popup(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_link_popup_for(range, "", window, cx)
    }

    /// Wie `open_link_popup`; `text` (etwa die Auswahl) steht schon zwischen den Klammern und
    /// ist die erste Suche.
    pub(super) fn open_link_popup_for(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.slash = None;
        let start = range.start;
        self.apply_outcome(
            ops::Outcome {
                edits: vec![ops::Edit {
                    range,
                    text: format!("[[{text}]]"),
                }],
                selection: Selection::caret(start + 2 + text.len()),
            },
            window,
            cx,
        );
        self.link_popup = LinkPopup::open(start, text);
        self.link_rows = None;
        self.link_scroll.scroll_to_item(0);
        cx.notify();
    }

    pub(super) fn link_element(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let selected = self.link_popup.as_ref()?.selected;
        let at = self.caret_bounds(cx)?;
        let rows = self.link_rows(cx);
        let slash_rows: Vec<SlashRow> = rows
            .iter()
            .map(|s| SlashRow {
                label: s.label().into(),
                icon: match s {
                    Suggestion::Note { .. } => "file-text",
                    Suggestion::Heading { .. } => "hash",
                    Suggestion::Path { typed, .. } if typed.ends_with('/') => "folder",
                    Suggestion::Path { .. } => "file-text",
                    Suggestion::Create { .. } => "plus",
                },
                detail: s.detail().into(),
                glyph: None,
            })
            .collect();
        let ui_size = cx.try_global::<Fonts>().map_or(px(14.), |f| f.scale.ui);
        let font = cx
            .try_global::<Fonts>()
            .map_or(SharedString::default(), |f| f.families.editor.clone());
        let width = menu_width(&slash_rows, ui_size, &font, window);
        let placement = slash_placement(at, slash_rows.len(), window.viewport_size(), width);
        let weak = cx.weak_entity();
        let pick: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, window, cx| {
                weak.update(cx, |this, cx| this.link_pick(ix, window, cx))
                    .ok();
            })
        };
        let hover: OnPick = {
            let weak = weak.clone();
            Rc::new(move |ix, _, cx| {
                weak.update(cx, |this, cx| {
                    if let Some(p) = this.link_popup.as_mut() {
                        if p.selected != ix {
                            p.selected = ix;
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
        };
        let close: OnClose = Rc::new(move |_, cx| {
            weak.update(cx, |this, cx| {
                this.link_popup = None;
                cx.notify();
            })
            .ok();
        });
        Some(
            slash_menu(
                &slash_rows,
                selected,
                placement,
                theme,
                ui_size,
                &self.link_scroll,
                SlashHandlers {
                    on_pick: pick,
                    on_hover: hover,
                    on_close: close,
                    motion: crate::ui::motion::Motion::of(cx),
                    font,
                },
            )
            .into_any_element(),
        )
    }

    // ------------------------------------------------------------- Maus

    /// Mausbewegung: Link unter dem Zeiger merken (Hinweis, Zeigerform).
    pub(super) fn link_hover(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.hover_pos = ev.position;
        let inside = self.text_bounds.contains(&ev.position);
        let found = if inside && ev.pressed_button.is_none() && self.flow.is_some() {
            self.link_under(ev.position, cx)
        } else {
            None
        };
        let follow = found.is_some()
            && (ev.modifiers.secondary(cx)
                || (self.options.link_click_plain && self.mode.hides_syntax()));
        let same =
            self.hover_link.as_ref().map(|h| &h.range) == found.as_ref().map(|(l, _)| &l.range);
        if same && follow == self.hover_follow {
            return;
        }
        self.hover_follow = follow;
        if !same {
            self.hover_link = found.map(|(l, tip)| HoverLink {
                range: l.range,
                tip: tip.into(),
            });
        }
        cx.notify();
    }

    /// Der Link, dessen gezeichneter Text unter `position` liegt. Nicht über den
    /// Textversatz: der wird rechts vom Zeilenende auf das Zeilenende gezogen.
    pub(super) fn link_at_point(&mut self, position: Point<Pixels>, cx: &App) -> Option<Link> {
        let list = self.link_list(cx);
        let flow = self.flow.as_ref()?;
        let at = position - self.text_bounds.origin;
        list.iter()
            .find(|l| {
                flow.selection_rects(l.range.clone())
                    .iter()
                    .any(|r| r.contains(&at))
            })
            .cloned()
    }

    /// Der Link unter `position` mit Hover-Text.
    fn link_under(&mut self, position: Point<Pixels>, cx: &App) -> Option<(Link, String)> {
        let link = self.link_at_point(position, cx)?;
        let env = cx.try_global::<LinkEnv>()?;
        let from = self.note.read(cx).path();
        let target = env.index.resolve_link(&link, from);
        let anchor = links::split_anchor(&link.target).1;
        Some((
            link.clone(),
            tooltip_text(&target, anchor, env.index.root()),
        ))
    }

    /// Unsichtbare Fläche über dem Link, die den gemeinsamen Tooltip trägt.
    pub(super) fn link_hover_element(
        &mut self,
        _window: &Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let h = self.hover_link.as_ref()?;
        let flow = self.flow.as_ref()?;
        let (p, lh) = flow.point_for_offset(h.range.start);
        let (e, _) = flow.point_for_offset(h.range.end);
        let same_row = (e.y - p.y).abs() < lh * 0.5;
        let width = if same_row {
            (e.x - p.x).max(px(4.))
        } else {
            (self.text_bounds.size.width - p.x).max(px(4.))
        };
        let origin = self.text_bounds.origin + p;
        Some(
            gpui::deferred(
                gpui::anchored().position(origin).child(
                    div()
                        .id("link-hover")
                        .w(width)
                        .h(lh)
                        .tooltip(crate::ui::tooltip::text_tooltip(h.tip.clone())),
                ),
            )
            .into_any_element(),
        )
    }

    /// Rechtsklick auf einen Link setzt den Cursor hinein, damit das Menü
    /// Link-Einträge zeigt.
    pub(super) fn right_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((link, _)) = self.link_under(ev.position, cx) {
            let sel = self.selection(cx);
            if !(sel.range().start <= link.range.start && link.range.end <= sel.range().end) {
                self.set_selection(Selection::caret(link.range.start), window, cx);
            }
        }
    }

    // ------------------------------------------------------------ Befehle

    /// Bittet die App, dem Link am Cursor zu folgen.
    pub(super) fn follow_link_event(&mut self, new_tab: bool, cx: &mut Context<Self>) {
        let offset = self.selection(cx).head;
        cx.emit(LinkEvent::Follow { offset, new_tab });
    }

    /// „Link entfernen“: nur der Anzeigetext bleibt.
    pub(super) fn remove_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.selection(cx).head;
        let list = self.link_list(cx);
        let Some(link) = list
            .iter()
            .find(|l| l.range.start <= head && head <= l.range.end)
        else {
            window.play_system_bell();
            return;
        };
        let text = link.text.clone();
        let start = link.range.start;
        let o = ops::Outcome {
            edits: vec![ops::Edit {
                range: link.range.clone(),
                text: text.clone(),
            }],
            selection: Selection::caret(start + text.len()),
        };
        self.apply_outcome(o, window, cx);
        self.edit(cx, |b| b.seal());
    }

    /// Einträge des Kontextmenüs, wenn der Cursor in einem Link steht.
    pub(super) fn link_menu_items(
        &self,
        overrides: &dyn Fn(&str) -> Option<String>,
        mac: bool,
        cx: &App,
    ) -> Vec<MenuItem> {
        let b = self.note.read(cx).buffer();
        if links::link_at(&b.text(), b.selection().head).is_none() {
            return Vec::new();
        }
        let entry = |id: &'static str, label: &'static str, icon: &'static str| {
            MenuItem::from_action(id, overrides, mac).map(|i| match i {
                MenuItem::Action {
                    action,
                    keys,
                    disabled,
                    ..
                } => MenuItem::Action {
                    action,
                    label: label.into(),
                    icon: Some(icon),
                    keys,
                    disabled,
                },
                other => other,
            })
        };
        [
            entry("FollowLink", "Link öffnen", "arrow-square-out"),
            entry("editor::OpenLinkInNewTab", "Link in neuem Tab", "plus"),
            entry("editor::RemoveLink", "Link entfernen", "link-break"),
            Some(MenuItem::Separator),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn spans(text: &str, broken: bool) -> Vec<(SpanKind, String)> {
        let list = links::links(text);
        decorate(text, &list, &|_| Some(broken))
            .into_iter()
            .map(|s| (s.kind, text[s.range].to_string()))
            .collect()
    }

    #[test]
    fn wiki_links_get_link_and_marker_spans() {
        let got = spans("[[Plan]]", false);
        assert!(got.contains(&(SpanKind::NoteLink, "[[Plan]]".into())));
        assert!(got.contains(&(SpanKind::Marker, "[[".into())));
        assert!(got.contains(&(SpanKind::Marker, "]]".into())));
        assert!(!got.iter().any(|g| g.0 == SpanKind::LinkBroken));
        let alias = spans("[[Plan|Zeig]]", false);
        assert!(
            alias.contains(&(SpanKind::Marker, "Plan|".into())),
            "{alias:?}"
        );
    }

    #[test]
    fn broken_links_get_the_warning_span_and_markdown_links_no_extra_link_span() {
        let got = spans("[[Fehlt]]", true);
        assert!(got.contains(&(SpanKind::LinkBroken, "[[Fehlt]]".into())));
        let md = spans("[x](a.md)", true);
        assert_eq!(md, [(SpanKind::LinkBroken, "[x](a.md)".into())]);
    }

    #[test]
    fn broken_means_missing_notes_only() {
        let ix = NoteIndex::new(Path::new("/n"), [PathBuf::from("/n/Plan.md")]);
        let from = Path::new("/n/Plan.md");
        let b = |t: &str| is_broken(&ix, &links::links(t)[0], from);
        assert!(!b("[[Plan]]"));
        assert!(b("[[Fehlt]]"));
        assert!(b("[x](fehlt.md)"));
        assert!(!b("[x](bild.pdf)"), "Dateien sind keine Notizen");
        assert!(!b("[x](https://a.de)"));
        assert!(b("[x](file:///etc/passwd)"));
    }

    #[test]
    fn tooltip_texts() {
        let root = Path::new("/n");
        assert_eq!(
            tooltip_text(&LinkTarget::Note("/n/a/B.md".into()), Some("Ziele"), root),
            "a/B.md › Ziele"
        );
        assert_eq!(
            tooltip_text(&LinkTarget::Missing("x".into()), None, root),
            "Notiz nicht gefunden"
        );
        assert_eq!(
            tooltip_text(&LinkTarget::External("https://a.de".into()), None, root),
            "https://a.de"
        );
    }
}
