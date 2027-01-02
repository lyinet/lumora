//! Layer reuse for one editor and its document. Keep the cache in paint
//! order so a drag can address the edited layer by index.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use lumora_core::annotate::{
    document::{LayerChanges, LayerEdit},
    Annotation, AnnotationId, Document, Shape,
};

pub(super) const MAX_REDACTIONS: usize = 32;

#[derive(Default)]
struct IdHasher(u64);

// This temporary table only matches generated annotation IDs during one
// reconciliation. A fixed integer mixer avoids general-purpose keyed hashing.
impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut value = 0u64;
        for &byte in bytes {
            value = value.rotate_left(8) ^ u64::from(byte);
        }
        self.write_u64(value);
    }

    fn write_u64(&mut self, value: u64) {
        let mut value = value;
        value ^= value >> 30;
        value = value.wrapping_mul(0xbf58476d1ce4e5b9);
        value ^= value >> 27;
        value = value.wrapping_mul(0x94d049bb133111eb);
        self.0 = value ^ (value >> 31);
    }
}

type MovedCache<L> = HashMap<AnnotationId, Cached<L>, BuildHasherDefault<IdHasher>>;

pub(super) struct Cached<L> {
    pub item: Annotation,
    pub step: Option<u32>,
    pub layer: L,
}

// Moving a layer or a contiguous block rotates the interval between
// its old and new positions. IDs identify children, not their contents.
// Verify the whole interval before moving anything so a failed match
// leaves the original cache intact for the general reconciliation.
fn align_rotation<L>(old: &mut [Cached<L>], new: &[Annotation]) -> bool {
    // Either block may be the shorter one. The first crossing gives
    // the only possible split because document IDs are unique.
    let Some(offset) = old.iter().zip(new).position(|(c, a)| c.item.id == new[0].id || a.id == old[0].item.id) else {
        return false;
    };
    let split = if old[offset].item.id == new[0].id { offset } else { old.len() - offset };
    let (left, right) = old.split_at(split);
    if !right.iter().chain(left).zip(new).all(|(c, a)| c.item.id == a.id) {
        return false;
    }
    old.rotate_left(split);
    true
}

// Map a paint index across one move. Swapping from and to maps it back.
fn after_move(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

pub(super) enum LayerUpdate<L> {
    Unchanged,
    Insert {
        index: u32,
    },
    /// Attach the new suffix in paint order.
    Append {
        start: usize,
    },
    /// Retain all detached children until their native parent is updated.
    RemoveTail {
        old: Vec<L>,
    },
    /// Detach the children in Layers::detached, keeping them for a possible redo.
    DetachRedactions,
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
    // Only the prefix is visible while a smart redaction undo awaits replay.
    detached_from: Option<usize>,
    badge_count: u32,
    // Remains an upper bound after a removal. Restoring that same id or
    // adding a newer one cannot change any surviving badge's number.
    badge_id_bound: AnnotationId,
    revision: Option<u64>,
    text_scale: f64,
    editing: Option<AnnotationId>,
    // A lookup hint only. Inserts, removals and moves can invalidate it.
    text_index: usize,
}

impl<L> Layers<L> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            detached_from: None,
            badge_count: 0,
            badge_id_bound: 0,
            revision: None,
            text_scale: 0.0,
            editing: None,
            text_index: 0,
        }
    }

    pub fn entries(&self) -> &[Cached<L>] {
        match self.detached_from {
            Some(start) => &self.entries[..start],
            None => &self.entries,
        }
    }

    pub fn detached(&self) -> &[Cached<L>] {
        match self.detached_from {
            Some(start) => &self.entries[start..],
            None => &[],
        }
    }

    pub fn discard_detached(&mut self) {
        if let Some(start) = self.detached_from.take() {
            self.entries.truncate(start);
        }
    }

    /// Called only when the cache and document already agree on paint order.
    fn text_layer(&mut self, doc: &Document, id: AnnotationId) -> Option<&L> {
        if !self.entries.get(self.text_index).is_some_and(|c| c.item.id == id) {
            self.text_index = doc.index_of(id)?;
        }
        Some(&self.entries[self.text_index].layer)
    }

    fn single_edit(&self, doc: &Document, changes: LayerChanges, editing: Option<AnnotationId>) -> Option<LayerEdit> {
        let LayerChanges::Single(edit) = changes else { return None };
        let len = self.entries.len();
        let expected = match edit {
            LayerEdit::Insert(_) => len + 1,
            LayerEdit::Remove { .. } => len.checked_sub(1)?,
            _ => len,
        };
        if editing != self.editing {
            // Closing an inline field can replace or delete its hidden child.
            // Otherwise a surviving layer may need its visibility updated.
            let (LayerEdit::Replace(index) | LayerEdit::Remove { index, .. }) = edit else { return None };
            if editing.is_some() || self.editing != Some(self.entries.get(index)?.item.id) {
                return None;
            }
        }
        (doc.items().len() == expected).then_some(edit)
    }

    /// Smart redaction appends several ordinary layers in one undo step.
    /// A suffix containing badges can change numbers in the prefix on
    /// replay. Only take the empty-canvas shortcut for redactions.
    fn sync_tail(
        &mut self,
        doc: &Document,
        build: &mut impl FnMut(&Annotation, Option<u32>) -> L,
        hide: &mut impl FnMut(&L, bool),
    ) -> Option<LayerUpdate<L>> {
        let start = doc.layer_tail_since(self.revision?)?;
        let len = doc.items().len();
        if start != self.entries.len() || start == len {
            return None;
        }
        let update = if start < len {
            let tail = &doc.items()[start..];
            if start == 0 {
                if len > MAX_REDACTIONS || !tail.iter().all(|a| matches!(a.shape, Shape::Redact { .. })) {
                    return None;
                }
            } else if tail.iter().any(|a| matches!(a.shape, Shape::Step { .. })) {
                return None;
            }
            self.entries.extend(tail.iter().map(|item| {
                let layer = build(item, None);
                if self.editing == Some(item.id) {
                    hide(&layer, true);
                }
                Cached { item: item.clone(), step: None, layer }
            }));
            LayerUpdate::Append { start }
        } else if self.editing.is_none()
            && start - len <= MAX_REDACTIONS
            && self.entries[len..].iter().all(|c| matches!(c.item.shape, Shape::Redact { .. }))
        {
            self.detached_from = Some(len);
            LayerUpdate::DetachRedactions
        } else {
            if len == 0 || self.entries[len..].iter().any(|c| c.step.is_some()) {
                return None;
            }
            LayerUpdate::RemoveTail { old: self.entries.drain(len..).map(|c| c.layer).collect() }
        };
        self.revision = Some(doc.revision());
        Some(update)
    }

    /// The badge being inserted or removed is absent from the cache. Its
    /// rank is one plus the number of older badges, regardless of paint order.
    /// Only newer badges change their displayed number.
    fn renumber_after(
        &mut self,
        id: AnnotationId,
        shift: impl Fn(u32) -> u32,
        build: &mut impl FnMut(&Annotation, Option<u32>) -> L,
        hide: &mut impl FnMut(&L, bool),
    ) -> u32 {
        let mut rank = 1;
        for entry in &mut self.entries {
            let Some(number) = entry.step else { continue };
            if entry.item.id < id {
                rank += 1;
                continue;
            }
            entry.step = Some(shift(number));
            entry.layer = build(&entry.item, entry.step);
            if self.editing == Some(entry.item.id) {
                hide(&entry.layer, true);
            }
        }
        rank
    }

    // A new command can append the same number of different items. Require
    // both an unchanged prefix and an exact suffix match, including ids.
    fn can_restore(&self, doc: &Document, start: usize) -> bool {
        self.revision.and_then(|rev| doc.layer_tail_since(rev)) == Some(start)
            && doc.items().len() == self.entries.len()
            && self.entries[start..].iter().zip(&doc.items()[start..]).all(|(c, item)| c.item == *item)
    }

    fn move_layer(&mut self, from: usize, to: usize) {
        if from < to {
            self.entries[from..=to].rotate_left(1);
        } else {
            self.entries[to..=from].rotate_right(1);
        }
    }

    /// A pair of moves can cancel, move one child twice, or rotate the
    /// same interval twice. Other moves still use the intermediate order.
    fn move_pair(&mut self, from: usize, to: usize, start: usize, end: usize) -> bool {
        if after_move(to, start, end) == from && after_move(start, to, from) == end {
            return false;
        }
        if to == start {
            self.move_layer(from, end);
        } else if from == start && to == end {
            if from < to {
                self.entries[from..=to].rotate_left(2);
            } else {
                self.entries[to..=from].rotate_right(2);
            }
        } else {
            self.move_layer(from, to);
            self.move_layer(start, end);
        }
        true
    }

    /// Check removals against the original cache, then put survivors in
    /// final paint order. Defer inserts so that new children and renumbered
    /// badges are built in that same order, including on undo.
    fn sync_splice_pair(
        &mut self,
        doc: &Document,
        edits: &[LayerEdit; 2],
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
    ) -> Option<bool> {
        use LayerEdit::{Insert, Remove, Reorder};
        let items = doc.items();
        let mut removed_badges = [None; 2];
        let mut removable = |i: usize, id| {
            let old = &self.entries[i];
            if old.item.id != id {
                return None;
            }
            if old.step.is_some() {
                removed_badges = [Some(id), removed_badges[0]];
            }
            Some(())
        };
        // For one removal and one insertion, keep the old slot until we
        // know whether badge numbering needs the survivor-only cache.
        let mut vacated = None;
        let inserted = match *edits {
            [Insert(i), Insert(j)] => {
                self.entries.reserve(2);
                if i < j {
                    [Some(i), Some(j)]
                } else {
                    [Some(j), Some(i + 1)]
                }
            }
            [Remove { index: i, id }, Remove { index: j, id: next }] => {
                removable(i, id)?;
                removable(j + usize::from(j >= i), next)?;
                self.entries.remove(i);
                self.entries.remove(j);
                [None, None]
            }
            [Insert(i), Remove { index: j, id }] => {
                if i == j {
                    return Some(false);
                }
                let old = j - usize::from(j > i);
                removable(old, id)?;
                vacated = Some(old);
                [Some(i - usize::from(i > j)), None]
            }
            [Remove { index, id }, Insert(i)] => {
                // Undo may restore exactly the same child. An ID alone is
                // insufficient because the new annotation can differ.
                if self.entries[index].item == items[i] {
                    if index == i {
                        return Some(false);
                    }
                    self.move_layer(index, i);
                    return Some(true);
                }
                removable(index, id)?;
                vacated = Some(index);
                [Some(i), None]
            }
            [Insert(i), Reorder { from, to }] => {
                let dest = after_move(i, from, to);
                if i != from {
                    // Omit the new child from both ends of the move.
                    self.move_layer(from - usize::from(from > i), to - usize::from(to > dest));
                }
                [Some(dest), None]
            }
            [Reorder { from, to }, Remove { index, id }] => {
                let old = after_move(index, to, from);
                removable(old, id)?;
                if index == to {
                    self.entries.remove(from);
                } else {
                    self.move_layer(from, to);
                    self.entries.remove(index);
                }
                [None, None]
            }
            [Remove { index, id }, Reorder { from, to }] => {
                removable(index, id)?;
                self.entries.remove(index);
                self.move_layer(from, to);
                [None, None]
            }
            [Reorder { from, to }, Insert(i)] => {
                self.move_layer(from, to);
                [Some(i), None]
            }
            _ => return None,
        };
        let added_badges = inserted.map(|index| {
            let item = &items[index?];
            matches!(item.shape, Shape::Step { .. }).then_some(item.id)
        });
        if removed_badges != [None; 2] || added_badges != [None; 2] {
            if let Some(index) = vacated {
                self.entries.remove(index);
            }
            self.sync_badge_splices(doc, inserted, removed_badges, added_badges, None, &mut build);
        } else {
            for i in inserted.into_iter().flatten() {
                let item = &items[i];
                let layer = build(item, None);
                let child = Cached { item: item.clone(), step: None, layer };
                if let Some(from) = vacated {
                    // Rotate only the affected interval, leaving the suffix in place.
                    self.move_layer(from, i);
                    self.entries[i] = child;
                } else {
                    self.entries.insert(i, child);
                }
            }
        }
        Some(true)
    }

    /// Visit the gaps between edited children in final paint order. A
    /// surviving badge changes rank only for older badges entering or
    /// leaving. A restyled badge can also change rank, so build it once.
    fn sync_badge_splices(
        &mut self,
        doc: &Document,
        rebuild: [Option<usize>; 2],
        removed: [Option<AnnotationId>; 2],
        added: [Option<AnnotationId>; 2],
        replaced: Option<usize>,
        build: &mut impl FnMut(&Annotation, Option<u32>) -> L,
    ) {
        let older =
            |ids: [Option<AnnotationId>; 2], id| ids.into_iter().flatten().filter(|&other| other < id).count() as u32;
        let mut count = added.into_iter().flatten().count() as u32;
        let mut newest = added.into_iter().flatten().max().unwrap_or(0);
        let mut rank = |id, n: u32| {
            count += 1;
            newest = newest.max(id);
            n - older(removed, id) + older(added, id)
        };
        let items = doc.items();
        let mut start = 0;
        for end in rebuild.into_iter().flatten().chain([items.len()]) {
            for entry in &mut self.entries[start..end] {
                let Some(n) = entry.step else { continue };
                let number = rank(entry.item.id, n);
                if number != n {
                    entry.step = Some(number);
                    entry.layer = build(&entry.item, entry.step);
                }
            }
            let Some(item) = items.get(end) else { break };
            if replaced == Some(end) {
                let entry = &mut self.entries[end];
                let step = entry.step.map(|n| rank(item.id, n));
                if entry.step != step || entry.item != *item {
                    *entry = Cached { item: item.clone(), step, layer: build(item, step) };
                }
            } else {
                let step = if !matches!(item.shape, Shape::Step { .. }) {
                    None
                } else if item.id >= self.badge_id_bound {
                    // Every surviving badge is older. Account for the other
                    // edit without searching the document for the new ID.
                    let survivors = self.badge_count - removed.into_iter().flatten().count() as u32;
                    Some(survivors + older(added, item.id) + 1)
                } else {
                    doc.step_number(item.id)
                };
                let layer = build(item, step);
                self.entries.insert(end, Cached { item: item.clone(), step, layer });
            }
            start = end + 1;
        }
        self.badge_count = count;
        self.badge_id_bound = newest;
    }

    /// Two edits between frames can still identify every stale child. Check
    /// replacements in the original and final orders before touching the cache.
    fn sync_pair(
        &mut self,
        doc: &Document,
        build: &mut impl FnMut(&Annotation, Option<u32>) -> L,
        hide: &mut impl FnMut(&L, bool),
    ) -> Option<LayerUpdate<L>> {
        use LayerEdit::{Reorder, Replace};
        let edits = doc.layer_edit_pair_since(self.revision?)?;
        let editing = self.editing;
        let make_layer = |item: &Annotation, step| {
            let layer = build(item, step);
            if editing == Some(item.id) {
                hide(&layer, true);
            }
            layer
        };
        let changed = match edits {
            [Reorder { from, to }, Reorder { from: start, to: end }] => self.move_pair(from, to, start, end),
            [Replace(_), _] | [_, Replace(_)] => self.sync_replace_pair(doc, &edits, make_layer)?,
            _ => self.sync_splice_pair(doc, &edits, make_layer)?,
        };
        self.revision = Some(doc.revision());
        Some(if changed { LayerUpdate::Reload } else { LayerUpdate::Unchanged })
    }

    fn sync_replace_pair(
        &mut self,
        doc: &Document,
        edits: &[LayerEdit; 2],
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
    ) -> Option<bool> {
        use LayerEdit::{Insert, Remove, Reorder, Replace};
        // Each pair maps the original cache index to the final paint index.
        // A replacement of an inserted or removed child has no survivor.
        let replacements = match *edits {
            [Replace(i), Replace(j)] => {
                let (a, b) = (i.min(j), i.max(j));
                [Some((a, a)), (a != b).then_some((b, b))]
            }
            [Replace(i), Reorder { from, to }] => [Some((i, after_move(i, from, to))), None],
            [Reorder { from, to }, Replace(i)] => [Some((after_move(i, to, from), i)), None],
            [Replace(i), Remove { index, .. }] => [(i != index).then_some((i, i - usize::from(i > index))), None],
            [Remove { index, .. }, Replace(i)] => [Some((i + usize::from(i >= index), i)), None],
            [Replace(i), Insert(index)] => [Some((i, i + usize::from(i >= index))), None],
            [Insert(index), Replace(i)] => [(i != index).then_some((i - usize::from(i > index), i)), None],
            _ => return None,
        };
        for (before, after) in replacements.into_iter().flatten() {
            let cached = &self.entries[before];
            let item = &doc.items()[after];
            if cached.item.id != item.id || cached.step.is_some() != matches!(item.shape, Shape::Step { .. }) {
                return None;
            }
        }
        let mut rebuild = replacements.map(|pair| pair.map(|(_, index)| index));
        let mut inserted = None;
        // At most one edit can alter paint order in a replacement pair.
        let other = if matches!(edits[0], Replace(_)) { edits[1] } else { edits[0] };
        let mut changed = !matches!(other, Replace(_));
        match other {
            Replace(_) => {}
            Reorder { from, to } => self.move_layer(from, to),
            Remove { index, id } => {
                let old = &self.entries[index];
                if old.item.id != id {
                    return None;
                }
                if self.entries.remove(index).step.is_some() {
                    self.sync_badge_splices(doc, rebuild, [Some(id), None], [None; 2], rebuild[0], &mut build);
                    return Some(true);
                }
            }
            Insert(index) => {
                let replaced = rebuild[0];
                // Build the new child in paint order with the one possible
                // replacement. Higher indices become valid after insertion.
                if replaced.is_some_and(|i| i < index) {
                    rebuild[1] = Some(index);
                } else {
                    rebuild = [Some(index), replaced];
                }
                let item = &doc.items()[index];
                if matches!(item.shape, Shape::Step { .. }) {
                    self.sync_badge_splices(doc, rebuild, [None; 2], [Some(item.id), None], replaced, &mut build);
                    return Some(true);
                }
                inserted = Some(index);
            }
        }
        for index in rebuild.into_iter().flatten() {
            let item = &doc.items()[index];
            let new = inserted == Some(index);
            if !new && self.entries[index].item == *item {
                continue;
            }
            let step = if new { None } else { self.entries[index].step };
            let layer = build(item, step);
            let child = Cached { item: item.clone(), step, layer };
            if new {
                self.entries.insert(index, child);
            } else {
                self.entries[index] = child;
            }
            changed = true;
        }
        Some(changed)
    }

    /// Apply an isolated edit. Renumbering multiple children still requires
    /// a new sublayer array, but no full reconciliation.
    pub fn sync(
        &mut self,
        doc: &Document,
        text_scale: f64,
        editing: Option<AnnotationId>,
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
        hide: impl FnMut(&L, bool),
    ) -> LayerUpdate<L> {
        // Most pointer events either leave the stroke alone or append one
        // sample. Neither needs the general edit and reconciliation machinery.
        if self.text_scale == text_scale && self.editing == editing {
            if self.revision == Some(doc.revision()) {
                return LayerUpdate::Unchanged;
            }
            if let Some(update) = self.append_sample(doc, &mut build) {
                return update;
            }
        }
        self.sync_edits(doc, text_scale, editing, build, hide)
    }

    // Only stroke_append_since guarantees an unchanged prefix and style.
    // Snaps, skipped frames and other replacements use sync_edits.
    fn append_sample(
        &mut self,
        doc: &Document,
        build: &mut impl FnMut(&Annotation, Option<u32>) -> L,
    ) -> Option<LayerUpdate<L>> {
        let index = doc.stroke_append_since(self.revision?)?;
        if self.detached_from.is_some() || self.entries.len() != doc.items().len() {
            return None;
        }
        let item = &doc.items()[index];
        let cached = &mut self.entries[index];
        if cached.item.id != item.id || cached.step.is_some() || self.editing == Some(item.id) {
            return None;
        }
        match (&mut cached.item.shape, &item.shape) {
            (Shape::Pen { points: old }, Shape::Pen { points })
            | (Shape::Highlighter { points: old }, Shape::Highlighter { points })
                if old.len() + 1 == points.len() =>
            {
                let layer = build(item, None);
                // Avoid copying two large point buffers on the same drag.
                // If both grow together, give the cache 1/8 more than the
                // document's doubled capacity. Leave smaller copies alone.
                if old.len() == old.capacity()
                    && std::mem::size_of_val(old.as_slice()) >= 16 * 1024
                    && points.capacity() == old.len() * 2
                {
                    old.reserve_exact(old.len() + old.len() / 4);
                }
                old.push(points[old.len()]);
                self.revision = Some(doc.revision());
                Some(LayerUpdate::Replace { index, old: std::mem::replace(&mut cached.layer, layer) })
            }
            _ => None,
        }
    }

    fn sync_edits(
        &mut self,
        doc: &Document,
        text_scale: f64,
        editing: Option<AnnotationId>,
        mut build: impl FnMut(&Annotation, Option<u32>) -> L,
        mut hide: impl FnMut(&L, bool),
    ) -> LayerUpdate<L> {
        let changes = match self.revision {
            Some(rev) if self.text_scale == text_scale => doc.layer_changes_since(rev),
            _ => LayerChanges::Reconcile,
        };
        if changes == LayerChanges::Unchanged {
            // Keep the base for the next edit current after a crop or
            // the undo record for an already displayed gesture.
            self.revision = Some(doc.revision());
            // Opening or dismissing an unchanged field only affects visibility.
            if editing != self.editing {
                self.discard_detached();
                for id in [self.editing, editing].into_iter().flatten() {
                    if let Some(layer) = self.text_layer(doc, id) {
                        hide(layer, Some(id) == editing);
                    }
                }
                self.editing = editing;
            }
            return LayerUpdate::Unchanged;
        }

        if let Some(start) = self.detached_from {
            if self.text_scale == text_scale && editing.is_none() && self.can_restore(doc, start) {
                self.detached_from = None;
                self.revision = Some(doc.revision());
                return LayerUpdate::Append { start };
            }
            self.discard_detached();
        }

        let index = match self.single_edit(doc, changes, editing) {
            Some(LayerEdit::Insert(index)) if u32::try_from(index).is_ok() => {
                let item = &doc.items()[index];
                let step = if matches!(item.shape, Shape::Step { .. }) {
                    let rank = if self.badge_count != 0 && item.id < self.badge_id_bound {
                        self.renumber_after(item.id, |n| n + 1, &mut build, &mut hide)
                    } else {
                        self.badge_count + 1
                    };
                    self.badge_count += 1;
                    if rank == self.badge_count {
                        self.badge_id_bound = item.id;
                    }
                    Some(rank)
                } else {
                    None
                };
                let layer = build(item, step);
                if editing == Some(item.id) {
                    hide(&layer, true);
                }
                self.entries.insert(index, Cached { item: item.clone(), step, layer });
                self.revision = Some(doc.revision());
                if step.is_some_and(|n| n != self.badge_count) {
                    return LayerUpdate::Reload;
                }
                return LayerUpdate::Insert { index: index as u32 };
            }
            Some(LayerEdit::Remove { index, id }) => {
                if self.entries[index].item.id != id {
                    return self.sync_all(doc, text_scale, editing, build, hide);
                }
                let entry = self.entries.remove(index);
                self.editing = editing;
                self.revision = Some(doc.revision());
                if let Some(number) = entry.step {
                    self.badge_count -= 1;
                    if number <= self.badge_count {
                        self.renumber_after(id, |n| n - 1, &mut build, &mut hide);
                        return LayerUpdate::Reload;
                    }
                }
                return LayerUpdate::Remove { old: entry.layer };
            }
            Some(LayerEdit::Reorder { from, to })
                if self.entries[from].item.id == doc.items()[to].id && u32::try_from(to).is_ok() =>
            {
                // Numbers follow creation order. The same native child also
                // keeps its hidden state when moved during text editing.
                self.move_layer(from, to);
                self.revision = Some(doc.revision());
                return LayerUpdate::Move { index: to as u32 };
            }
            Some(LayerEdit::Replace(index)) => index,
            _ => {
                if self.text_scale == text_scale && self.editing == editing {
                    if let Some(update) = self.sync_tail(doc, &mut build, &mut hide) {
                        return update;
                    }
                    if let Some(update) = self.sync_pair(doc, &mut build, &mut hide) {
                        return update;
                    }
                }
                return self.sync_all(doc, text_scale, editing, build, hide);
            }
        };
        let item = &doc.items()[index];
        let cached = &mut self.entries[index];
        // Changing badge membership can renumber other layers.
        if cached.item.id != item.id || cached.step.is_some() != matches!(item.shape, Shape::Step { .. }) {
            return self.sync_all(doc, text_scale, editing, build, hide);
        }
        let previous = self.editing;
        self.editing = editing;
        self.revision = Some(doc.revision());
        // Finishing a live drag may only record its undo step.
        if cached.item == *item {
            if previous != editing {
                hide(&cached.layer, false);
            }
            return LayerUpdate::Unchanged;
        }
        let layer = build(item, cached.step);
        if editing == Some(item.id) {
            hide(&layer, true);
        }
        cached.item = item.clone();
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
        self.discard_detached();
        let mut changed = false;
        let rescaled = text_scale != self.text_scale;
        if self.revision != Some(doc.revision()) || rescaled {
            let mut moved = MovedCache::default();
            let len = doc.items().len();
            changed = self.entries.len() != len;
            // Leave room for a first edit or a small batch on large documents.
            // Cap the extra slots at one redaction batch.
            if len > self.entries.capacity() {
                let spare = len.div_ceil(32).min(MAX_REDACTIONS);
                self.entries.reserve(len - self.entries.len() + spare);
            }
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
                    changed = true;
                    // The prefix already matched. Trim the common suffix by ID
                    // only, then keep checking content, scale and steps below.
                    let old = &mut self.entries[i..];
                    let new = &doc.items()[i..];
                    let common = old.iter().rev().zip(new.iter().rev()).take_while(|(c, a)| c.item.id == a.id).count();
                    match (old.len() - common, new.len() - common) {
                        (0, 1) => {
                            self.entries.insert(i, Cached { item: item.clone(), step, layer: build(item, step) });
                            continue;
                        }
                        (removed, 0) => {
                            self.entries.drain(i..i + removed);
                        }
                        (n, m) if n == m && align_rotation(&mut old[..n], &new[..m]) => {}
                        _ => moved.extend(self.entries.drain(i..).map(|c| (c.item.id, c))),
                    }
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
    use lumora_core::annotate::{RedactMode, Style};
    use lumora_core::{Point, Rect, Size};
    use std::cell::Cell;

    fn redaction(i: usize) -> Shape {
        let mode = if i % 2 == 0 { RedactMode::Pixelate } else { RedactMode::Blur };
        Shape::Redact { rect: Rect::new(i as f64, 5.0, 20.0, 10.0), mode }
    }

    #[test]
    fn redaction_replay_restores_the_same_children_in_paint_order() {
        for prefix in [0, 1] {
            for batch in [1, MAX_REDACTIONS] {
                let mut doc = Document::new(Size::new(160.0, 90.0));
                if prefix != 0 {
                    doc.add(Shape::Step { center: Point::ZERO }, Style::default());
                }
                let mut cache = Layers::new();
                let mut serial = 0;
                let mut sync = |cache: &mut Layers<usize>, doc: &Document| {
                    let update = cache.sync(
                        doc,
                        2.0,
                        None,
                        |_, _| {
                            serial += 1;
                            serial
                        },
                        |_, _| unreachable!(),
                    );
                    assert_eq!(cache.entries().len(), doc.items().len());
                    for (i, (entry, (item, step))) in cache.entries().iter().zip(doc.items_with_steps()).enumerate() {
                        assert_eq!((&entry.item, entry.step, entry.layer), (item, step, i + 1));
                    }
                    update
                };
                sync(&mut cache, &doc);
                doc.add_many((0..batch).map(redaction).collect(), Style::default());
                assert!(matches!(sync(&mut cache, &doc), LayerUpdate::Append { start } if start == prefix));
                for _ in 0..3 {
                    assert!(doc.undo());
                    assert!(matches!(sync(&mut cache, &doc), LayerUpdate::DetachRedactions));
                    assert!(matches!(sync(&mut cache, &doc), LayerUpdate::Unchanged));
                    assert!(cache.detached().iter().map(|c| c.layer).eq(prefix + 1..=prefix + batch));
                    assert!(doc.redo());
                    assert!(matches!(sync(&mut cache, &doc), LayerUpdate::Append { start } if start == prefix));
                    assert!(cache.detached().is_empty());
                }
                doc.add(Shape::Step { center: Point::ZERO }, Style::default());
                assert!(matches!(sync(&mut cache, &doc), LayerUpdate::Insert { .. }));
            }
        }
    }

    #[test]
    fn detached_redactions_are_discarded_when_replay_is_not_exact() {
        for case in ["branch", "missed", "scale", "editing", "discard", "full", "insert"] {
            let mut doc = Document::new(Size::new(160.0, 90.0));
            let style = Style::default();
            let id = doc.add(
                Shape::Text { origin: Point::ZERO, text: "x".into(), size: Size::new(30.0, 20.0), background: false },
                style,
            );
            let mut cache = Layers::new();
            let mut serial = 0;
            let mut build = |_: &Annotation, _: Option<u32>| {
                serial += 1;
                (serial, Cell::new(false))
            };
            let hide = |layer: &(usize, Cell<bool>), hidden| layer.1.set(hidden);
            cache.sync(&doc, 1.0, None, &mut build, hide);
            doc.add_many(vec![redaction(0), redaction(1)], style);
            cache.sync(&doc, 1.0, None, &mut build, hide);
            assert!(doc.undo());
            assert!(matches!(cache.sync(&doc, 1.0, None, &mut build, hide), LayerUpdate::DetachRedactions));
            match case {
                "branch" => {
                    doc.add_many(vec![redaction(0), redaction(1)], style);
                }
                "insert" => {
                    doc.add(redaction(1), style);
                }
                _ => {
                    if case == "discard" {
                        cache.discard_detached();
                    }
                    assert!(doc.redo());
                    if case == "missed" {
                        assert!(doc.update(id, |a| a.style.opacity = 30));
                    }
                }
            }
            let editing = (case == "editing").then_some(id);
            if case == "full" {
                cache.sync_all(&doc, 1.0, editing, build, hide);
            } else {
                let scale = if case == "scale" { 2.0 } else { 1.0 };
                cache.sync(&doc, scale, editing, build, hide);
            }
            assert!(cache.detached().is_empty());
            assert_eq!(cache.entries().len(), doc.items().len());
            for (entry, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&entry.item, item, "{case}");
                assert_eq!(entry.layer.1.get(), editing == Some(item.id));
                assert!(item.id == id || entry.layer.0 > 3, "{case}");
            }
        }
    }

    #[test]
    fn mixed_and_oversized_tails_release_their_layers() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let mut cache = Layers::new();
        let mut sync = |doc: &Document| cache.sync(doc, 1.0, None, |a, _| a.id, |_, _| unreachable!());
        sync(&doc);
        doc.add_many((0..=MAX_REDACTIONS).map(redaction).collect(), Style::default());
        assert!(matches!(sync(&doc), LayerUpdate::Reload));
        assert!(doc.undo());
        assert!(matches!(sync(&doc), LayerUpdate::Reload));
        doc.add(redaction(0), Style::default());
        sync(&doc);
        for shapes in [
            (0..=MAX_REDACTIONS).map(redaction).collect(),
            vec![redaction(0), Shape::Line { start: Point::ZERO, end: Point::new(4.0, 2.0) }],
        ] {
            let ids = doc.add_many(shapes, Style::default());
            assert!(matches!(sync(&doc), LayerUpdate::Append { start: 1 }));
            assert!(doc.undo());
            assert!(matches!(sync(&doc), LayerUpdate::RemoveTail { old } if old == ids));
        }
    }

    #[test]
    fn tail_updates_retain_siblings_and_restore_hidden_children() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text = Shape::Text { origin: Point::ZERO, text: "A".into(), size: doc.size(), background: false };
        let style = Style::default();
        let badge = Shape::Step { center: Point::ZERO };
        doc.add(badge.clone(), style);
        let field = doc.add(text.clone(), style);
        let mut cache = Layers::new();
        let mut built = 0;
        let mut sync = |doc: &Document, editing, serials: &[usize]| {
            let update = cache.sync(
                doc,
                1.0,
                editing,
                |_, _| {
                    built += 1;
                    (built, Cell::new(false))
                },
                |layer, hidden| layer.1.set(hidden),
            );
            assert_eq!(cache.entries().len(), doc.items().len());
            assert_eq!(cache.entries().len(), serials.len());
            for ((entry, (item, step)), serial) in cache.entries().iter().zip(doc.items_with_steps()).zip(serials) {
                assert_eq!((&entry.item, entry.step), (item, step));
                assert_eq!(entry.layer.0, *serial);
                assert_eq!(entry.layer.1.get(), editing == Some(item.id));
            }
            update
        };
        let prefix = Some(field);
        assert!(matches!(sync(&doc, prefix, &[1, 2]), LayerUpdate::Reload));
        let ids = doc.add_many(vec![text.clone(), text], style);
        assert!(matches!(sync(&doc, prefix, &[1, 2, 3, 4]), LayerUpdate::Append { start: 2 }));
        let tail = Some(ids[1]);
        assert!(matches!(sync(&doc, tail, &[1, 2, 3, 4]), LayerUpdate::Unchanged));
        assert!(doc.undo());
        let LayerUpdate::RemoveTail { old } = sync(&doc, tail, &[1, 2]) else { panic!("expected tail removal") };
        assert_eq!(old.len(), 2);
        assert_eq!((old[0].0, old[1].0), (3, 4));
        assert!(old[1].1.get());
        assert!(doc.redo());
        assert!(matches!(sync(&doc, tail, &[1, 2, 5, 6]), LayerUpdate::Append { start: 2 }));
        assert!(matches!(sync(&doc, None, &[1, 2, 5, 6]), LayerUpdate::Unchanged));
        doc.add(badge, style);
        assert!(matches!(sync(&doc, None, &[1, 2, 5, 6, 7]), LayerUpdate::Insert { index: 4 }));
    }

    #[test]
    fn tail_reconciles_badges_missed_edits_scale_and_visibility() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text = Shape::Text { origin: Point::ZERO, text: "A".into(), size: doc.size(), background: false };
        let style = Style::default();
        let id = doc.add(text.clone(), style);
        let mut cache = Layers::new();
        let mut reload = |doc: &Document, scale, editing| {
            let update = cache.sync(doc, scale, editing, |_, _| (scale, Cell::new(false)), |l, v| l.1.set(v));
            assert!(matches!(update, LayerUpdate::Reload));
            assert_eq!(cache.entries().len(), doc.items().len());
            for (entry, (item, step)) in cache.entries().iter().zip(doc.items_with_steps()) {
                assert_eq!((&entry.item, entry.step), (item, step));
                assert_eq!(entry.layer.0, scale);
                assert_eq!(entry.layer.1.get(), editing == Some(item.id));
            }
        };
        reload(&doc, 1.0, None);
        doc.add_many(vec![text.clone(), Shape::Step { center: Point::ZERO }], style);
        reload(&doc, 1.0, None);
        assert!(doc.undo());
        reload(&doc, 1.0, None);
        assert!(doc.update(id, |a| a.style.opacity = 42));
        doc.add_many(vec![text.clone()], style);
        reload(&doc, 1.0, None);
        doc.add_many(vec![text.clone()], style);
        reload(&doc, 2.0, None);
        doc.add_many(vec![text], style);
        reload(&doc, 2.0, Some(id));
        assert!(doc.clear());
        reload(&doc, 2.0, Some(id));
        assert!(doc.undo());
        reload(&doc, 2.0, Some(id));
    }

    #[test]
    fn first_append_to_a_loaded_document_keeps_cache_capacity() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let line = Shape::Line { start: Point::ZERO, end: Point::new(8.0, 9.0) };
        doc.add_many(vec![line.clone(); 32], Style::default());
        let mut cache = Layers::new();
        let build = |item: &Annotation, _| item.id;
        cache.sync(&doc, 1.0, None, build, |_, _| unreachable!());
        let capacity = cache.entries.capacity();
        let id = doc.add(line, Style::default());
        let update = cache.sync(&doc, 1.0, None, build, |_, _| unreachable!());
        assert!(matches!(update, LayerUpdate::Insert { index: 32 }));
        assert_eq!(cache.entries()[32].layer, id);
        assert_eq!(cache.entries.capacity(), capacity);
    }

    #[test]
    fn large_document_has_room_for_a_batch_without_reallocating() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        doc.add_many(vec![redaction(0); 1024], Style::default());
        let mut cache = Layers::new();
        let build = |item: &Annotation, _| item.id;
        cache.sync(&doc, 1.0, None, build, |_, _| unreachable!());
        let capacity = cache.entries.capacity();
        doc.add_many((0..MAX_REDACTIONS).map(redaction).collect(), Style::default());
        let update = cache.sync(&doc, 1.0, None, build, |_, _| unreachable!());
        assert!(matches!(update, LayerUpdate::Append { start: 1024 }));
        assert_eq!(cache.entries.capacity(), capacity);
    }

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
        // restores the smaller id first. No surviving badge needs a new number.
        assert!(doc.remove(newest));
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Remove { old: 3 }));
        assert!(doc.remove(ids[1]));
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Remove { old: 2 }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Insert { index: 0 }));
        assert!(doc.undo());
        assert!(matches!(sync(&doc, 2.0), LayerUpdate::Insert { index: 0 }));
    }

    #[test]
    fn renumber_by_creation_order_and_leave_editing_text_alone() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let text = Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: doc.size(), background: false };
        let ids = doc.add_many(vec![badge.clone(), badge.clone(), text, badge.clone(), badge], Style::default());
        assert!(doc.send_to_back(ids[4]));
        let mut cache = Layers::new();
        let mut sync = |doc: &Document, expected: &[AnnotationId], initial: bool| {
            let mut built = Vec::new();
            let update = cache.sync(
                doc,
                2.0,
                Some(ids[2]),
                |item, step| {
                    built.push(item.id);
                    (step, Cell::new(false))
                },
                |layer, hidden| {
                    assert!(initial, "unchanged text should keep its hidden layer");
                    layer.1.set(hidden);
                },
            );
            assert!(matches!(update, LayerUpdate::Reload));
            built.sort_unstable();
            assert_eq!(built, expected);
            assert_eq!(cache.entries().len(), doc.items().len());
            for (entry, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&entry.item, item);
                assert_eq!(entry.step, doc.step_number(item.id));
                assert_eq!(entry.layer.0, entry.step);
                assert_eq!(entry.layer.1.get(), item.id == ids[2]);
            }
        };
        sync(&doc, &ids, true);
        assert!(doc.remove(ids[1]));
        sync(&doc, &[ids[3], ids[4]], false);
        assert!(doc.undo());
        sync(&doc, &[ids[1], ids[3], ids[4]], false);
        assert!(doc.redo());
        sync(&doc, &[ids[3], ids[4]], false);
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

    // Serial numbers distinguish reused children from identical rebuilds.
    fn check_reloads() -> impl FnMut(&Document, f64, Option<AnnotationId>, &[usize]) {
        let mut cache = Layers::new();
        let mut serial = 0;
        move |doc, scale, editing, expected| {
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
            assert_eq!(cache.entries().len(), expected.len());
            for ((c, (item, step)), &number) in cache.entries().iter().zip(doc.items_with_steps()).zip(expected) {
                assert_eq!((&c.item, c.step, c.layer.0), (item, step, number));
                assert_eq!(c.layer.1.get(), editing == Some(item.id));
            }
            let badges = doc.items().iter().filter(|a| matches!(a.shape, Shape::Step { .. }));
            let newest = badges.clone().map(|a| a.id).max().unwrap_or(0);
            assert_eq!((cache.badge_count, cache.badge_id_bound), (badges.count() as u32, newest));
        }
    }

    #[test]
    fn reorder_reconciles_missed_edits_scale_and_visibility_changes() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let ids = doc.add_many(vec![text; 3], Style::default());
        let mut check = check_reloads();
        check(&doc, 1.0, Some(ids[0]), &[1, 2, 3]);
        assert!(doc.send_to_back(ids[1]));
        check(&doc, 1.0, Some(ids[1]), &[2, 1, 3]);
        assert!(doc.bring_to_front(ids[1]));
        check(&doc, 2.0, Some(ids[1]), &[4, 5, 6]);
        assert!(doc.update(ids[0], |a| a.style.opacity = 45));
        assert!(doc.send_to_back(ids[1]));
        check(&doc, 2.0, Some(ids[1]), &[6, 7, 5]);
    }

    #[test]
    fn paired_edits_rebuild_in_paint_order_and_keep_edited_text_hidden() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let ids = doc.add_many(vec![badge.clone(), redaction(1), text, badge.clone()], Style::default());
        let restyle = |doc: &mut Document, i: usize, opacity| doc.update(ids[i], |a| a.style.opacity = opacity);
        let mut check = check_reloads();
        let hidden = Some(ids[2]);
        check(&doc, 1.0, hidden, &[1, 2, 3, 4]);

        // The replaced child moves, then a different move crosses it.
        assert!(restyle(&mut doc, 2, 45) && doc.send_to_back(ids[2]));
        check(&doc, 1.0, hidden, &[5, 1, 2, 4]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[1, 2, 6, 4]);
        assert!(restyle(&mut doc, 1, 45) && doc.send_to_back(ids[3]));
        check(&doc, 1.0, hidden, &[4, 1, 7, 6]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[1, 8, 6, 4]);

        assert!(restyle(&mut doc, 2, 45) && restyle(&mut doc, 0, 45));
        check(&doc, 1.0, hidden, &[9, 8, 10, 4]);
        assert!(restyle(&mut doc, 2, 60) && restyle(&mut doc, 2, 75));
        check(&doc, 1.0, hidden, &[9, 8, 11, 4]);

        // Changing badge membership also invalidates an untouched sibling.
        assert!(doc.update(ids[1], |a| a.shape = badge) && doc.send_to_back(ids[3]));
        check(&doc, 1.0, hidden, &[12, 9, 13, 11]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[9, 14, 11, 15]);
    }

    #[test]
    fn pair_fast_path_matches_all_moves_and_replacements_on_four_layers() {
        use lumora_core::annotate::Command;

        // A diagonal entry replaces the item in place. Every other entry
        // moves it, including moves that cross or undo the previous one.
        let edits = (0..4).flat_map(|from| (0..4).map(move |to| (from, to)));
        for first in edits.clone() {
            for second in edits.clone() {
                let mut doc = Document::new(Size::new(160.0, 90.0));
                doc.add_many((0..4).map(redaction).collect(), Style::default());
                let original = doc.items().to_vec();
                let mut cache = Layers::new();
                let mut build = |a: &Annotation, _| (a.id, a.style.opacity);
                cache.sync(&doc, 1.0, None, &mut build, |_, _| unreachable!());
                for ((from, to), opacity) in [(first, 45), (second, 75)] {
                    let id = doc.items()[from].id;
                    if from == to {
                        assert!(doc.update(id, |a| a.style.opacity = opacity));
                    } else {
                        assert!(doc.execute(Command::Reorder { id, from, to }));
                    }
                }
                let update = cache.sync_pair(&doc, &mut build, &mut |_, _| unreachable!()).unwrap();
                assert_eq!(matches!(update, LayerUpdate::Unchanged), doc.items() == original);
                assert_eq!(cache.revision, Some(doc.revision()));
                for (c, a) in cache.entries().iter().zip(doc.items()) {
                    assert_eq!(&c.item, a);
                    assert_eq!(c.layer, (a.id, a.style.opacity));
                }
            }
        }
    }

    #[test]
    fn structural_and_style_pairs_reuse_survivors_and_build_in_paint_order() {
        use lumora_core::annotate::Command;

        fn edits(items: &[Annotation], id: AnnotationId) -> Vec<Command> {
            let mut edits = Vec::new();
            for (from, item) in items.iter().enumerate() {
                edits.push(Command::Delete { index: from, item: item.clone() });
                let mut after = item.clone();
                after.style.opacity = if item.style.opacity == 45 { 60 } else { 45 };
                edits.push(Command::Replace { before: item.clone(), after });
                for to in 0..items.len() {
                    if from != to {
                        edits.push(Command::Reorder { id: item.id, from, to });
                    }
                }
            }
            let shape = Shape::Text {
                origin: Point::ZERO,
                text: "Lumora".into(),
                size: Size::new(90.0, 20.0),
                background: false,
            };
            for index in 0..=items.len() {
                for shape in [shape.clone(), Shape::Step { center: Point::ZERO }] {
                    let item = Annotation { layer: Default::default(), id, shape, style: Style::default() };
                    edits.push(Command::Insert { index, item });
                }
            }
            edits
        }

        let size = Size::new(160.0, 90.0);
        let simple: Vec<_> = (0..3)
            .map(|i| Annotation {
                layer: Default::default(),
                id: i as u64,
                shape: redaction(i),
                style: Style::default(),
            })
            .collect();
        // Insertions 100 and 101 fall between badges in creation order.
        // Include ID zero and the case where both badges disappear.
        let mixed = [300, 32, 0, 200]
            .into_iter()
            .map(|id| Annotation {
                layer: Default::default(),
                id,
                shape: if id == 32 { redaction(0) } else { Shape::Step { center: Point::ZERO } },
                style: Style::default(),
            })
            .collect();
        let badges = [300, 0]
            .into_iter()
            .map(|id| Annotation {
                layer: Default::default(),
                id,
                shape: Shape::Step { center: Point::ZERO },
                style: Style::default(),
            })
            .collect();
        // Both inserted badges can also be newer than every survivor,
        // with the second insertion older than the first.
        let early = [20, 0]
            .into_iter()
            .map(|id| Annotation {
                layer: Default::default(),
                id,
                shape: Shape::Step { center: Point::ZERO },
                style: Style::default(),
            })
            .collect();
        for (items, second_id) in [(simple, 101), (mixed, 101), (badges, 101), (early, 99)] {
            let fresh = || Document::from_parts(size, items.clone(), None).unwrap();
            let original = fresh();
            for first in edits(original.items(), 100) {
                let mut middle = fresh();
                assert!(middle.execute(first.clone()));
                for second in edits(middle.items(), second_id) {
                    let mut doc = fresh();
                    let mut cache = Layers::new();
                    let mut serial = 0;
                    let mut build = |_: &Annotation, step| {
                        serial += 1;
                        (serial, Cell::new(false), step)
                    };
                    let mut hide = |layer: &(usize, Cell<bool>, Option<u32>), hidden| layer.1.set(hidden);
                    cache.sync(&doc, 1.0, Some(100), &mut build, &mut hide);
                    assert!(doc.execute(first.clone()) && doc.execute(second));
                    let update = cache.sync_pair(&doc, &mut build, &mut hide).unwrap();
                    assert_eq!(matches!(update, LayerUpdate::Unchanged), doc.items() == original.items());
                    assert_eq!(cache.revision, Some(doc.revision()));
                    assert_eq!(cache.entries().len(), doc.items().len());
                    let mut built = original.items().len();
                    for (c, (item, step)) in cache.entries().iter().zip(doc.items_with_steps()) {
                        let expected = match original.index_of(item.id) {
                            Some(i) if original.items()[i] == *item && original.step_number(item.id) == step => i + 1,
                            _ => {
                                built += 1;
                                built
                            }
                        };
                        assert_eq!(c.layer.2, step);
                        assert_eq!(
                            (&c.item, c.step, c.layer.0, c.layer.1.get()),
                            (item, step, expected, item.id == 100)
                        );
                    }
                    assert_eq!(serial, built);
                    assert_eq!(cache.badge_count + 1, doc.next_step_number());
                    let newest =
                        doc.items().iter().filter(|a| matches!(a.shape, Shape::Step { .. })).map(|a| a.id).max();
                    assert_eq!(cache.badge_id_bound, newest.unwrap_or(0));
                }
            }
        }
    }

    #[test]
    fn badge_and_style_edits_rebuild_hidden_text_and_renumbered_badges_once() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let ids = doc.add_many(vec![badge.clone(), text, badge.clone(), badge], Style::default());
        let mut check = check_reloads();
        let hidden = Some(ids[1]);
        check(&doc, 1.0, hidden, &[1, 2, 3, 4]);
        assert!(doc.update(ids[1], |a| a.style.opacity = 45) && doc.remove(ids[0]));
        check(&doc, 1.0, hidden, &[5, 6, 7]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[8, 9, 10, 11]);

        // The same surviving badge needs new content and a new number.
        assert!(doc.remove(ids[0]) && doc.update(ids[2], |a| a.style.opacity = 45));
        check(&doc, 1.0, hidden, &[9, 12, 13]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[14, 9, 15, 16]);
        assert!(doc.redo() && doc.redo());
        check(&doc, 1.0, hidden, &[9, 17, 18]);
    }

    #[test]
    fn paired_removal_and_insertion_keep_siblings_in_both_orders_and_on_undo() {
        use lumora_core::annotate::Command;

        for insert_first in [false, true] {
            for (from, to) in [(0, 2), (2, 0), (0, 0)] {
                let mut doc = Document::new(Size::new(160.0, 90.0));
                let badge = Shape::Step { center: Point::ZERO };
                let ids = doc.add_many(vec![redaction(0), badge, redaction(1), redaction(2)], Style::default());
                let mut check = check_reloads();
                check(&doc, 1.0, None, &[1, 2, 3, 4]);
                let item =
                    Annotation { layer: Default::default(), id: 100, shape: redaction(3), style: Style::default() };
                let index = to + usize::from(insert_first && from < to);
                let insert = Command::Insert { index, item };
                if insert_first {
                    assert!(doc.execute(insert) && doc.remove(ids[from]));
                } else {
                    assert!(doc.remove(ids[from]) && doc.execute(insert));
                }
                let mut expected = vec![1, 2, 3, 4];
                expected.remove(from);
                expected.insert(to, 5);
                check(&doc, 1.0, None, &expected);
                assert!(doc.undo() && doc.undo());
                let mut restored = [1, 2, 3, 4];
                restored[from] = 6;
                check(&doc, 1.0, None, &restored);
            }
        }
    }

    #[test]
    fn reinsertion_checks_content_even_when_the_id_matches() {
        use lumora_core::annotate::Command;

        let mut doc = Document::new(Size::new(160.0, 90.0));
        let ids = doc.add_many((0..3).map(redaction).collect(), Style::default());
        let mut item = doc.items()[1].clone();
        let mut check = check_reloads();
        check(&doc, 1.0, None, &[1, 2, 3]);
        assert!(doc.remove(ids[1]) && doc.execute(Command::Insert { index: 0, item: item.clone() }));
        check(&doc, 1.0, None, &[2, 1, 3]);
        item.style.opacity = 45;
        assert!(doc.remove(ids[1]) && doc.execute(Command::Insert { index: 0, item }));
        check(&doc, 1.0, None, &[4, 1, 3]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, None, &[5, 1, 3]);
    }

    #[test]
    fn badge_splices_validate_both_removals_before_renumbering() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let ids = doc.add_many(vec![badge.clone(), redaction(0), badge], Style::default());
        let mut cache = Layers::new();
        let mut build = |a: &Annotation, step| (a.id, step);
        let mut hide = |_: &(AnnotationId, Option<u32>), _| unreachable!();
        cache.sync(&doc, 1.0, None, &mut build, &mut hide);
        let before = cache.revision.unwrap();
        assert!(doc.remove(ids[0]) && doc.remove(ids[1]));
        let mut edits = doc.layer_edit_pair_since(before).unwrap();
        edits[1] = LayerEdit::Remove { index: 0, id: ids[2] };
        assert!(cache.sync_splice_pair(&doc, &edits, |_, _| unreachable!()).is_none());
        assert_eq!(cache.revision, Some(before));
        assert_eq!((cache.entries.len(), cache.badge_count, cache.badge_id_bound), (3, 2, ids[2]));

        for restoring in [false, true] {
            if restoring {
                assert!(doc.undo() && doc.undo());
            }
            assert!(matches!(cache.sync_pair(&doc, &mut build, &mut hide), Some(LayerUpdate::Reload)));
            let actual = cache.entries().iter().map(|c| c.layer);
            assert!(actual.eq(doc.items_with_steps().map(|(a, step)| (a.id, step))));
        }
    }

    #[test]
    fn cancelled_pairs_advance_the_revision_without_replacing_children() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let ids = doc.add_many(vec![redaction(1), redaction(2)], Style::default());
        let mut cache = Layers::new();
        cache.sync(&doc, 1.0, None, |a, _| a.id, |_, _| unreachable!());
        let mut check = |doc: &Document| {
            let update = cache.sync(doc, 1.0, None, |_, _| unreachable!(), |_, _| unreachable!());
            assert!(matches!(update, LayerUpdate::Unchanged));
            assert_eq!(cache.revision, Some(doc.revision()));
            assert!(cache.entries().iter().zip(doc.items()).all(|(c, a)| c.layer == a.id && c.item == *a));
        };
        assert!(doc.send_to_back(ids[1]) && doc.send_to_back(ids[0]));
        check(&doc);
        assert!(doc.bring_to_front(ids[0]) && doc.undo());
        check(&doc);
        assert!(doc.update(ids[0], |a| a.style.opacity = 45) && doc.undo());
        check(&doc);
        assert!(doc.remove(ids[0]) && doc.undo());
        check(&doc);
        doc.add(Shape::Step { center: Point::ZERO }, Style::default());
        assert!(doc.undo());
        check(&doc);
    }

    #[test]
    fn missed_block_moves_keep_children_but_recheck_the_common_suffix() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let style = Style::default();
        let badge = Shape::Step { center: Point::ZERO };
        doc.add(badge.clone(), style);
        let mask = doc.add(redaction(1), style);
        let second = doc.add(badge.clone(), style);
        let text = doc.add(
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false },
            style,
        );
        let third = doc.add(badge, style);
        doc.add(redaction(2), style);

        let mut check = check_reloads();
        check(&doc, 1.0, Some(text), &[1, 2, 3, 4, 5, 6]);
        assert!(doc.send_to_back(text) && doc.send_to_back(second));
        assert!(doc.update(third, |a| a.style.opacity = 45));
        check(&doc, 1.0, Some(text), &[3, 4, 1, 2, 7, 6]);
        assert!(doc.undo() && doc.undo() && doc.undo());
        check(&doc, 2.0, Some(text), &[8, 2, 9, 10, 11, 6]);

        // The first ID still suggests a rotation, but the remainder
        // disagrees. Fall back without losing the hidden child.
        assert!(doc.send_to_back(second) && doc.bring_to_front(mask));
        check(&doc, 2.0, None, &[9, 8, 10, 11, 6, 2]);
    }

    #[test]
    fn paired_splices_rebuild_survivors_and_restored_text_in_paint_order() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text =
            Shape::Text { origin: Point::ZERO, text: "Lumora".into(), size: Size::new(90.0, 20.0), background: false };
        let ids = doc.add_many(vec![redaction(0), text, redaction(2)], Style::default());
        let restyle = |doc: &mut Document| doc.update(ids[1], |a| a.style.opacity = 45);
        let hidden = Some(ids[1]);
        let mut check = check_reloads();
        check(&doc, 1.0, hidden, &[1, 2, 3]);

        assert!(restyle(&mut doc) && doc.remove(ids[0]));
        check(&doc, 1.0, hidden, &[4, 3]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[5, 6, 3]);
        assert!(doc.remove(ids[2]) && restyle(&mut doc));
        check(&doc, 1.0, hidden, &[5, 7]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[5, 8, 9]);

        // Removing the replaced item leaves no survivor to update. Undo
        // must build only the final version of the hidden text.
        assert!(restyle(&mut doc) && doc.remove(ids[1]));
        check(&doc, 1.0, hidden, &[5, 9]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, hidden, &[5, 10, 9]);
    }

    #[test]
    fn missed_splices_renumber_survivors_on_both_sides_of_the_gap() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let first = doc.add(badge.clone(), Style::default());
        let mask = doc.add(redaction(1), Style::default());
        let second = doc.add(badge.clone(), Style::default());
        doc.add(badge, Style::default());
        assert!(doc.send_to_back(second));

        let mut check = check_reloads();
        check(&doc, 1.0, None, &[1, 2, 3, 4]);
        assert!(doc.update(first, |a| a.style.opacity = 45) && doc.remove(first));
        check(&doc, 1.0, None, &[5, 3, 6]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, None, &[7, 8, 3, 9]);
        assert!(doc.remove(first) && doc.remove(mask));
        check(&doc, 1.0, None, &[10, 11]);
        assert!(doc.undo() && doc.undo());
        check(&doc, 1.0, None, &[12, 13, 14, 15]);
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
    fn finishing_inline_text_only_detaches_the_hidden_child() {
        use lumora_core::annotate::{Editor, Effect};

        let size = Size::new(80.0, 20.0);
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let badge = Shape::Step { center: Point::ZERO };
        let text = Shape::Text { origin: Point::ZERO, text: "A".into(), size, background: false };
        let ids = doc.add_many(vec![badge.clone(), text, badge], Style::default());
        let mut editor = Editor::with_document(doc);
        let mut cache = Layers::new();
        let mut serial = 0;
        let mut sync = |editor: &Editor, editing| {
            let doc = editor.document();
            let update = cache.sync(
                doc,
                2.0,
                editing,
                |_, _| {
                    serial += 1;
                    (serial, Cell::new(false))
                },
                |layer, hidden| layer.1.set(hidden),
            );
            assert_eq!(cache.entries().len(), doc.items().len());
            for (c, (item, step)) in cache.entries().iter().zip(doc.items_with_steps()) {
                assert_eq!((&c.item, c.step), (item, step));
                assert_eq!(c.layer.1.get(), editing == Some(item.id));
            }
            assert_eq!(cache.entries()[0].layer.0, 1);
            assert_eq!(cache.entries().last().unwrap().layer.0, 3);
            update
        };
        let id = Some(ids[1]);
        assert!(matches!(sync(&editor, None), LayerUpdate::Reload));
        assert!(matches!(sync(&editor, id), LayerUpdate::Unchanged));
        assert_eq!(editor.commit_text(id, Point::ZERO, "A", size), Effect::Redraw);
        assert!(matches!(sync(&editor, None), LayerUpdate::Unchanged));
        assert!(matches!(sync(&editor, id), LayerUpdate::Unchanged));
        assert_eq!(editor.commit_text(id, Point::ZERO, "B", size), Effect::Redraw);
        assert!(matches!(sync(&editor, None), LayerUpdate::Replace { index: 1, old: (2, hidden) } if hidden.get()));
        assert!(matches!(sync(&editor, id), LayerUpdate::Unchanged));
        assert_eq!(editor.commit_text(id, Point::ZERO, "  ", size), Effect::Redraw);
        assert!(matches!(sync(&editor, None), LayerUpdate::Remove { old: (4, hidden) } if hidden.get()));
        assert_eq!(editor.undo(), Effect::Redraw);
        assert!(matches!(sync(&editor, None), LayerUpdate::Insert { index: 1 }));
        assert_eq!(editor.undo(), Effect::Redraw);
        assert!(matches!(sync(&editor, None), LayerUpdate::Replace { index: 1, old: (5, _) }));
    }

    #[test]
    fn crops_preserve_visibility_and_the_next_single_edit() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text = |x| Shape::Text {
            origin: Point::new(x, 0.0),
            text: "A".into(),
            size: Size::new(30.0, 20.0),
            background: false,
        };
        let ids = doc.add_many(vec![text(0.0), text(60.0)], Style::default());
        let mut cache = Layers::new();
        let build = |_: &Annotation, _: Option<u32>| Cell::new(false);
        cache.sync(&doc, 1.0, Some(ids[0]), build, Cell::set);
        assert!(doc.set_crop(Some(Rect::new(20.0, 10.0, 60.0, 40.0))));
        assert!(doc.undo());
        assert!(doc.redo());
        let update = cache.sync(&doc, 1.0, Some(ids[1]), |_, _| panic!("same canvas"), Cell::set);
        assert!(matches!(update, LayerUpdate::Unchanged));
        assert!(!cache.entries()[0].layer.get());
        assert!(cache.entries()[1].layer.get());

        assert!(doc.update(ids[0], |a| a.style.opacity = 60));
        let update = cache.sync(&doc, 1.0, Some(ids[1]), build, Cell::set);
        assert!(matches!(update, LayerUpdate::Replace { index: 0, .. }));
        assert!(doc.set_crop(None));
        let update = cache.sync(&doc, 2.0, Some(ids[1]), build, Cell::set);
        assert!(matches!(update, LayerUpdate::Reload));
        assert!(cache.entries()[1].layer.get());

        // A replacement followed by a crop still needs its new contents.
        assert!(doc.update(ids[1], |a| a.shape = text(45.0)));
        assert!(doc.set_crop(Some(Rect::new(0.0, 0.0, 55.0, 45.0))));
        let update = cache.sync(&doc, 2.0, None, build, Cell::set);
        assert!(matches!(update, LayerUpdate::Replace { index: 1, .. }));
        assert_eq!(cache.entries()[1].item, doc.items()[1]);
        assert!(!cache.entries()[1].layer.get());
    }

    #[test]
    fn live_stroke_replaces_only_its_child_and_respects_scale_and_text_visibility() {
        use lumora_core::annotate::{Editor, Input, Tool};

        fn samples(shape: &mut Shape) -> &mut Vec<Point> {
            match shape {
                Shape::Pen { points } | Shape::Highlighter { points } => points,
                _ => unreachable!(),
            }
        }

        for tool in [Tool::Pen, Tool::Highlighter] {
            let mut doc = Document::new(Size::new(640.0, 480.0));
            let text = doc.add(
                Shape::Text { origin: Point::ZERO, text: "A".into(), size: Size::new(30.0, 20.0), background: false },
                Style::default(),
            );
            let mut editor = Editor::with_document(doc);
            editor.set_tool(tool);
            editor.handle(Input::Down { at: Point::new(50.0, 50.0), clicks: 1, shift: false });
            let mut cache = Layers::new();
            let builds = Cell::new(0);
            let build = |_: &Annotation, step: Option<u32>| {
                assert_eq!(step, None);
                builds.set(builds.get() + 1);
                (builds.get(), Cell::new(false))
            };
            let hide = |layer: &(usize, Cell<bool>), hidden| layer.1.set(hidden);
            cache.sync(editor.document(), 1.0, None, build, hide);
            let drag = |editor: &mut Editor, x| {
                editor.handle(Input::Drag { at: Point::new(x, 50.0), shift: false });
            };
            drag(&mut editor, 60.0);
            let update = cache.sync(editor.document(), 1.0, None, build, hide);
            assert!(matches!(update, LayerUpdate::Replace { index: 1, old: (2, _) }));
            assert_eq!(cache.entries()[0].layer.0, 1);
            assert_eq!(cache.entries()[1].layer.0, 3);
            assert_eq!(cache.entries()[1].item, editor.document().items()[1]);

            drag(&mut editor, 60.25);
            assert!(matches!(cache.sync(editor.document(), 1.0, None, build, hide), LayerUpdate::Unchanged));
            assert_eq!(builds.get(), 3);
            cache.sync(editor.document(), 1.0, Some(text), build, hide);
            assert!(cache.entries()[0].layer.1.get());
            // Keep space for one sample so a full clone would change the buffer.
            let points = samples(&mut cache.entries[1].item.shape);
            points.reserve(1);
            let buffer = points.as_ptr();
            drag(&mut editor, 65.0);
            let update = cache.sync(editor.document(), 1.0, Some(text), build, hide);
            assert!(matches!(update, LayerUpdate::Replace { index: 1, old: (3, _) }));
            assert!(cache.entries()[0].layer.1.get());
            assert_eq!(cache.entries()[1].item, editor.document().items()[1]);
            assert_eq!(samples(&mut cache.entries[1].item.shape).as_ptr(), buffer);

            drag(&mut editor, 70.0);
            cache.sync(editor.document(), 1.0, None, build, hide);
            assert!(!cache.entries()[0].layer.1.get());
            assert_eq!(cache.entries()[1].item, editor.document().items()[1]);

            let old_text = cache.entries()[0].layer.0;
            drag(&mut editor, 80.0);
            assert!(matches!(cache.sync(editor.document(), 2.0, None, build, hide), LayerUpdate::Reload));
            assert_ne!(cache.entries()[0].layer.0, old_text);
            assert_eq!(cache.entries()[1].item, editor.document().items()[1]);
        }
    }

    #[test]
    fn continuous_stroke_keeps_the_cached_samples_through_buffer_growth() {
        use lumora_core::annotate::{Editor, Input, Tool};

        for tool in [Tool::Pen, Tool::Highlighter] {
            let mut editor = Editor::new(Size::new(10240.0, 480.0));
            editor.set_tool(tool);
            editor.handle(Input::Down { at: Point::ZERO, clicks: 1, shift: false });
            let mut cache = Layers::new();
            let sync = |cache: &mut Layers<_>, editor: &Editor| {
                cache.sync(editor.document(), 1.0, None, |a, _| a.id, |_, _| unreachable!())
            };
            sync(&mut cache, &editor);
            let id = editor.document().items()[0].id;
            let mut capacity = 0;
            for i in 1..=3072 {
                let at = Point::new(3.0 * f64::from(i), f64::from(i % 5));
                editor.handle(Input::Drag { at, shift: false });
                assert!(matches!(sync(&mut cache, &editor), LayerUpdate::Replace { index: 0, old } if old == id));
                let cached = &cache.entries()[0].item;
                let (Shape::Pen { points } | Shape::Highlighter { points }) = &cached.shape else { unreachable!() };
                assert_eq!(points.last(), Some(&at));
                if capacity == 1024 && points.len() == 1025 {
                    let source = &editor.document().items()[0].shape;
                    let (Shape::Pen { points: src } | Shape::Highlighter { points: src }) = source else {
                        unreachable!()
                    };
                    // Only a doubling triggers the stagger on this append.
                    if src.capacity() == 2048 {
                        assert!(points.capacity() > src.capacity());
                    }
                }
                capacity = points.capacity();
                if i % 32 == 0 || i < 32 {
                    assert_eq!(*cached, editor.document().items()[0]);
                }
            }
        }
    }

    #[test]
    fn stroke_cache_matches_appends_skipped_frames_snap_and_release() {
        use lumora_core::annotate::{Editor, Input, Tool};
        for tool in [Tool::Pen, Tool::Highlighter] {
            let mut editor = Editor::new(Size::new(640.0, 480.0));
            editor.set_tool(tool);
            editor.handle(Input::Down { at: Point::ZERO, clicks: 1, shift: false });
            let mut cache = Layers::new();
            let sync = |cache: &mut Layers<_>, editor: &Editor| {
                let doc = editor.document();
                cache.sync(doc, 1.0, None, |a, _| a.id, |_, _| unreachable!());
                assert_eq!(cache.entries()[0].item, doc.items()[0]);
            };
            sync(&mut cache, &editor);
            for i in 1..=48 {
                let before = editor.document().revision();
                let shift = i == 24;
                let at = Point::new(5.0 * f64::from(i), f64::from(i % 7));
                editor.handle(Input::Drag { at, shift });
                let doc = editor.document();
                assert_eq!(doc.replacement_since(before), Some(0));
                let appending = !(shift && tool == Tool::Highlighter);
                assert_eq!(doc.stroke_append_since(before), appending.then_some(0));
                assert_eq!(doc.stroke_append_since(before - 1), None);
                if i % 10 != 0 {
                    sync(&mut cache, &editor);
                }
            }
            editor.handle(Input::Up { at: Point::new(240.2, 6.0), shift: false });
            sync(&mut cache, &editor);
        }
    }

    #[test]
    fn releasing_beyond_the_last_drag_renders_the_final_geometry() {
        use lumora_core::annotate::{Editor, Effect, Input, Tool};

        let mut editor = Editor::new(Size::new(160.0, 90.0));
        editor.set_tool(Tool::Rect);
        editor.handle(Input::Down { at: Point::ZERO, clicks: 1, shift: false });
        editor.handle(Input::Drag { at: Point::new(40.0, 30.0), shift: false });
        let mut cache = Layers::new();
        let build = |item: &Annotation, _: Option<u32>| item.shape.clone();
        cache.sync(editor.document(), 1.0, None, build, |_, _| unreachable!());
        let old = cache.entries()[0].layer.clone();
        let up = editor.handle(Input::Up { at: Point::new(65.0, 50.0), shift: false });
        assert!(matches!(up, Effect::Inserted(_)));
        let update = cache.sync(editor.document(), 1.0, None, build, |_, _| unreachable!());
        assert!(matches!(update, LayerUpdate::Replace { index: 0, .. }));
        assert_ne!(cache.entries()[0].layer, old);
        assert_eq!(cache.entries()[0].layer, editor.document().items()[0].shape);
    }

    #[test]
    fn recording_an_already_synced_move_reveals_the_same_child() {
        use lumora_core::annotate::{Editor, Input, Tool};

        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text =
            Shape::Text { origin: Point::ZERO, text: "A".into(), size: Size::new(80.0, 20.0), background: false };
        let id = doc.add(text, Style::default());
        let mut editor = Editor::with_document(doc);
        editor.set_tool(Tool::Select);
        let at = Point::new(50.0, 15.0);
        editor.handle(Input::Down { at: Point::new(40.0, 10.0), clicks: 1, shift: false });
        editor.handle(Input::Drag { at, shift: false });
        let mut cache = Layers::new();
        cache.sync(editor.document(), 1.0, Some(id), |_, _| Cell::new(false), Cell::set);
        assert!(cache.entries()[0].layer.get());
        let revision = editor.document().revision();
        editor.handle(Input::Up { at, shift: false });
        assert_eq!(editor.document().layer_edit_since(revision), Some(LayerEdit::Replace(0)));
        let update = cache.sync(editor.document(), 1.0, None, |_, _| panic!("already drawn"), Cell::set);
        assert!(matches!(update, LayerUpdate::Unchanged));
        assert!(!cache.entries()[0].layer.get());
    }

    #[test]
    fn closing_text_during_other_changes_restores_visibility() {
        let mut doc = Document::new(Size::new(160.0, 90.0));
        let text = Shape::Text { origin: Point::ZERO, text: "A".into(), size: doc.size(), background: false };
        let ids = doc.add_many(vec![text.clone(), text.clone(), text], Style::default());
        let mut cache = Layers::new();
        let mut sync = |doc: &Document, scale, editing| {
            let update = cache.sync(doc, scale, editing, |_, _| Cell::new(false), Cell::set);
            for (c, item) in cache.entries().iter().zip(doc.items()) {
                assert_eq!(&c.item, item);
                assert_eq!(c.layer.get(), editing == Some(item.id));
            }
            update
        };
        let id = Some(ids[0]);
        assert!(matches!(sync(&doc, 1.0, id), LayerUpdate::Reload));
        assert!(doc.update(ids[1], |a| a.style.opacity = 30));
        assert!(matches!(sync(&doc, 1.0, None), LayerUpdate::Reload));
        assert!(matches!(sync(&doc, 1.0, id), LayerUpdate::Unchanged));
        assert!(doc.remove(ids[2]));
        assert!(matches!(sync(&doc, 1.0, None), LayerUpdate::Reload));
        assert!(matches!(sync(&doc, 1.0, id), LayerUpdate::Unchanged));
        assert!(doc.update(ids[0], |a| a.style.opacity = 40));
        assert!(matches!(sync(&doc, 1.0, Some(ids[1])), LayerUpdate::Reload));
        assert!(doc.update(ids[1], |a| a.style.opacity = 50));
        assert!(matches!(sync(&doc, 2.0, None), LayerUpdate::Reload));
        assert!(matches!(sync(&doc, 2.0, id), LayerUpdate::Unchanged));
        assert!(doc.update(ids[1], |a| a.style.opacity = 60));
        assert!(doc.update(ids[0], |a| a.style.opacity = 70));
        assert!(matches!(sync(&doc, 2.0, None), LayerUpdate::Reload));
        // Closing the last field by deletion leaves its index out of bounds.
        assert!(matches!(sync(&doc, 2.0, Some(ids[1])), LayerUpdate::Unchanged));
        assert!(doc.remove(ids[1]));
        assert!(matches!(sync(&doc, 2.0, None), LayerUpdate::Remove { .. }));
        assert!(matches!(sync(&doc, 2.0, id), LayerUpdate::Unchanged));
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
        // The remembered index now belongs to a different child.
        doc.send_to_back(b);
        check(&doc, Some(b), true, [true, false]);
        check(&doc, None, false, [false, false]);
        check(&doc, Some(u64::MAX), false, [false, false]);
        check(&doc, Some(b), false, [true, false]);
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
