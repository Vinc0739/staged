//! Ziehen und Ablegen im Notizbaum ohne GPUI: Wohin zeigt der Mauszeiger
//! (Vor/In/Nach einer Zeile), was ist erlaubt, wie wird verschoben (ohne je
//! etwas zu überschreiben) und wie macht man es rückgängig.

use super::outline::Row;
use super::tree::{EntryId, NodeKind, NoteTree};
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// So lange muss der Zeiger über einem zugeklappten Ordner verweilen, bis er aufklappt.
pub const HOVER_EXPAND: Duration = Duration::from_millis(600);

/// Teil einer Zeile, über dem der Zeiger beim Ziehen steht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Before,
    Into,
    After,
}

/// Zone aus der Höhe des Zeigers in der Zeile (`frac` von 0 oben bis 1 unten).
/// Ordner: oberes Viertel davor, unteres danach, die Mitte hinein. Notizen:
/// obere Hälfte davor, untere danach.
pub fn zone(kind: NodeKind, frac: f32) -> Zone {
    match kind {
        NodeKind::Tree if frac < 0.25 => Zone::Before,
        NodeKind::Tree if frac > 0.75 => Zone::After,
        NodeKind::Tree => Zone::Into,
        NodeKind::Node if frac < 0.5 => Zone::Before,
        NodeKind::Node => Zone::After,
    }
}

/// Worüber der Zeiger gerade steht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hover {
    /// Zeile `ix` der sichtbaren Zeilen, `frac` von oben (0) nach unten (1).
    Row { ix: usize, frac: f32 },
    /// Leerraum unter den Zeilen: Ablage in der Wurzel.
    Empty,
}

/// Wo die Einfügelinie steht.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Above(usize),
    Below(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropPlan {
    /// Zielordner und Position darin (`usize::MAX`: ans Ende).
    pub parent: EntryId,
    pub index: usize,
    /// Ordner, der als Ziel hervorgehoben wird (bei „hinein“ und in der Wurzel).
    pub highlight: Option<EntryId>,
    pub line: Option<Line>,
    /// Zugeklappter Ordner, der nach dem Verweilen aufklappt.
    pub expand: Option<EntryId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DropOutcome {
    Allowed(DropPlan),
    /// Nicht erlaubt, mit deutschem Hinweis.
    Refused(&'static str),
    /// Zeiger über nichts Sinnvollem (z. B. Zeile gibt es nicht mehr).
    Nothing,
}

pub const REFUSE_OWN_CHILD: &str = "Ein Ordner lässt sich nicht in sich selbst ablegen.";

/// Ziel für `dragged` bei Zeigerstellung `hover`. Ohne `dragged` (Dateien von
/// außen) wird nur das Ziel berechnet.
pub fn plan_drop(tree: &NoteTree, rows: &[Row], hover: Hover, dragged: &[EntryId]) -> DropOutcome {
    let root = tree.root_id();
    let plan = match hover {
        Hover::Empty => DropPlan {
            parent: root,
            index: usize::MAX,
            highlight: Some(root),
            line: None,
            expand: None,
        },
        Hover::Row { ix, frac } => {
            let Some(row) = rows.get(ix) else {
                return DropOutcome::Nothing;
            };
            let Some(parent) = tree.parent(row.id) else {
                return DropOutcome::Nothing;
            };
            let pos = tree
                .children(parent)
                .iter()
                .position(|c| *c == row.id)
                .unwrap_or(0);
            match zone(row.kind, frac) {
                Zone::Into => DropPlan {
                    parent: row.id,
                    index: usize::MAX,
                    highlight: Some(row.id),
                    line: None,
                    expand: (!row.expanded).then_some(row.id),
                },
                Zone::After if row.kind == NodeKind::Tree && row.expanded => DropPlan {
                    parent: row.id,
                    index: 0,
                    highlight: None,
                    line: Some(Line::Below(ix)),
                    expand: None,
                },
                Zone::After => DropPlan {
                    parent,
                    index: pos + 1,
                    highlight: None,
                    line: Some(Line::Below(ix)),
                    expand: None,
                },
                Zone::Before => DropPlan {
                    parent,
                    index: pos,
                    highlight: None,
                    line: Some(Line::Above(ix)),
                    expand: None,
                },
            }
        }
    };
    if dragged
        .iter()
        .any(|d| *d == root || tree.is_within(plan.parent, *d))
    {
        return DropOutcome::Refused(REFUSE_OWN_CHILD);
    }
    DropOutcome::Allowed(plan)
}

/// Alle Einträge in Baumreihenfolge (Tiefensuche, Wurzel ausgenommen).
pub fn tree_order(tree: &NoteTree) -> Vec<EntryId> {
    fn walk(t: &NoteTree, id: EntryId, out: &mut Vec<EntryId>) {
        for &c in t.children(id) {
            out.push(c);
            walk(t, c, out);
        }
    }
    let mut out = Vec::new();
    walk(tree, tree.root_id(), &mut out);
    out
}

/// Auswahl ohne Einträge, deren Ordner ohnehin mitgeht, in Baumreihenfolge.
pub fn top_level(tree: &NoteTree, ids: &[EntryId]) -> Vec<EntryId> {
    let order: HashMap<EntryId, usize> = tree_order(tree)
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    let mut keep: Vec<EntryId> = ids
        .iter()
        .copied()
        .filter(|id| order.contains_key(id))
        .filter(|id| {
            !ids.iter()
                .any(|other| other != id && tree.is_within(*id, *other))
        })
        .collect();
    keep.sort_by_key(|id| order[id]);
    keep.dedup();
    keep
}

/// Wo ein verschobener Eintrag vorher stand, um ihn zurückzulegen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveRecord {
    pub path_after: PathBuf,
    pub old_parent_dir: PathBuf,
    pub old_index: usize,
    /// Dateiname vor dem Verschieben (bei Kollision heißt die Datei danach anders).
    pub original_name: String,
}

/// Ein Undo-Schritt für eine ganze Verschiebung.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoveUndo {
    pub records: Vec<MoveRecord>,
}

impl MoveUndo {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }
}

/// Ergebnis einer Verschiebung: was geschehen ist und ein eventueller Fehler.
#[derive(Debug, Default)]
pub struct MoveOutcome {
    pub undo: MoveUndo,
    /// Einträge, die wegen einer Kollision umbenannt abgelegt wurden:
    /// (ursprünglicher Name, neuer Name), jeweils ohne `.md`.
    pub renamed: Vec<(String, String)>,
    pub error: Option<String>,
}

/// Verschiebt `ids` (Reihenfolge bleibt) unter `parent` an Position `index`
/// (bezogen auf die Kinder vor dem Verschieben; `usize::MAX` hängt an). Nichts
/// wird überschrieben: bei Namenskollision vergibt `NoteTree::move_to` eine
/// Nummer. Liegt alles schon an der Zielstelle, geschieht nichts.
pub fn apply_move(
    tree: &mut NoteTree,
    ids: &[EntryId],
    parent: EntryId,
    index: usize,
) -> MoveOutcome {
    let ids = top_level(tree, ids);
    let mut out = MoveOutcome::default();
    if ids.is_empty() {
        return out;
    }
    if ids
        .iter()
        .any(|id| *id == tree.root_id() || tree.is_within(parent, *id))
    {
        out.error = Some(REFUSE_OWN_CHILD.to_string());
        return out;
    }
    // Position nach Herausnehmen der bewegten Geschwister.
    let sibs = tree.children(parent).to_vec();
    let before = index.min(sibs.len());
    let adjusted = before - sibs[..before].iter().filter(|c| ids.contains(c)).count();
    let all_here = ids.iter().all(|id| tree.parent(*id) == Some(parent));
    if all_here {
        let mut new_order: Vec<EntryId> =
            sibs.iter().copied().filter(|c| !ids.contains(c)).collect();
        for (k, id) in ids.iter().enumerate() {
            new_order.insert((adjusted + k).min(new_order.len()), *id);
        }
        if new_order == sibs {
            return out;
        }
    }
    for (k, id) in ids.iter().enumerate() {
        let step = || -> Result<MoveRecord> {
            let old_parent = tree
                .parent(*id)
                .ok_or_else(|| anyhow!("Eintrag existiert nicht mehr"))?;
            let old_index = tree
                .children(old_parent)
                .iter()
                .position(|c| c == id)
                .unwrap_or(0);
            let old_parent_dir = tree
                .get(old_parent)
                .map(|e| e.path.clone())
                .ok_or_else(|| anyhow!("Ordner existiert nicht mehr"))?;
            Ok(MoveRecord {
                path_after: PathBuf::new(),
                old_parent_dir,
                old_index,
                original_name: tree
                    .get(*id)
                    .and_then(|e| e.path.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            })
        };
        let mut record = match step() {
            Ok(r) => r,
            Err(e) => {
                out.error = Some(e.to_string());
                break;
            }
        };
        let at = if index == usize::MAX {
            usize::MAX
        } else {
            adjusted + k
        };
        match tree.move_to(*id, parent, at) {
            Ok(()) => {
                record.path_after = tree.get(*id).map(|e| e.path.clone()).unwrap_or_default();
                let now = record
                    .path_after
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if now != record.original_name {
                    let stem = |n: &str| n.strip_suffix(".md").unwrap_or(n).to_string();
                    out.renamed.push((stem(&record.original_name), stem(&now)));
                }
                out.undo.records.push(record);
            }
            Err(e) => {
                out.error = Some(e.to_string());
                break;
            }
        }
    }
    out
}

/// Ergebnis von `undo_move`: was sich nicht zurücklegen ließ, bleibt in
/// `remaining` (in der ursprünglichen Reihenfolge) und wird in `failed` erklärt.
#[derive(Debug, Default)]
pub struct UndoResult {
    pub remaining: MoveUndo,
    pub failed: Vec<String>,
}

/// Legt eine Verschiebung zurück (in umgekehrter Reihenfolge). Ein
/// fehlgeschlagener Schritt hält die übrigen nicht auf. Ist der ursprüngliche
/// Dateiname wieder frei, bekommt der Eintrag ihn zurück.
pub fn undo_move(tree: &mut NoteTree, undo: &MoveUndo) -> UndoResult {
    let mut res = UndoResult::default();
    for r in undo.records.iter().rev() {
        let mut step = || -> Result<()> {
            let id = tree
                .find(&r.path_after)
                .ok_or_else(|| anyhow!("{} gibt es nicht mehr", r.path_after.display()))?;
            let parent = tree
                .find(&r.old_parent_dir)
                .ok_or_else(|| anyhow!("{} gibt es nicht mehr", r.old_parent_dir.display()))?;
            tree.move_to(id, parent, r.old_index)?;
            // Namen zurückgeben, falls frei; sonst bleibt die Nummer.
            let _ = tree.restore_file_name(id, &r.original_name);
            Ok(())
        };
        if let Err(e) = step() {
            res.failed.push(e.to_string());
            res.remaining.records.push(r.clone());
        }
    }
    res.remaining.records.reverse();
    res
}

/// Verweil-Zeitgeber über einem zugeklappten Ordner. `update` meldet, wann ein
/// neuer Lauf beginnt (Zeiger wechselte den Ordner); `fire` nach Ablauf der
/// Zeit liefert den Ordner nur, wenn der Zeiger seither dort geblieben ist.
#[derive(Debug, Default)]
pub struct HoverTimer {
    target: Option<EntryId>,
    generation: u64,
}

impl HoverTimer {
    /// Neuer Zielordner (oder keiner). Gibt die Lauf-Nummer zurück, wenn ein
    /// neuer Zeitgeber gestartet werden muss.
    pub fn update(&mut self, folder: Option<EntryId>) -> Option<u64> {
        if folder == self.target {
            return None;
        }
        self.target = folder;
        self.generation += 1;
        folder.map(|_| self.generation)
    }

    /// Zeit abgelaufen für Lauf `generation`: der Ordner, der aufklappen soll.
    pub fn fire(&mut self, generation: u64) -> Option<EntryId> {
        if generation != self.generation {
            return None;
        }
        self.target.take()
    }

    pub fn clear(&mut self) {
        self.target = None;
        self.generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::outline::Outline;
    use crate::notes::storage::FolderTrash;
    use std::fs;

    /// Wurzel: Ordner „Alpha“ (Notizen „Eins“, „Zwei“; Ordner „Tief“),
    /// Ordner „Leer“, Notizen „Zeta“, „Eins“ (gleicher Name wie in Alpha).
    struct Fx {
        _d: tempfile::TempDir,
        tree: NoteTree,
        alpha: EntryId,
        leer: EntryId,
        zeta: EntryId,
        eins_root: EntryId,
        eins: EntryId,
        zwei: EntryId,
        tief: EntryId,
    }

    fn fx() -> Fx {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("n");
        fs::create_dir(&root).unwrap();
        let mut tree = NoteTree::load(&root)
            .unwrap()
            .with_trash(Box::new(FolderTrash {
                dir: d.path().join("t"),
            }));
        let r = tree.root_id();
        let alpha = tree.create(r, NodeKind::Tree, "Alpha").unwrap();
        let leer = tree.create(r, NodeKind::Tree, "Leer").unwrap();
        let zeta = tree.create(r, NodeKind::Node, "Zeta").unwrap();
        let eins_root = tree.create(r, NodeKind::Node, "Eins").unwrap();
        let eins = tree.create(alpha, NodeKind::Node, "Eins").unwrap();
        let zwei = tree.create(alpha, NodeKind::Node, "Zwei").unwrap();
        let tief = tree.create(alpha, NodeKind::Tree, "Tief").unwrap();
        Fx {
            _d: d,
            tree,
            alpha,
            leer,
            zeta,
            eins_root,
            eins,
            zwei,
            tief,
        }
    }

    fn titles(t: &NoteTree, id: EntryId) -> Vec<String> {
        t.children(id)
            .iter()
            .map(|c| t.get(*c).unwrap().title.clone())
            .collect()
    }

    fn rows(f: &Fx) -> Vec<Row> {
        let mut o = Outline::new();
        o.set_expanded(f.alpha, true);
        o.rows(&f.tree)
    }

    #[test]
    fn zones_split_folders_in_quarters_and_notes_in_halves() {
        assert_eq!(zone(NodeKind::Tree, 0.1), Zone::Before);
        assert_eq!(zone(NodeKind::Tree, 0.5), Zone::Into);
        assert_eq!(zone(NodeKind::Tree, 0.9), Zone::After);
        assert_eq!(zone(NodeKind::Node, 0.4), Zone::Before);
        assert_eq!(zone(NodeKind::Node, 0.6), Zone::After);
    }

    #[test]
    fn drag_note_onto_folder_moves_it() {
        let mut f = fx();
        let rows = rows(&f);
        let ix = rows.iter().position(|r| r.id == f.leer).unwrap();
        let DropOutcome::Allowed(plan) =
            plan_drop(&f.tree, &rows, Hover::Row { ix, frac: 0.5 }, &[f.zeta])
        else {
            panic!("erlaubt");
        };
        assert_eq!(plan.parent, f.leer);
        assert_eq!(plan.highlight, Some(f.leer));
        assert_eq!(
            plan.expand,
            Some(f.leer),
            "zugeklappt: Aufklappen nach Verweilen"
        );
        let out = apply_move(&mut f.tree, &[f.zeta], plan.parent, plan.index);
        assert!(out.error.is_none());
        assert_eq!(titles(&f.tree, f.leer), ["Zeta"]);
        assert!(f.tree.get(f.leer).unwrap().path.join("Zeta.md").exists());
        assert!(!f
            .tree
            .get(f.leer)
            .unwrap()
            .path
            .parent()
            .unwrap()
            .join("Zeta.md")
            .exists());
    }

    #[test]
    fn between_rows_gives_a_line_and_the_position() {
        let f = fx();
        let rows = rows(&f);
        let zwei_ix = rows.iter().position(|r| r.id == f.zwei).unwrap();
        let DropOutcome::Allowed(plan) = plan_drop(
            &f.tree,
            &rows,
            Hover::Row {
                ix: zwei_ix,
                frac: 0.2,
            },
            &[f.zeta],
        ) else {
            panic!()
        };
        assert_eq!((plan.parent, plan.index), (f.alpha, 2));
        assert_eq!(plan.line, Some(Line::Above(zwei_ix)));
        assert_eq!(plan.highlight, None);
        // unter einem aufgeklappten Ordner: als erstes Kind
        let alpha_ix = rows.iter().position(|r| r.id == f.alpha).unwrap();
        let DropOutcome::Allowed(plan) = plan_drop(
            &f.tree,
            &rows,
            Hover::Row {
                ix: alpha_ix,
                frac: 0.9,
            },
            &[f.zeta],
        ) else {
            panic!()
        };
        assert_eq!((plan.parent, plan.index), (f.alpha, 0));
        assert_eq!(plan.line, Some(Line::Below(alpha_ix)));
    }

    #[test]
    fn drop_on_empty_space_moves_into_the_root() {
        let mut f = fx();
        let rows = rows(&f);
        let DropOutcome::Allowed(plan) = plan_drop(&f.tree, &rows, Hover::Empty, &[f.zwei]) else {
            panic!()
        };
        assert_eq!(plan.parent, f.tree.root_id());
        let out = apply_move(&mut f.tree, &[f.zwei], plan.parent, plan.index);
        assert!(out.error.is_none());
        assert_eq!(titles(&f.tree, f.tree.root_id()).last().unwrap(), "Zwei");
        assert_eq!(titles(&f.tree, f.alpha), ["Tief", "Eins"]);
    }

    #[test]
    fn drag_folder_into_own_child_is_refused() {
        let mut f = fx();
        let rows = rows(&f);
        let tief_ix = rows.iter().position(|r| r.id == f.tief).unwrap();
        for hover in [
            Hover::Row {
                ix: tief_ix,
                frac: 0.5,
            },
            Hover::Row { ix: 0, frac: 0.5 },
        ] {
            assert_eq!(
                plan_drop(&f.tree, &rows, hover, &[f.alpha]),
                DropOutcome::Refused(REFUSE_OWN_CHILD),
                "{hover:?}"
            );
        }
        // auch über der eigenen Position zwischen den eigenen Kindern
        let eins_ix = rows.iter().position(|r| r.id == f.eins).unwrap();
        assert!(matches!(
            plan_drop(
                &f.tree,
                &rows,
                Hover::Row {
                    ix: eins_ix,
                    frac: 0.1
                },
                &[f.alpha]
            ),
            DropOutcome::Refused(_)
        ));
        let out = apply_move(&mut f.tree, &[f.alpha], f.tief, usize::MAX);
        assert!(out.error.is_some() && out.undo.is_empty());
        assert_eq!(titles(&f.tree, f.alpha), ["Tief", "Eins", "Zwei"]);
    }

    #[test]
    fn drop_on_name_collision_gets_numbered_name() {
        let mut f = fx();
        let alpha_dir = f.tree.get(f.alpha).unwrap().path.clone();
        fs::write(alpha_dir.join("Eins.md"), "ORIGINAL IN ALPHA").unwrap();
        let before = fs::read_to_string(alpha_dir.join("Eins.md")).unwrap();
        fs::write(
            f.tree.get(f.eins_root).unwrap().path.clone(),
            "AUS DER WURZEL",
        )
        .unwrap();
        let out = apply_move(&mut f.tree, &[f.eins_root], f.alpha, usize::MAX);
        assert!(out.error.is_none());
        assert_eq!(
            fs::read_to_string(alpha_dir.join("Eins.md")).unwrap(),
            before
        );
        let moved = fs::read_to_string(alpha_dir.join("Eins 2.md")).unwrap();
        assert!(moved.contains("AUS DER WURZEL"), "{moved}");
        assert_eq!(titles(&f.tree, f.alpha), ["Tief", "Eins", "Zwei", "Eins"]);
    }

    #[test]
    fn multi_select_drag_moves_all_and_keeps_their_order() {
        let mut f = fx();
        // Ordner samt Kind angewählt: das Kind geht mit dem Ordner, nicht doppelt.
        let out = apply_move(
            &mut f.tree,
            &[f.zeta, f.zwei, f.alpha, f.eins],
            f.leer,
            usize::MAX,
        );
        assert!(out.error.is_none(), "{:?}", out.error);
        assert_eq!(
            out.undo.len(),
            2,
            "Alpha (mit Kindern) und Zeta; Kinder nicht doppelt"
        );
        assert_eq!(titles(&f.tree, f.leer), ["Alpha", "Zeta"]);
        assert_eq!(titles(&f.tree, f.tree.root_id()), ["Leer", "Eins"]);
        let alpha = f.tree.children(f.leer)[0];
        assert_eq!(titles(&f.tree, alpha), ["Tief", "Eins", "Zwei"]);
    }

    #[test]
    fn multi_select_within_one_folder_reorders_together() {
        let mut f = fx();
        // Zeta und Eins (Wurzel) vor Alpha ziehen.
        let root = f.tree.root_id();
        let out = apply_move(&mut f.tree, &[f.zeta, f.eins_root], root, 0);
        assert!(out.error.is_none());
        assert_eq!(
            titles(&f.tree, f.tree.root_id()),
            ["Eins", "Zeta", "Alpha", "Leer"]
        );
    }

    #[test]
    fn dropping_where_it_already_is_changes_nothing() {
        let mut f = fx();
        let out = apply_move(&mut f.tree, &[f.eins], f.alpha, 1);
        assert!(out.undo.is_empty() && out.error.is_none());
        let out = apply_move(&mut f.tree, &[f.eins], f.alpha, 2);
        assert!(out.undo.is_empty(), "direkt dahinter ist dieselbe Stelle");
        assert_eq!(titles(&f.tree, f.alpha), ["Tief", "Eins", "Zwei"]);
    }

    #[test]
    fn move_is_undoable() {
        let mut f = fx();
        let root = f.tree.root_id();
        let before_root = titles(&f.tree, root);
        let out = apply_move(&mut f.tree, &[f.zeta, f.alpha], f.leer, usize::MAX);
        assert!(out.error.is_none());
        assert_ne!(titles(&f.tree, root), before_root);
        assert!(undo_move(&mut f.tree, &out.undo).failed.is_empty());
        assert_eq!(titles(&f.tree, root), before_root);
        assert!(titles(&f.tree, f.leer).is_empty());
        let alpha = f.tree.find(&f.tree.root().join("Alpha")).unwrap();
        assert_eq!(titles(&f.tree, alpha), ["Tief", "Eins", "Zwei"]);
    }

    #[test]
    fn undo_restores_the_old_position_among_siblings() {
        let mut f = fx();
        let root = f.tree.root_id();
        let out = apply_move(&mut f.tree, &[f.leer], f.alpha, usize::MAX);
        assert!(out.error.is_none());
        assert_eq!(titles(&f.tree, root), ["Alpha", "Eins", "Zeta"]);
        assert!(undo_move(&mut f.tree, &out.undo).failed.is_empty());
        assert_eq!(titles(&f.tree, root), ["Alpha", "Leer", "Eins", "Zeta"]);
    }

    #[test]
    fn undo_after_a_collision_restores_the_original_name_when_free() {
        let mut f = fx();
        let alpha_dir = f.tree.get(f.alpha).unwrap().path.clone();
        let out = apply_move(&mut f.tree, &[f.eins_root], f.alpha, usize::MAX);
        assert_eq!(out.renamed, [("Eins".to_string(), "Eins 2".to_string())]);
        assert!(alpha_dir.join("Eins 2.md").exists());
        let res = undo_move(&mut f.tree, &out.undo);
        assert!(res.failed.is_empty());
        assert!(f.tree.root().join("Eins.md").exists(), "Name zurück");
        assert!(!alpha_dir.join("Eins 2.md").exists());
        assert!(
            alpha_dir.join("Eins.md").exists(),
            "das Original in Alpha bleibt"
        );
        // Ist der alte Name inzwischen belegt, bleibt die Nummer.
        let out = apply_move(&mut f.tree, &[f.zeta], f.alpha, usize::MAX);
        assert!(out.renamed.is_empty());
        let out2 = apply_move(&mut f.tree, &[f.eins_root], f.alpha, usize::MAX);
        assert_eq!(out2.renamed.len(), 1);
        fs::write(f.tree.root().join("Eins.md"), "NEU BELEGT").unwrap();
        f.tree.refresh().unwrap();
        let res = undo_move(&mut f.tree, &out2.undo);
        assert!(res.failed.is_empty(), "{:?}", res.failed);
        assert_eq!(
            fs::read_to_string(f.tree.root().join("Eins.md")).unwrap(),
            "NEU BELEGT",
            "nichts überschrieben"
        );
        assert!(f.tree.root().join("Eins 2.md").exists());
    }

    #[test]
    fn a_partial_undo_failure_keeps_the_remaining_records() {
        let mut f = fx();
        let out = apply_move(&mut f.tree, &[f.zeta, f.eins_root], f.leer, usize::MAX);
        assert_eq!(out.undo.len(), 2);
        // Ein Eintrag verschwindet von außen.
        let gone = f.tree.get(f.zeta).unwrap().path.clone();
        fs::remove_file(&gone).unwrap();
        f.tree.refresh().unwrap();
        let res = undo_move(&mut f.tree, &out.undo);
        assert_eq!(res.failed.len(), 1);
        assert_eq!(res.remaining.len(), 1);
        assert_eq!(res.remaining.records[0].path_after, gone);
        assert!(
            f.tree.root().join("Eins.md").exists(),
            "der andere wurde zurückgelegt"
        );
    }

    #[test]
    fn moves_report_old_and_new_paths_for_open_tabs() {
        // Der Baum meldet Pfadänderungen über all_paths(); die Seitenleiste
        // leitet daraus PathsMoved ab (siehe Tests der Seitenleiste).
        let mut f = fx();
        let before = f.tree.all_paths();
        let old = f.tree.get(f.zeta).unwrap().path.clone();
        apply_move(&mut f.tree, &[f.zeta], f.leer, usize::MAX);
        let new = f.tree.get(f.zeta).unwrap().path.clone();
        assert_ne!(old, new);
        assert!(before.iter().any(|(id, p)| *id == f.zeta && *p == old));
    }

    #[test]
    fn hover_expands_folder_after_delay() {
        let mut t = HoverTimer::default();
        let a = fx().alpha;
        let gen = t.update(Some(a)).expect("neuer Lauf");
        assert_eq!(
            t.update(Some(a)),
            None,
            "Weiterverweilen startet nichts neu"
        );
        assert_eq!(HOVER_EXPAND, Duration::from_millis(600));
        assert_eq!(t.fire(gen), Some(a));
        assert_eq!(t.fire(gen), None, "nur einmal");
        // Zeiger geht weg, bevor die Zeit um ist: nichts passiert.
        let gen = t.update(Some(a)).unwrap();
        t.update(None);
        assert_eq!(t.fire(gen), None);
        let gen = t.update(Some(a)).unwrap();
        t.clear();
        assert_eq!(t.fire(gen), None);
    }
}
