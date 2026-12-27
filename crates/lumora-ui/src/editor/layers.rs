//! Layer reuse for one editor and its document. Keep the cache in paint
//! order so a drag only compares corresponding entries, without id searches.

use std::collections::HashMap;

use lumora_core::annotate::{Annotation, AnnotationId, Document, Shape};

pub(super) struct Cached<L> {
    pub item: Annotation,
    pub step: Option<u32>,
    pub layer: L,
}

pub(super) struct Layers<L> {
    entries: Vec<Cached<L>>,
    revision: Option<u64>,
    text_scale: f64,
    editing: Option<AnnotationId>,
}

impl<L> Layers<L> {
    pub fn new() -> Self {
        Self { entries: Vec::new(), revision: None, text_scale: 0.0, editing: None }
    }

    pub fn entries(&self) -> &[Cached<L>] {
        &self.entries
    }

    /// Returns whether the native sublayer array needs replacing. Editing
    /// text can hide or reveal a layer without changing the document.
    pub fn sync(
        &mut self,
        doc: &Document,
        text_scale: f64,
        editing: Option<AnnotationId>,
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
        mut hide: impl FnMut(&L, bool),
    ) -> bool {
        let mut changed = false;
        let rescaled = text_scale != self.text_scale;
        if self.revision != Some(doc.revision()) || rescaled {
            let mut moved = HashMap::new();
            let len = doc.items().len();
            changed = self.entries.len() != len;
            self.entries.reserve(len.saturating_sub(self.entries.len()));
            for (i, (item, step)) in doc.items_with_steps().enumerate() {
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
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::annotate::Style;
    use lumora_core::{Point, Rect, Size};
    use std::cell::Cell;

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
            assert_eq!(actual, changed);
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
            assert_eq!(actual, changed);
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
            assert!(cache.sync(
                doc,
                1.0,
                None,
                |_, step| {
                    built += 1;
                    (built, step.unwrap())
                },
                |_, _| panic!("no text edit"),
            ));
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
