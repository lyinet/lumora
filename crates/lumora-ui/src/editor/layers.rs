//! Layer reuse for one editor and its document. Keep the cache in paint
//! order so a drag can address the edited layer by index.

use std::collections::HashMap;

use lumora_core::annotate::{document::LayerEdit, Annotation, AnnotationId, Document, Shape};

pub(super) struct Cached<L> {
    pub item: Annotation,
    pub step: Option<u32>,
    pub layer: L,
}

pub(super) enum LayerUpdate<L> {
    Unchanged,
    Insert {
        index: u32,
    },
    /// Keep the child alive until it is detached from its parent.
    Remove {
        old: L,
    },
    /// Keep the previous layer alive until its native parent replaces it.
    Replace {
        index: usize,
        old: L,
    },
    /// Reinsert the existing child at its final Core Animation index.
    Move {
        index: u32,
    },
    Reload,
}

pub(super) struct Layers<L> {
    entries: Vec<Cached<L>>,
    badge_count: u32,
    // Remains an upper bound after a removal. Restoring that same id or
    // adding a newer one cannot change any surviving badge's number.
    badge_id_bound: AnnotationId,
    revision: Option<u64>,
    text_scale: f64,
    editing: Option<AnnotationId>,
}

impl<L> Layers<L> {
    pub fn new() -> Self {
        Self { entries: Vec::new(), badge_count: 0, badge_id_bound: 0, revision: None, text_scale: 0.0, editing: None }
    }

    pub fn entries(&self) -> &[Cached<L>] {
        &self.entries
    }

    fn single_edit(&self, doc: &Document, text_scale: f64, editing: Option<AnnotationId>) -> Option<LayerEdit> {
        if text_scale != self.text_scale || editing != self.editing {
            return None;
        }
        let edit = doc.layer_edit_since(self.revision?)?;
        let len = self.entries.len();
        let expected = match edit {
            LayerEdit::Insert(_) => len + 1,
            LayerEdit::Remove { .. } => len.checked_sub(1)?,
            _ => len,
        };
        (doc.items().len() == expected).then_some(edit)
    }

    /// Apply an isolated edit without constructing a new sublayer array.
    pub fn sync(
        &mut self,
        doc: &Document,
        text_scale: f64,
        editing: Option<AnnotationId>,
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
        mut hide: impl FnMut(&L, bool),
    ) -> LayerUpdate<L> {
        let index = match self.single_edit(doc, text_scale, editing) {
            Some(LayerEdit::Insert(index)) if u32::try_from(index).is_ok() => {
                let item = &doc.items()[index];
                let step = if matches!(item.shape, Shape::Step { .. }) {
                    if self.badge_count != 0 && item.id < self.badge_id_bound {
                        return self.sync_all(doc, text_scale, editing, build, hide);
                    }
                    self.badge_id_bound = item.id;
                    self.badge_count += 1;
                    Some(self.badge_count)
                } else {
                    None
                };
                let layer = build(item, step);
                if editing == Some(item.id) {
                    hide(&layer, true);
                }
                self.entries.insert(index, Cached { item: item.clone(), step, layer });
                self.revision = Some(doc.revision());
                return LayerUpdate::Insert { index: index as u32 };
            }
            Some(LayerEdit::Remove { index, id }) => {
                let entry = &self.entries[index];
                if entry.item.id != id || entry.step.is_some_and(|n| n != self.badge_count) {
                    return self.sync_all(doc, text_scale, editing, build, hide);
                }
                if entry.step.is_some() {
                    self.badge_count -= 1;
                }
                let old = self.entries.remove(index).layer;
                self.revision = Some(doc.revision());
                return LayerUpdate::Remove { old };
            }
            Some(LayerEdit::Reorder { from, to })
                if self.entries[from].item.id == doc.items()[to].id && u32::try_from(to).is_ok() =>
            {
                // Numbers follow creation order. The same native child also
                // keeps its hidden state when moved during text editing.
                if from < to {
                    self.entries[from..=to].rotate_left(1);
                } else {
                    self.entries[to..=from].rotate_right(1);
                }
                self.revision = Some(doc.revision());
                return LayerUpdate::Move { index: to as u32 };
            }
            Some(LayerEdit::Replace(index)) => index,
            _ => return self.sync_all(doc, text_scale, editing, build, hide),
        };
        let item = &doc.items()[index];
        let cached = &mut self.entries[index];
        // Changing badge membership can renumber other layers.
        if cached.item.id != item.id || cached.step.is_some() != matches!(item.shape, Shape::Step { .. }) {
            return self.sync_all(doc, text_scale, editing, build, hide);
        }
        // Finishing a live drag may only record its undo step.
        if cached.item == *item {
            self.revision = Some(doc.revision());
            return LayerUpdate::Unchanged;
        }
        let layer = build(item, cached.step);
        if editing == Some(item.id) {
            hide(&layer, true);
        }
        cached.item = item.clone();
        self.revision = Some(doc.revision());
        LayerUpdate::Replace { index, old: std::mem::replace(&mut cached.layer, layer) }
    }

    /// Reconcile all entries after a structural change, scale change or
    /// missed revision. Text visibility is independent of the revision.
    pub fn sync_all(
        &mut self,
        doc: &Document,
        text_scale: f64,
        editing: Option<AnnotationId>,
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
        mut hide: impl FnMut(&L, bool),
    ) -> LayerUpdate<L> {
        let mut changed = false;
        let rescaled = text_scale != self.text_scale;
        if self.revision != Some(doc.revision()) || rescaled {
            let mut moved = HashMap::new();
            let len = doc.items().len();
            changed = self.entries.len() != len;
            self.entries.reserve(len.saturating_sub(self.entries.len()));
            self.badge_count = 0;
            self.badge_id_bound = 0;
            for (i, (item, step)) in doc.items_with_steps().enumerate() {
                // Steps arrive in paint order, which may differ from creation order.
                if let Some(number) = step {
                    if number > self.badge_count {
                        self.badge_count = number;
                        self.badge_id_bound = item.id;
                    }
                }
                if self.entries.get(i).is_some_and(|c| c.item.id != item.id) {
                    // An insertion, deletion or reorder: index only the displaced
                    // suffix. Appending and editing in place never need a map.
                    moved.extend(self.entries.drain(i..).map(|c| (c.item.id, c)));
                    changed = true;
                }
                if i == self.entries.len() {
                    if let Some(c) = moved.remove(&item.id) {
                        self.entries.push(c);
                    }
                }
                let needs_scale = rescaled && matches!(item.shape, Shape::Text { .. } | Shape::Step { .. });
                if !needs_scale && self.entries.get(i).is_some_and(|c| c.step == step && c.item == *item) {
                    continue;
                }
                let entry = Cached { item: item.clone(), step, layer: build(item, step) };
                if i == self.entries.len() {
                    self.entries.push(entry);
                } else {
                    self.entries[i] = entry;
                }
                changed = true;
            }
            self.entries.truncate(len);
            self.revision = Some(doc.revision());
            self.text_scale = text_scale;
        }

        if editing != self.editing || (changed && editing.is_some()) {
            for c in &self.entries {
                if Some(c.item.id) == editing || Some(c.item.id) == self.editing {
                    hide(&c.layer, Some(c.item.id) == editing);
                }
            }
            self.editing = editing;
        }
        if changed {
            LayerUpdate::Reload
        } else {
            LayerUpdate::Unchanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::annotate::Style;
    use lumora_core::{Point, Rect, Size};
    use std::cell::Cell;

    #[test]
    fn middle_removal_and_undo_preserve_siblings_and_hide_restored_text() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let line = Shape::Line { start: Point::ZERO, end: Point::new(10.0, 10.0) };
        let text = Shape::Text { origin: Point::ZERO, text: "A".into(), size: doc.size(), background: false };
        let ids = doc.add_many(vec![line.clone(), text, line], Style::default());
        let mut cache = Layers::new();
        let mut serial = 0;
        let mut sync = |doc: &Document, expected: &[usize]| {
            let update = cache.sync(
                doc,
                1.0,
                Some(ids[1]),
                |_, _| {
                    serial += 1;
                    (serial, Cell::new(false))
                },
                |layer, hide| layer.1.set(hide),
            );
            assert_eq!(cache.entries().len(), doc.items().len());
            assert_eq!(cache.entries().iter().map(|c| c.layer.0).collect::<Vec<_>>(), expected);
            for (c, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&c.item, item);
                assert_eq!(c.layer.1.get(), item.id == ids[1]);
            }
            update
        };
        assert!(matches!(sync(&doc, &[1, 2, 3]), LayerUpdate::Reload));
        assert!(doc.remove(ids[1]));
        assert!(matches!(sync(&doc, &[1, 3]), LayerUpdate::Remove { old: (2, _) }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, &[1, 4, 3]), LayerUpdate::Insert { index: 1 }));
        assert!(doc.redo());
        assert!(matches!(sync(&doc, &[1, 3]), LayerUpdate::Remove { old: (4, _) }));
        assert!(doc.undo());
        assert!(doc.update(ids[0], |item| item.style.opacity = 25));
        assert!(matches!(sync(&doc, &[5, 6, 3]), LayerUpdate::Reload));
    }

    #[test]
    fn only_the_newest_badge_can_be_spliced_without_renumbering() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let ids = doc.add_many(vec![badge.clone(); 2], Style::default());
        assert!(doc.send_to_back(ids[1]));
        let mut cache = Layers::new();
        let mut sync = |doc: &Document, scale| {
            let update = cache.sync(doc, scale, None, |_, step| step.unwrap(), |_, _| unreachable!());
            assert_eq!(cache.entries().len(), doc.items().len());
            for (c, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&c.item, item);
                assert_eq!(Some(c.layer), doc.step_number(item.id));
            }
            update
        };
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        let newest = doc.add(badge, Style::default());
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Insert { index: 2 }));
        assert!(doc.send_to_back(newest));
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Move { index: 0 }));
        assert!(doc.remove(newest));
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Remove { old: 3 }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Insert { index: 0 }));
        assert!(doc.remove(ids[0]));
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        assert!(doc.remove(newest));
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Reload));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Insert { index: 0 }));
        // Two consecutive removals leave a conservative upper bound. Undo
        // restores the smaller id first and must recover its correct rank.
        assert!(doc.remove(newest));
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Remove { old: 3 }));
        assert!(doc.remove(ids[1]));
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Remove { old: 2 }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Reload));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Insert { index: 0 }));
    }

    #[test]
    fn replacement_keeps_paint_position_and_creation_number() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let ids = doc.add_many(vec![badge.clone(); 3], Style::default());
        doc.send_to_back(ids[2]);
        let mut cache = Layers::new();
        let mut serial = 0;
        let mut sync = |doc: &Document, scale| {
            let update = cache.sync(
                doc,
                scale,
                None,
                |_, step| {
                    serial += 1;
                    (serial, step)
                },
                |_, _| unreachable!(),
            );
            for (cached, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&cached.item, item);
                assert_eq!(cached.layer.1, doc.step_number(item.id));
            }
            update
        };
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        doc.update(ids[0], |a| a.style.opacity = 45);
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Replace { index: 1, old: (2, Some(1)) }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Replace { index: 1, old: (4, Some(1)) }));
        assert!(doc.redo());
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Replace { index: 1, old: (5, Some(1)) }));
        doc.update(ids[0], |a| a.shape = Shape::Line { start: Point::ZERO, end: Point::new(1.0, 1.0) });
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        doc.update(ids[0], |a| a.shape = badge);
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        doc.update(ids[1], |a| a.style.opacity = 31);
        doc.update(ids[2], |a| a.style.opacity = 42);
        assert!(matches!(sync(&doc, 1.0), LayerUpdate::Reload));
        doc.update(ids[1], |a| a.style.opacity = 32);
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Reload));
    }

    #[test]
    fn reorder_moves_the_same_child_through_undo_and_redo() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let ids = doc.add_many(vec![Shape::Step { center: Point::ZERO }; 4], Style::default());
        let mut cache = Layers::new();
        cache.sync(&doc, 2.0, None, |_, step| step.unwrap(), |_, _| unreachable!());
        let mut check = |doc: &Document, index, order: [u32; 4]| {
            let update = cache.sync(doc, 2.0, None, |_, _| panic!("rebuilt child"), |_, _| unreachable!());
            assert!(matches!(update, LayerUpdate::Move { index: i } if i == index));
            for ((entry, item), number) in cache.entries().iter().zip(doc.items()).zip(order) {
                assert_eq!(&entry.item, item);
                assert_eq!(entry.layer, number);
                assert_eq!(entry.step, Some(number));
            }
        };
        assert!(doc.bring_to_front(ids[1]));
        check(&doc, 3, [1, 3, 4, 2]);
        assert!(doc.undo());
        check(&doc, 1, [1, 2, 3, 4]);
        assert!(doc.redo());
        check(&doc, 3, [1, 3, 4, 2]);
        assert!(doc.send_to_back(ids[1]));
        check(&doc, 0, [2, 1, 3, 4]);
        let update = cache.sync(&doc, 2.0, None, |_, _| unreachable!(), |_, _| unreachable!());
        assert!(matches!(update, LayerUpdate::Unchanged));
        assert!(doc.update(ids[0], |a| a.style.opacity = 45));
        let update = cache.sync(&doc, 2.0, None, |_, _| 5, |_, _| unreachable!());
        assert!(matches!(update, LayerUpdate::Replace { index: 1, old: 1 }));
    }

    #[test]
    fn reorder_reconciles_missed_edits_scale_and_visibility_changes() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let ids = doc.add_many(vec![text; 3], Style::default());
        let mut cache = Layers::new();
        let mut serial = 0;
        let mut check = |doc: &Document, scale, editing, expected: [usize; 3]| {
            let update = cache.sync(
                doc,
                scale,
                editing,
                |_, _| {
                    serial += 1;
                    (serial, Cell::new(false))
                },
                |layer, hidden| layer.1.set(hidden),
            );
            assert!(matches!(update, LayerUpdate::Reload));
            for ((entry, item), number) in cache.entries().iter().zip(doc.items()).zip(expected) {
                assert_eq!(&entry.item, item);
                assert_eq!(entry.layer.0, number);
                assert_eq!(entry.layer.1.get(), Some(item.id) == editing);
            }
        };
        check(&doc, 1.0, Some(ids[0]), [1, 2, 3]);
        assert!(doc.send_to_back(ids[1]));
        check(&doc, 1.0, Some(ids[1]), [2, 1, 3]);
        assert!(doc.bring_to_front(ids[1]));
        check(&doc, 2.0, Some(ids[1]), [4, 5, 6]);
        assert!(doc.update(ids[0], |a| a.style.opacity = 45));
        assert!(doc.send_to_back(ids[1]));
        check(&doc, 2.0, Some(ids[1]), [6, 7, 5]);
    }

    #[test]
    fn drag_reorder_and_undo_only_rebuild_stale_layers() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let style = Style::default();
        let first = doc.add(Shape::Step { center: Point::ZERO }, style);
        let line = doc.add(Shape::Line { start: Point::ZERO, end: Point::new(10.0, 10.0) }, style);
        let last = doc.add(Shape::Step { center: Point::new(50.0, 20.0) }, style);
        let mut cache = Layers::new();
        let mut serial = 0;
        let mut check = |doc: &Document, scale, changed, expected: &[usize]| {
            let actual = cache.sync(
                doc,
                scale,
                None,
                |_, _| {
                    serial += 1;
                    serial
                },
                |_, _| panic!("no text edit"),
            );
            assert_eq!(!matches!(actual, LayerUpdate::Unchanged), changed);
            assert_eq!(cache.entries().len(), doc.items().len());
            for (c, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&c.item, item);
                assert_eq!(c.step, doc.step_number(item.id));
            }
            assert_eq!(cache.entries().iter().map(|c| c.layer).collect::<Vec<_>>(), expected);
        };
        check(&doc, 1.0, true, &[1, 2, 3]);
        check(&doc, 1.0, false, &[1, 2, 3]);
        doc.set_crop(Some(Rect::new(2.0, 3.0, 40.0, 30.0)));
        check(&doc, 1.0, false, &[1, 2, 3]);
        let mut drag = doc.get(line).unwrap().clone();
        drag.shape = drag.shape.translated(1.0, 2.0);
        doc.set_untracked(drag);
        check(&doc, 1.0, true, &[1, 4, 3]);
        assert!(doc.send_to_back(last));
        check(&doc, 1.0, true, &[3, 1, 4]);
        assert!(doc.remove(first));
        check(&doc, 1.0, true, &[5, 4]);
        assert!(doc.undo());
        check(&doc, 1.0, true, &[6, 7, 4]);
        check(&doc, 2.0, true, &[8, 9, 4]);
        assert!(doc.redo());
        check(&doc, 2.0, true, &[10, 4]);
        assert!(doc.clear());
        check(&doc, 2.0, true, &[]);
    }

    #[test]
    fn text_visibility_is_independent_of_revision() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let a = doc.add(text.clone(), Style::default());
        let b = doc.add(text, Style::default());
        let mut cache = Layers::new();
        let mut check = |doc: &Document, editing, changed, expected| {
            let actual = cache.sync(doc, 2.0, editing, |_, _| Cell::new(false), Cell::set);
            assert_eq!(!matches!(actual, LayerUpdate::Unchanged), changed);
            let hidden = [cache.entries()[0].layer.get(), cache.entries()[1].layer.get()];
            assert_eq!(hidden, expected);
        };
        check(&doc, Some(a), true, [true, false]);
        check(&doc, Some(b), false, [false, true]);
        doc.send_to_back(b);
        check(&doc, Some(b), true, [true, false]);
        doc.update(b, |item| item.style.opacity = 60);
        check(&doc, Some(b), true, [true, false]);
        check(&doc, None, false, [false, false]);
    }

    #[test]
    fn same_length_reorder_reuses_only_unchanged_badges() {
        let mut doc = Document::new(Size::new(120.0, 80.0));
        let badge = Shape::Step { center: Point::ZERO };
        let ids = doc.add_many(vec![badge.clone(); 3], Style::default());
        let mut cache = Layers::new();
        let mut built = 0;
        let mut sync = |doc: &Document| {
            let update = cache.sync(
                doc,
                1.0,
                None,
                |_, step| {
                    built += 1;
                    (built, step.unwrap())
                },
                |_, _| panic!("no text edit"),
            );
            assert!(matches!(update, LayerUpdate::Reload));
            cache.entries().iter().map(|entry| entry.layer).collect::<Vec<_>>()
        };
        assert_eq!(sync(&doc), [(1, 1), (2, 2), (3, 3)]);
        // The first badge moves without changing its number. The last keeps
        // its position but changes number, so only the former can be reused.
        assert!(doc.remove(ids[1]));
        let new = doc.add(badge, Style::default());
        assert!(doc.send_to_back(new));
        assert_eq!(sync(&doc), [(4, 3), (1, 1), (5, 2)]);
    }
}
