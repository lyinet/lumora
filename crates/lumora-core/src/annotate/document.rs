//! The annotation document: z-ordered annotations, the crop, and an
//! undo/redo history built on the command pattern.
//!
//! Public commands and compact reversible edits share one history. Live
//! gestures (dragging out a rectangle, moving a selection) mutate the
//! document *untracked* while the pointer moves and then record
//! a single step describing the whole gesture, so one ⌘Z undoes one
//! gesture rather than sixty mouse-moved events.

use std::collections::VecDeque;

use crate::geometry::{Point, Rect, Size};

use super::render::{render, render_into, RenderOp};
use super::shape::Shape;
use super::style::Style;

pub type AnnotationId = u64;

/// Presentation and editing flags belong to the object, so moving an
/// annotation or replaying a snapshot never gives them to a different ID.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LayerState {
    pub name: String,
    pub hidden: bool,
    pub locked: bool,
}

impl LayerState {
    pub const MAX_NAME: usize = 64;

    pub fn valid_name(name: &str) -> bool {
        name.chars().count() <= Self::MAX_NAME
            && !name.chars().any(char::is_control)
            && !name.contains(['\u{2028}', '\u{2029}'])
            && name == name.trim()
    }

    pub fn editable(&self) -> bool {
        !self.hidden && !self.locked
    }
}

/// One annotation: identity, geometry, style and layer state.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub id: AnnotationId,
    pub shape: Shape,
    pub style: Style,
    pub layer: LayerState,
}

impl Annotation {
    fn stroke_len(&self) -> Option<usize> {
        match &self.shape {
            Shape::Pen { points } | Shape::Highlighter { points } => Some(points.len()),
            _ => None,
        }
    }
}

/// An undoable change.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Insert `item` at z-index `index`.
    Insert { index: usize, item: Annotation },
    /// Remove the annotation at `index` (which is `item`).
    Delete { index: usize, item: Annotation },
    /// Swap an annotation's contents (move, resize, restyle, edit text).
    Replace { before: Annotation, after: Annotation },
    /// Change an annotation's z-index.
    Reorder { id: AnnotationId, from: usize, to: usize },
    /// Set the crop rectangle (`None` = uncropped).
    Crop { before: Option<Rect>, after: Option<Rect> },
    /// Several commands as one undo step (applied in order).
    Batch(Vec<Command>),
}

impl Command {
    /// The command that undoes this one.
    pub fn inverse(&self) -> Command {
        match self {
            Command::Insert { index, item } => Command::Delete { index: *index, item: item.clone() },
            Command::Delete { index, item } => Command::Insert { index: *index, item: item.clone() },
            Command::Replace { before, after } => Command::Replace { before: after.clone(), after: before.clone() },
            Command::Reorder { id, from, to } => Command::Reorder { id: *id, from: *to, to: *from },
            Command::Crop { before, after } => Command::Crop { before: *after, after: *before },
            Command::Batch(cmds) => Command::Batch(cmds.iter().rev().map(Command::inverse).collect()),
        }
    }

    /// Whether this command does nothing (e.g. a click that didn't move).
    pub fn is_noop(&self) -> bool {
        match self {
            Command::Replace { before, after } => before == after,
            Command::Reorder { from, to, .. } => from == to,
            Command::Crop { before, after } => before == after,
            Command::Batch(cmds) => cmds.iter().all(Command::is_noop),
            _ => false,
        }
    }
}

/// The document owns the current values. For edits made here we need only
/// the displaced values, which trade places with the live ones on replay.
/// Caller-supplied commands retain both snapshots and their validation.
#[derive(Debug, Clone)]
enum Step {
    Review(super::review::Change),
    Command(Command),
    Replace {
        index: usize,
        other: Annotation,
    },
    /// A whole-document clear or one contiguous group added on top.
    Tail {
        start: usize,
        ids: Vec<AnnotationId>,
        detached: Vec<Annotation>,
    },
}

/// Only add_many groups can leave a prefix. Their IDs are consecutive,
/// so the offset works even for a group spanning the end of the ID space.
fn added_group_contains(ids: &[AnnotationId], id: AnnotationId) -> bool {
    id.wrapping_sub(ids[0]) < ids.len() as u64
}

/// Keep at most one extra point buffer, independent of the history limit.
/// At the cached slot, `detached: None` means the live stroke matches
/// the command. Away from it, intervening swaps may own the buffer.
/// The command always retains its own immutable snapshot.
#[derive(Debug, Clone)]
struct StrokeReplay {
    slot: usize,
    id: AnnotationId,
    revision: u64,
    // A run of other restores can pass until their combined point count
    // exceeds this stroke's. Removing a stroke after a miss ends the run.
    remaining_points: usize,
    skipped_stroke: bool,
    detached: Option<Shape>,
}

impl StrokeReplay {
    // A public snapshot can differ from the live shape even on deletion.
    // Check identity, not just whether the other command describes a stroke.
    fn preserved_by(&self, cmd: &Command) -> bool {
        match cmd {
            Command::Insert { item, .. } | Command::Delete { item, .. } => item.id != self.id,
            Command::Replace { before, .. } => before.id != self.id,
            Command::Crop { .. } | Command::Reorder { .. } => true,
            Command::Batch(_) => false,
        }
    }

    /// Carry the stamp only across steps whose inverse restores the
    /// exact geometry. A revision gap means an untracked edit intervened.
    fn follow(&mut self, before: u64, after: u64) -> bool {
        if self.revision != before {
            return false;
        }
        self.revision = after;
        true
    }
}

/// Contiguous steps on either side of the cursor whose effects on the
/// ordered IDs are reversible. Replacements and crops leave IDs alone,
/// and reversing a checked reorder restores their exact positions. Count
/// those steps too so a later splice can still skip the collision scan.
/// Untracked changes, public record() and general batches break the run.
#[derive(Debug, Clone, Default)]
struct VerifiedSplices {
    revision: u64,
    undo: usize,
    redo: usize,
}

impl VerifiedSplices {
    fn covers(&self, revision: u64, undo: bool) -> bool {
        self.revision == revision && if undo { self.undo != 0 } else { self.redo != 0 }
    }

    fn pushed(&mut self, before: u64, after: u64) {
        // Branches discard redo. At capacity the oldest step falls off.
        self.undo = if self.revision == before { (self.undo + 1).min(HISTORY_LIMIT) } else { 1 };
        self.redo = 0;
        self.revision = after;
    }

    // There is no collision check to save until a splice starts a run.
    // A stale stamp also keeps an untracked change from reviving either side.
    fn pushed_edit(&mut self, revision: u64) {
        if self.undo != 0 && self.revision == revision - 1 {
            self.pushed(revision - 1, revision);
        }
    }

    fn replayed_edit(&mut self, revision: u64, undo: bool) {
        if self.revision == revision - 1 {
            self.replayed(revision - 1, revision, undo);
        }
    }

    fn replayed(&mut self, before: u64, after: u64, undo: bool) {
        if self.revision != before {
            self.undo = 0;
            self.redo = 0;
        }
        // A freshly checked step can extend the range past its old boundary.
        if undo {
            self.undo = self.undo.saturating_sub(1);
            self.redo += 1;
        } else {
            self.redo = self.redo.saturating_sub(1);
            self.undo += 1;
        }
        self.revision = after;
    }
}

/// The cursor counts applied steps. The remaining suffix is the redo stack.
#[derive(Debug, Clone, Default)]
pub struct History {
    steps: VecDeque<Step>,
    cursor: usize,
    stroke: Option<StrokeReplay>,
    verified: VerifiedSplices,
}

/// Oldest steps are dropped beyond this.
pub const HISTORY_LIMIT: usize = 200;

impl History {
    fn push(&mut self, step: Step, reversible: Option<(u64, u64)>) {
        if let Some(stroke) = &mut self.stroke {
            // Truncation discards the redo suffix. Only a full applied
            // prefix evicts the front and shifts the surviving slots.
            let evict = self.cursor == HISTORY_LIMIT;
            if stroke.slot >= self.cursor
                || (evict && stroke.slot == 0)
                || !reversible.is_some_and(|(before, after)| stroke.follow(before, after))
            {
                self.stroke = None;
            } else if evict {
                stroke.slot -= 1;
            }
        }
        // Truncate first so a branch never evicts an extra step.
        self.steps.truncate(self.cursor);
        if self.steps.len() == HISTORY_LIMIT {
            self.steps.pop_front();
        }
        self.steps.push_back(step);
        self.cursor = self.steps.len();
    }

    /// Only an applied command proves the ID order or that an inserted
    /// stroke matches its snapshot. Public record() provides neither guarantee.
    fn push_applied(&mut self, cmd: Command, revision: u64) {
        match cmd {
            Command::Insert { .. } | Command::Delete { .. } => self.verified.pushed(revision - 1, revision),
            Command::Replace { .. } | Command::Reorder { .. } | Command::Crop { .. } => {
                self.verified.pushed_edit(revision)
            }
            Command::Batch(_) => {}
        }
        let inserted = match &cmd {
            Command::Insert { item, .. } if item.stroke_len().is_some() => Some(item.id),
            _ => None,
        };
        let reversible = self.stroke.as_ref().is_some_and(|s| s.preserved_by(&cmd));
        self.push(Step::Command(cmd), reversible.then_some((revision - 1, revision)));
        if let Some(id) = inserted {
            self.stroke = Some(StrokeReplay {
                slot: self.cursor - 1,
                id,
                revision,
                remaining_points: 0,
                skipped_stroke: false,
                detached: None,
            });
        }
    }

    fn push_replace(&mut self, index: usize, other: Annotation, revision: u64) {
        self.verified.pushed_edit(revision);
        self.push(Step::Replace { index, other }, Some((revision - 1, revision)));
    }

    pub fn can_undo(&self) -> bool {
        self.cursor != 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor < self.steps.len()
    }

    pub fn undo_len(&self) -> usize {
        self.cursor
    }
}

/// A single edit a view can apply to its paint-ordered layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerEdit {
    /// One new item at its final paint index.
    Insert(usize),
    /// One item removed from its previous paint index.
    Remove { index: usize, id: AnnotationId },
    /// Contents changed in place. Check badge membership before reusing numbers.
    Replace(usize),
    /// Only paint order changed. Both indices refer to the moved annotation.
    Reorder { from: usize, to: usize },
}

/// Work needed to bring a view's paint-ordered annotations up to date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerChanges {
    Unchanged,
    Single(LayerEdit),
    Reconcile,
}

/// A bulk transfer or stroke append replaces the entire hint. An ordinary
/// edit can also retain the immediately preceding edit, without a history scan.
#[derive(Debug, Clone, Copy)]
enum LayerHint {
    Reconcile,
    Single { at: u64, edit: LayerEdit, previous: Option<LayerEdit> },
    StrokeAppend { at: u64, index: usize },
    Tail { before: u64, old_len: usize },
}

impl LayerHint {
    fn single(&self) -> Option<(u64, LayerEdit)> {
        match *self {
            Self::Single { at, edit, .. } => Some((at, edit)),
            Self::StrokeAppend { at, index } => Some((at, LayerEdit::Replace(index))),
            _ => None,
        }
    }
}

/// The document being edited.
#[derive(Debug, Clone)]
pub struct Document {
    state: DocumentState,
    history: History,
}

/// Replay borrows the live state and a single history entry independently.
#[derive(Debug, Clone)]
struct DocumentState {
    review: super::review::Review,
    /// Image size in points.
    size: Size,
    /// Bottom → top.
    items: Vec<Annotation>,
    crop: Option<Rect>,
    next_id: AnnotationId,
    /// Bumped on every change, so views can cheaply tell they're stale.
    revision: u64,
    /// Last revision that could have changed the paint-ordered items.
    layer_revision: u64,
    layer_hint: LayerHint,
}

impl Document {
    pub fn new(size: Size) -> Self {
        let state = DocumentState {
            review: Default::default(),
            size,
            items: Vec::new(),
            crop: None,
            next_id: 1,
            revision: 0,
            layer_revision: 0,
            layer_hint: LayerHint::Reconcile,
        };
        Document { state, history: History::default() }
    }

    /// A document restored from saved state (e.g. a `.lumora` file):
    /// `items` bottom → top, `crop` clamped to the canvas, an empty undo
    /// history, and the id counter past every restored id so new
    /// annotations never collide. Returns `None` if two items share an id.
    pub fn from_parts(size: Size, items: Vec<Annotation>, crop: Option<Rect>) -> Option<Self> {
        let mut ids: Vec<AnnotationId> = items.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return None;
        }
        let next_id = ids.last().map_or(1, |m| m.saturating_add(1)).max(1);
        let mut doc = Self::new(size);
        doc.state.items = items;
        doc.state.next_id = next_id;
        doc.state.crop = crop.and_then(|r| r.normalized().intersection(&doc.canvas()));
        Some(doc)
    }

    pub fn size(&self) -> Size {
        self.state.size
    }

    /// The full (uncropped) image rect.
    pub fn canvas(&self) -> Rect {
        self.state.canvas()
    }

    pub fn crop(&self) -> Option<Rect> {
        self.state.crop
    }

    /// What is exported: the crop, or the whole canvas.
    pub fn visible_rect(&self) -> Rect {
        self.crop().unwrap_or_else(|| self.canvas())
    }

    pub fn items(&self) -> &[Annotation] {
        &self.state.items
    }

    pub fn is_empty(&self) -> bool {
        self.items().is_empty() && self.crop().is_none() && self.review().is_empty()
    }

    pub fn review(&self) -> &super::review::Review {
        &self.state.review
    }

    pub(crate) fn with_review(mut self, review: super::review::Review) -> Self {
        self.state.review = review;
        self
    }

    pub(super) fn edit_review(&mut self, edit: super::review::Edit) -> Result<usize, crate::i18n::Msg> {
        let canvas = self.canvas();
        let (index, change) = self.state.review.apply(edit, canvas)?;
        self.state.revision += 1;
        let revision = self.state.revision;
        self.history.verified.pushed_edit(revision);
        self.history.push(Step::Review(change), Some((revision - 1, revision)));
        Ok(index)
    }

    pub fn revision(&self) -> u64 {
        self.state.revision
    }

    /// Changes to the layers since a previous revision of this document.
    /// Crops affect the visible rect, and recording a gesture affects history.
    /// Neither changes the canvas or the items used to render the layers.
    #[inline]
    pub fn layer_changes_since(&self, revision: u64) -> LayerChanges {
        let state = &self.state;
        if (state.layer_revision..=state.revision).contains(&revision) {
            return LayerChanges::Unchanged;
        }
        // A pointer release can update the last frame and then record the
        // gesture. Only use a hint stamped by the actual layer mutation.
        if let Some((at, edit)) = state.layer_hint.single() {
            if at == state.layer_revision && revision.checked_add(1) == Some(at) {
                return LayerChanges::Single(edit);
            }
        }
        LayerChanges::Reconcile
    }

    /// Two consecutive layer edits since `revision`, in execution order.
    /// The second edit uses the paint order left by the first. Batches,
    /// crops and history-only revisions break the pair. A stroke append
    /// can be the first edit and is then reported as a replacement.
    pub fn layer_edit_pair_since(&self, revision: u64) -> Option<[LayerEdit; 2]> {
        let LayerHint::Single { at, edit, previous: Some(first) } = self.state.layer_hint else { return None };
        (at == self.state.revision && revision.checked_add(2) == Some(at)).then_some([first, edit])
    }

    /// Layer whose only change since the preceding revision was one new
    /// freehand sample. General layer consumers still see a replacement.
    pub fn stroke_append_since(&self, revision: u64) -> Option<usize> {
        let LayerHint::StrokeAppend { at, index } = self.state.layer_hint else { return None };
        (at == self.state.revision && revision.checked_add(1) == Some(at)).then_some(index)
    }

    /// Previous item count if only a suffix was added or removed since
    /// `revision`. The first min(old, new) items are unchanged. A view that
    /// cannot handle batches can still use `layer_changes_since` alone.
    pub fn layer_tail_since(&self, revision: u64) -> Option<usize> {
        let LayerHint::Tail { before, old_len } = self.state.layer_hint else { return None };
        (before == revision).then_some(old_len)
    }

    /// Did the last undo or redo remove an ID that was live just before it?
    pub(super) fn removed_by_replay(&self, before: u64, id: AnnotationId) -> bool {
        match self.layer_changes_since(before) {
            LayerChanges::Single(LayerEdit::Remove { id: removed, .. }) => return removed == id,
            LayerChanges::Single(LayerEdit::Replace(i)) => {
                let item = &self.items()[i];
                return item.id == id && !item.layer.editable();
            }
            LayerChanges::Single(_) | LayerChanges::Unchanged => return false,
            LayerChanges::Reconcile => {}
        }
        if let Some(old_len) = self.layer_tail_since(before) {
            if self.items().len() >= old_len {
                return false;
            }
            if self.is_empty() {
                return true;
            }
            // Only undoing add_many removes a suffix while leaving a prefix.
            // That step now heads the redo stack. Check both bounds since
            // untracked edits may have put higher IDs in the prefix.
            if let Some(Step::Tail { ids, .. }) = self.history.steps.get(self.history.cursor) {
                return added_group_contains(ids, id);
            }
        }
        // An arbitrary batch can remove and reinsert the same ID.
        self.get(id).is_none_or(|a| !a.layer.editable())
    }

    /// Index of the only annotation that may have changed in place since
    /// `revision` of this document. A change to or from a step badge can
    /// also affect other badges' numbers. Missed revisions require a rescan.
    pub fn replacement_since(&self, revision: u64) -> Option<usize> {
        match self.layer_edit_since(revision)? {
            LayerEdit::Replace(index) => Some(index),
            _ => None,
        }
    }

    /// Return a hint only for the immediately preceding revision of this
    /// document. For two revisions, see [`Self::layer_edit_pair_since`].
    pub fn layer_edit_since(&self, revision: u64) -> Option<LayerEdit> {
        let (at, edit) = self.state.layer_hint.single()?;
        (at == self.state.revision && revision.checked_add(1) == Some(at)).then_some(edit)
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn get(&self, id: AnnotationId) -> Option<&Annotation> {
        self.index_of(id).map(|i| &self.items()[i])
    }

    pub fn index_of(&self, id: AnnotationId) -> Option<usize> {
        self.state.index_of(id)
    }

    /// A fresh id (never reused, so undo/redo keep identities stable).
    pub fn new_id(&mut self) -> AnnotationId {
        let id = self.state.next_id;
        self.state.next_id += 1;
        id
    }

    /// The topmost annotation under `p`.
    pub fn hit_test(&self, p: Point, slop: f64) -> Option<AnnotationId> {
        self.items().iter().rev().find(|a| a.layer.editable() && a.shape.hit(p, &a.style, slop)).map(|a| a.id)
    }

    // -- steps ---------------------------------------------------------------

    /// The badge number of step `id`: its rank among steps by creation order
    /// (ids increase monotonically), starting at 1.
    pub fn step_number(&self, id: AnnotationId) -> Option<u32> {
        let a = self.get(id)?;
        if !matches!(a.shape, Shape::Step { .. }) {
            return None;
        }
        let rank = self.items().iter().filter(|b| matches!(b.shape, Shape::Step { .. }) && b.id < id).count();
        Some(rank as u32 + 1)
    }

    /// The number the next step badge will get.
    pub fn next_step_number(&self) -> u32 {
        self.items().iter().filter(|a| matches!(a.shape, Shape::Step { .. })).count() as u32 + 1
    }

    /// Walk in paint order, numbering badges in creation order. Most documents
    /// keep the relative order of badges, even when other layers have moved.
    /// Only collect and sort badge ids when that order has actually changed.
    pub fn items_with_steps(&self) -> impl ExactSizeIterator<Item = (&Annotation, Option<u32>)> {
        let badges = || self.items().iter().filter_map(|a| matches!(a.shape, Shape::Step { .. }).then_some(a.id));
        let mut sorted = Vec::new();
        let mut previous = 0;
        for id in badges() {
            if id < previous {
                sorted.extend(badges());
                sorted.sort_unstable();
                break;
            }
            previous = id;
        }

        let mut number = 0;
        self.items().iter().map(move |item| {
            let step = matches!(item.shape, Shape::Step { .. }).then(|| {
                if sorted.is_empty() {
                    number += 1;
                    number
                } else {
                    sorted.partition_point(|&id| id < item.id) as u32 + 1
                }
            });
            (item, step)
        })
    }

    // -- rendering -------------------------------------------------------------

    /// Display list for one annotation.
    pub fn render_item(&self, id: AnnotationId) -> Vec<RenderOp> {
        match self.get(id) {
            Some(a) => render(a, self.canvas(), self.step_number(id)),
            None => Vec::new(),
        }
    }

    /// Display list for the whole document, bottom → top.
    pub fn render_all(&self) -> Vec<(AnnotationId, Vec<RenderOp>)> {
        let canvas = self.canvas();
        self.items_with_steps()
            .filter(|(a, _)| !a.layer.hidden)
            .map(|(a, step)| (a.id, render(a, canvas, step)))
            .collect()
    }

    /// Replay in paint order without keeping every path and text string alive
    /// until the last layer has been composited.
    pub fn for_each_rendered(&self, mut visit: impl FnMut(AnnotationId, &[RenderOp])) {
        let canvas = self.canvas();
        let mut ops = Vec::new();
        for (item, step) in self.items_with_steps() {
            if item.layer.hidden {
                continue;
            }
            render_into(item, canvas, step, &mut ops);
            visit(item.id, &ops);
        }
    }

    // -- commands --------------------------------------------------------------

    /// Apply a command and push it on the undo stack. Returns `false` (and
    /// records nothing) if it could not be applied.
    pub fn execute(&mut self, cmd: Command) -> bool {
        if cmd.is_noop() {
            return false;
        }
        if !self.state.apply(&cmd, false) {
            return false;
        }
        self.history.push_applied(cmd, self.state.revision);
        true
    }

    /// Push a command whose effect is *already* in the document (the end
    /// of a live gesture). No-ops are dropped.
    pub fn record(&mut self, cmd: Command) {
        if !cmd.is_noop() {
            self.history.push(Step::Command(cmd), None);
            self.state.revision += 1;
        }
    }

    /// Simplify the live stroke before taking the insertion snapshot.
    pub(super) fn record_creation(&mut self, index: usize, simplify: impl FnOnce(&[Point]) -> Vec<Point>) {
        if let Shape::Pen { points } | Shape::Highlighter { points } = &mut self.state.items[index].shape {
            let cleaned = simplify(points);
            if *points != cleaned {
                *points = cleaned;
                self.state.mark_edit(LayerEdit::Replace(index));
            }
        }
        let item = self.state.items[index].clone();
        self.state.revision += 1;
        self.history.push_applied(Command::Insert { index, item }, self.state.revision);
    }

    pub fn undo(&mut self) -> bool {
        let history = &mut self.history;
        if !history.can_undo() || !self.state.replay(history, history.cursor - 1, true) {
            return false;
        }
        history.cursor -= 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let history = &mut self.history;
        if !history.can_redo() || !self.state.replay(history, history.cursor, false) {
            return false;
        }
        history.cursor += 1;
        true
    }
}

impl DocumentState {
    fn canvas(&self) -> Rect {
        Rect { origin: Point::ZERO, size: self.size }
    }

    fn advance_layers(&mut self, revisions: u64) {
        self.revision += revisions;
        self.layer_revision = self.revision;
        self.layer_hint = LayerHint::Reconcile;
    }

    fn mark_tail(&mut self, old_len: usize) {
        let before = self.revision;
        // Match the old per-item changes plus the enclosing batch.
        self.advance_layers(old_len.abs_diff(self.items.len()) as u64 + 1);
        self.layer_hint = LayerHint::Tail { before, old_len };
    }

    fn mark_edit(&mut self, edit: LayerEdit) {
        // A crop or a gesture record advances the revision without changing
        // the layers. Neither can stand in for a preceding layer mutation.
        let previous = self
            .layer_hint
            .single()
            .and_then(|(at, last)| (at == self.revision && at == self.layer_revision).then_some(last));
        self.advance_layers(1);
        self.layer_hint = LayerHint::Single { at: self.revision, edit, previous };
    }

    fn index_of(&self, id: AnnotationId) -> Option<usize> {
        // Selection checks after undo/redo often ask for the layer we just edited.
        if let Some((at, edit)) = self.layer_hint.single() {
            let index = match edit {
                LayerEdit::Insert(index) | LayerEdit::Replace(index) => Some(index),
                LayerEdit::Reorder { to, .. } => Some(to),
                LayerEdit::Remove { .. } => None,
            };
            if at == self.revision && index.is_some_and(|i| self.items[i].id == id) {
                return index;
            }
        }
        self.items.iter().position(|a| a.id == id)
    }

    fn replay_command(
        &mut self,
        cmd: &Command,
        undo: bool,
        slot: usize,
        stroke: &mut Option<StrokeReplay>,
        verified: &mut VerifiedSplices,
    ) -> bool {
        let (index, item, insert) = match cmd {
            Command::Insert { index, item } => (*index, item, !undo),
            Command::Delete { index, item } => (*index, item, undo),
            Command::Batch(_) => return self.apply(cmd, undo),
            Command::Replace { .. } | Command::Reorder { .. } | Command::Crop { .. } => {
                if !self.apply(cmd, undo) {
                    return false;
                }
                if let Some(cached) = stroke.as_mut().filter(|s| s.preserved_by(cmd)) {
                    cached.follow(self.revision - 1, self.revision);
                }
                verified.replayed_edit(self.revision, undo);
                return true;
            }
        };
        // Adjacent steps may target the same ID with different geometry.
        // Verified slots describe ID order, never the contents of a stroke.
        let before = self.revision;
        if insert && !self.can_insert(index, item.id, verified.covers(before, undo)) {
            return false;
        }
        match stroke.as_mut().filter(|s| s.revision == before) {
            Some(cached) if cached.slot == slot => {
                // The slot still owns the same command. Move only its geometry.
                if insert {
                    let shape = cached.detached.take().unwrap_or_else(|| item.shape.clone());
                    self.insert_at(index, Annotation { shape, layer: item.layer.clone(), ..*item });
                } else {
                    if self.items.get(index).map(|a| a.id) != Some(item.id) {
                        return false;
                    }
                    cached.detached = Some(self.items.remove(index).shape);
                    self.mark_edit(LayerEdit::Remove { index, id: item.id });
                }
                cached.remaining_points = item.stroke_len().unwrap_or(0);
                cached.skipped_stroke = false;
                cached.revision = self.revision;
            }
            other => {
                if insert {
                    self.insert_at(index, item.clone());
                } else if !self.discard_at(index, item.id) {
                    return false;
                }
                let restored = if insert { item.stroke_len() } else { None };
                match (other.filter(|s| s.id != item.id), restored) {
                    (Some(cached), Some(len)) if cached.remaining_points != 0 && len <= cached.remaining_points => {
                        cached.remaining_points -= len;
                        cached.skipped_stroke = true;
                        cached.revision = self.revision;
                    }
                    (_, Some(len)) => {
                        *stroke = Some(StrokeReplay {
                            slot,
                            id: item.id,
                            revision: self.revision,
                            remaining_points: len,
                            skipped_stroke: false,
                            detached: None,
                        });
                    }
                    (Some(cached), None) => {
                        // Replaying just a shorter stroke must still take over on its next restore.
                        if cached.skipped_stroke && !insert && item.stroke_len().is_some() {
                            cached.remaining_points = 0;
                        }
                        cached.revision = self.revision;
                    }
                    (None, None) => {}
                }
            }
        }
        verified.replayed(before, self.revision, undo);
        true
    }

    fn replay(&mut self, history: &mut History, slot: usize, undo: bool) -> bool {
        match &mut history.steps[slot] {
            Step::Command(cmd) => self.replay_command(cmd, undo, slot, &mut history.stroke, &mut history.verified),
            Step::Review(change) => {
                if !self.review.swap(change) {
                    return false;
                }
                self.revision += 1;
                if let Some(stroke) = &mut history.stroke {
                    stroke.follow(self.revision - 1, self.revision);
                }
                history.verified.replayed_edit(self.revision, undo);
                true
            }
            Step::Replace { index, other } => {
                // Untracked edits can shift a layer without changing its id.
                if self.items.get(*index).map(|a| a.id) != Some(other.id) {
                    let Some(current) = self.index_of(other.id) else { return false };
                    *index = current;
                }
                std::mem::swap(&mut self.items[*index], other);
                self.mark_edit(LayerEdit::Replace(*index));
                // The swap puts the original buffer back on the return trip.
                if let Some(stroke) = &mut history.stroke {
                    stroke.follow(self.revision - 1, self.revision);
                }
                history.verified.replayed_edit(self.revision, undo);
                true
            }
            Step::Tail { start, ids, detached } => {
                let before = self.revision;
                let attached = detached.is_empty();
                if !history.verified.covers(before, undo) {
                    if attached {
                        let Some(tail) = self.items.get(*start..) else { return false };
                        if !tail.iter().map(|a| a.id).eq(ids.iter().copied()) {
                            return false;
                        }
                    } else {
                        if self.items.len() != *start {
                            return false;
                        }
                        // Check for collisions in the surviving prefix before restoring.
                        if *start != 0 && self.items.iter().any(|a| added_group_contains(ids, a.id)) {
                            return false;
                        }
                    }
                }
                let old_len = self.items.len();
                if *start == 0 {
                    std::mem::swap(&mut self.items, detached);
                } else if attached {
                    detached.extend(self.items.drain(*start..));
                } else {
                    self.items.append(detached);
                }
                self.mark_tail(old_len);
                if let Some(stroke) = &mut history.stroke {
                    stroke.follow(before, self.revision);
                }
                history.verified.replayed(before, self.revision, undo);
                true
            }
        }
    }

    fn can_insert(&self, index: usize, id: AnnotationId, known_absent: bool) -> bool {
        if index > self.items.len() {
            return false;
        }
        if known_absent {
            return true;
        }
        // Restoring the most recently removed id cannot collide until
        // another edit advances the revision.
        let just_removed = matches!(self.layer_hint,
            LayerHint::Single { at, edit: LayerEdit::Remove { id: removed, .. }, .. }
                if at == self.revision && removed == id);
        just_removed || self.index_of(id).is_none()
    }

    fn insert_at(&mut self, index: usize, item: Annotation) {
        let id = item.id;
        self.items.insert(index, item);
        self.next_id = self.next_id.max(id + 1);
        self.mark_edit(LayerEdit::Insert(index));
    }

    // History already owns its snapshot. Drop a discarded top layer in
    // place, without moving its geometry through an Option<Annotation>.
    fn discard_at(&mut self, index: usize, id: AnnotationId) -> bool {
        if index.checked_add(1) != Some(self.items.len()) {
            return self.remove_at(index, id).is_some();
        }
        if self.items[index].id != id {
            return false;
        }
        self.items.truncate(index);
        self.mark_edit(LayerEdit::Remove { index, id });
        true
    }

    fn remove_at(&mut self, index: usize, id: AnnotationId) -> Option<Annotation> {
        if self.items.get(index)?.id != id {
            return None;
        }
        let removed = if index + 1 == self.items.len() { self.items.pop()? } else { self.items.remove(index) };
        self.mark_edit(LayerEdit::Remove { index, id });
        Some(removed)
    }

    /// Apply either direction without materializing an inverse command.
    /// Only snapshots entering the live document need to be cloned.
    fn apply(&mut self, cmd: &Command, undo: bool) -> bool {
        let edit = match (cmd, undo) {
            (Command::Insert { index, item }, false) | (Command::Delete { index, item }, true) => {
                if !self.can_insert(*index, item.id, false) {
                    return false;
                }
                self.insert_at(*index, item.clone());
                return true;
            }
            (Command::Delete { index, item }, false) | (Command::Insert { index, item }, true) => {
                return self.discard_at(*index, item.id);
            }
            (Command::Replace { before, after }, _) => match self.index_of(before.id) {
                Some(i) if before.id == after.id => {
                    self.items[i] = if undo { before } else { after }.clone();
                    LayerEdit::Replace(i)
                }
                _ => return false,
            },
            (Command::Reorder { id, from, to }, _) => {
                let (from, to) = if undo { (to, from) } else { (from, to) };
                if self.items.get(*from).map(|a| a.id) != Some(*id) || *to >= self.items.len() {
                    return false;
                }
                if from < to {
                    self.items[*from..=*to].rotate_left(1);
                } else {
                    self.items[*to..=*from].rotate_right(1);
                }
                LayerEdit::Reorder { from: *from, to: *to }
            }
            (Command::Crop { before, after }, _) => {
                let crop = if undo { before } else { after };
                self.crop = crop.and_then(|r| r.normalized().intersection(&self.canvas()));
                self.revision += 1;
                return true;
            }
            (Command::Batch(cmds), _) => {
                // The commands already encode the rollback log. Undo walks
                // backwards, so its completed suffix rolls back forwards.
                let at = |i: usize| &cmds[if undo { cmds.len() - 1 - i } else { i }];
                for i in 0..cmds.len() {
                    if !self.apply(at(i), undo) {
                        for done in (0..i).rev() {
                            self.apply(at(done), !undo);
                        }
                        return false;
                    }
                }
                // A batch's final child cannot stand in for the entire batch.
                self.advance_layers(1);
                return true;
            }
        };
        self.mark_edit(edit);
        true
    }
}

impl Document {
    // -- conveniences (each one undo step) ---------------------------------------

    /// Add an annotation on top. Returns its id.
    pub fn add(&mut self, shape: Shape, style: Style) -> AnnotationId {
        let id = self.new_id();
        let index = self.state.items.len();
        self.execute(Command::Insert { index, item: Annotation { layer: Default::default(), id, shape, style } });
        id
    }

    /// Add several annotations on top as **one** undo step. Returns their
    /// ids (empty, and no history entry, when `shapes` is empty).
    pub fn add_many(&mut self, shapes: Vec<Shape>, style: Style) -> Vec<AnnotationId> {
        let count = shapes.len();
        if count == 0 {
            return Vec::new();
        }
        let start = self.state.items.len();
        let mut ids = Vec::with_capacity(count);
        self.state.items.reserve(count);
        for shape in shapes {
            let id = self.new_id();
            ids.push(id);
            self.state.items.push(Annotation { layer: Default::default(), id, shape, style });
        }
        self.push_tail(start, ids.clone(), Vec::new());
        ids
    }

    fn push_tail(&mut self, old_len: usize, ids: Vec<AnnotationId>, detached: Vec<Annotation>) {
        let start = old_len.min(self.state.items.len());
        let before = self.state.revision;
        self.state.mark_tail(old_len);
        self.history.verified.pushed(before, self.state.revision);
        self.history.push(Step::Tail { start, ids, detached }, Some((before, self.state.revision)));
    }

    pub fn remove(&mut self, id: AnnotationId) -> bool {
        let Some(index) = self.index_of(id) else { return false };
        if self.state.items[index].layer.locked {
            return false;
        }
        let Some(item) = self.state.remove_at(index, id) else { return false };
        if item.stroke_len().is_some() {
            self.history.push_applied(Command::Delete { index, item: item.clone() }, self.state.revision);
            self.history.stroke = Some(StrokeReplay {
                slot: self.history.cursor - 1,
                id,
                revision: self.state.revision,
                remaining_points: 0,
                skipped_stroke: false,
                detached: Some(item.shape),
            });
        } else {
            self.history.push_applied(Command::Delete { index, item }, self.state.revision);
        }
        true
    }

    /// Replace an annotation's contents as one undo step.
    pub fn update(&mut self, id: AnnotationId, f: impl FnOnce(&mut Annotation)) -> bool {
        let Some(index) = self.index_of(id) else { return false };
        if self.state.items[index].layer.locked {
            return false;
        }
        self.update_at(index, f)
    }

    // The layer manager can unlock a protected item. Normal content
    // edits go through update(), including keyboard and toolbar edits.
    pub(super) fn update_at(&mut self, index: usize, f: impl FnOnce(&mut Annotation)) -> bool {
        let id = self.state.items[index].id;
        let mut after = self.state.items[index].clone();
        f(&mut after);
        after.id = id;
        if self.state.items[index] == after {
            return false;
        }
        let other = std::mem::replace(&mut self.state.items[index], after);
        self.state.mark_edit(LayerEdit::Replace(index));
        self.history.push_replace(index, other, self.state.revision);
        true
    }

    /// Finish a move or resize without copying the live geometry.
    pub(super) fn record_change(&mut self, before: Annotation) {
        let Some(index) = self.index_of(before.id) else { return };
        if self.state.items[index] != before {
            // The live gesture already advanced layer_revision. Preserve the
            // replacement hint for consumers tracking individual revisions.
            self.state.revision += 1;
            // The gesture supplied its own snapshot, unlike update's live swap.
            self.history.stroke = None;
            self.history.push_replace(index, before, self.state.revision);
            self.state.layer_hint =
                LayerHint::Single { at: self.state.revision, edit: LayerEdit::Replace(index), previous: None };
        }
    }

    pub fn bring_to_front(&mut self, id: AnnotationId) -> bool {
        match self.index_of(id).filter(|&i| !self.state.items[i].layer.locked) {
            Some(from) => self.execute(Command::Reorder { id, from, to: self.state.items.len() - 1 }),
            None => false,
        }
    }

    pub fn send_to_back(&mut self, id: AnnotationId) -> bool {
        match self.index_of(id).filter(|&i| !self.state.items[i].layer.locked) {
            Some(from) => self.execute(Command::Reorder { id, from, to: 0 }),
            None => false,
        }
    }

    pub fn set_crop(&mut self, crop: Option<Rect>) -> bool {
        let after = crop.and_then(|r| r.normalized().intersection(&self.canvas())).filter(|r| *r != self.canvas());
        self.execute(Command::Crop { before: self.state.crop, after })
    }

    /// Delete everything (one undo step).
    pub fn clear(&mut self) -> bool {
        if self.items().iter().any(|a| a.layer.locked) {
            return false;
        }
        let count = self.state.items.len();
        if count == 0 {
            return false;
        }
        let ids = self.state.items.iter().map(|a| a.id).collect();
        let detached = std::mem::take(&mut self.state.items);
        self.push_tail(count, ids, detached);
        true
    }

    // -- untracked edits for live gestures ----------------------------------------

    /// Insert without history (start of a creation drag).
    pub fn insert_untracked(&mut self, item: Annotation) {
        if self.get(item.id).is_none() {
            self.state.next_id = self.state.next_id.max(item.id + 1);
            let index = self.state.items.len();
            self.state.items.push(item);
            self.state.mark_edit(LayerEdit::Insert(index));
        }
    }

    /// Replace without history (during a drag).
    pub fn set_untracked(&mut self, item: Annotation) {
        if let Some(i) = self.index_of(item.id) {
            if self.state.items[i] != item {
                self.state.items[i] = item;
                self.state.mark_edit(LayerEdit::Replace(i));
            }
        }
    }

    fn stroke_mut(&mut self, index: usize) -> Option<&mut Vec<Point>> {
        match &mut self.state.items.get_mut(index)?.shape {
            Shape::Pen { points } | Shape::Highlighter { points } => Some(points),
            _ => None,
        }
    }

    /// Append at the index resolved for this drag, before any layer reorder.
    /// Only this operation guarantees an unchanged prefix and style.
    pub(super) fn append_stroke_untracked(&mut self, index: usize, at: Point) {
        let Some(points) = self.stroke_mut(index) else { return };
        points.push(at);
        self.state.advance_layers(1);
        self.state.layer_hint = LayerHint::StrokeAppend { at: self.state.revision, index };
    }

    /// Keep the live stroke's allocation across pointer events. The callback
    /// must report whether it changed the points so the layer hint stays valid.
    pub(super) fn edit_stroke_untracked(&mut self, id: AnnotationId, edit: impl FnOnce(&mut Vec<Point>) -> bool) {
        let Some(index) = self.index_of(id) else { return };
        let Some(points) = self.stroke_mut(index) else { return };
        if edit(points) {
            self.state.mark_edit(LayerEdit::Replace(index));
        }
    }

    /// Remove without history (a creation drag that was too small).
    pub fn remove_untracked(&mut self, id: AnnotationId) -> Option<Annotation> {
        let i = self.index_of(id)?;
        self.state.remove_at(i, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::style::PALETTE;

    fn rect_shape(x: f64) -> Shape {
        Shape::Rect { rect: Rect::new(x, 0.0, 10.0, 10.0), rounded: false }
    }

    fn doc() -> Document {
        Document::new(Size::new(200.0, 100.0))
    }

    #[test]
    fn only_synchronized_gestures_and_crops_can_skip_layer_work() {
        let mut d = doc();
        let item =
            Annotation { layer: Default::default(), id: d.new_id(), shape: rect_shape(0.0), style: Style::default() };
        d.insert_untracked(item.clone());
        let drawn = d.revision();
        d.record(Command::Insert { index: 0, item: item.clone() });
        assert!(d.set_crop(Some(Rect::new(5.0, 0.0, 40.0, 40.0))));
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.layer_changes_since(drawn), LayerChanges::Unchanged);
        assert_eq!(d.layer_changes_since(drawn - 1), LayerChanges::Single(LayerEdit::Insert(0)));
        assert_eq!(d.layer_edit_since(drawn - 1), None);
        assert_eq!(d.layer_changes_since(d.revision() + 1), LayerChanges::Reconcile);

        let before_move = d.revision();
        d.set_untracked(Annotation { shape: rect_shape(20.0), ..item.clone() });
        let moved = d.revision();
        d.record_change(item);
        assert_eq!(d.layer_changes_since(moved), LayerChanges::Unchanged);
        assert_eq!(d.layer_changes_since(before_move), LayerChanges::Reconcile);
        assert_eq!(d.layer_edit_pair_since(before_move), None);
        assert!(d.undo());
        assert_eq!(d.layer_changes_since(moved), LayerChanges::Reconcile);
        assert_eq!(d.layer_edit_pair_since(moved), None);
        let undone = d.revision();
        assert!(d.redo());
        assert_eq!(d.layer_changes_since(undone), LayerChanges::Single(LayerEdit::Replace(0)));
    }

    #[test]
    fn layer_pair_tracks_only_two_adjacent_mutations_in_execution_order() {
        use LayerEdit::{Reorder, Replace};
        let mut d = doc();
        let ids = d.add_many(vec![rect_shape(0.0), rect_shape(10.0)], Style::default());
        let start = d.revision();
        assert!(d.update(ids[1], |a| a.style.opacity = 45));
        assert_eq!(d.layer_edit_pair_since(start - 1), None); // batch
        assert!(d.send_to_back(ids[1]));
        let moved = d.revision();
        assert_eq!(d.layer_edit_pair_since(start), Some([Replace(1), Reorder { from: 1, to: 0 }]));
        assert_eq!(d.layer_changes_since(start), LayerChanges::Reconcile);
        assert_eq!(d.layer_edit_pair_since(moved - 1), None);
        assert_eq!(d.layer_edit_pair_since(u64::MAX), None);
        assert!(d.undo() && d.undo());
        assert_eq!(d.layer_edit_pair_since(moved), Some([Reorder { from: 0, to: 1 }, Replace(1)]));
        assert_eq!(d.layer_edit_pair_since(start), None);

        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 40.0, 40.0))));
        assert_eq!(d.layer_edit_pair_since(moved), None);
        assert!(d.send_to_back(ids[1]));
        assert_eq!(d.layer_edit_pair_since(moved + 2), None);
    }

    #[test]
    fn stroke_append_keeps_its_single_sample_hint_and_can_start_a_pair() {
        let mut d = doc();
        let pen = d.add(Shape::Pen { points: vec![Point::ZERO] }, Style::default());
        let drawn = d.revision();
        d.append_stroke_untracked(0, Point::new(1.0, 2.0));
        d.append_stroke_untracked(0, Point::new(3.0, 4.0));
        assert_eq!(d.layer_edit_pair_since(drawn), None);
        assert_eq!(d.stroke_append_since(drawn), None);
        assert_eq!(d.stroke_append_since(drawn + 1), Some(0));

        assert!(d.update(pen, |a| a.style.opacity = 45));
        assert_eq!(d.stroke_append_since(drawn + 2), None);
        assert_eq!(d.layer_edit_pair_since(drawn + 1), Some([LayerEdit::Replace(0); 2]));
    }

    #[test]
    fn removed_by_replay_checks_both_group_bounds_and_falls_back_after_missed_edits() {
        let mut d = doc();
        let style = Style::default();
        let old = d.add(rect_shape(0.0), style);
        let ids = d.add_many(vec![rect_shape(1.0), rect_shape(2.0)], style);
        assert!(d.undo());

        // Replace the prefix while the group is detached. The surviving ID
        // can now be higher than every ID in the removed group.
        let earlier = d.revision();
        d.remove_untracked(old).unwrap();
        let new = d.new_id();
        d.insert_untracked(Annotation { layer: Default::default(), id: new, shape: rect_shape(3.0), style });
        assert!(d.redo());
        let attached = d.revision();
        assert!(d.undo());
        assert!(!d.removed_by_replay(attached, new));
        assert!(d.removed_by_replay(attached, ids[1]));
        assert!(d.removed_by_replay(earlier, old));
    }

    #[test]
    fn wrapped_group_ids_preserve_selection_and_collision_checks() {
        let mut d = doc();
        let style = Style::default();
        let prefix = d.add(rect_shape(0.0), style);
        // Model the group directly so this also runs with overflow checks on.
        let ids = vec![AnnotationId::MAX, 0];
        d.state.items.extend(ids.iter().map(|&id| Annotation {
            layer: Default::default(),
            id,
            shape: rect_shape(1.0),
            style,
        }));
        d.push_tail(1, ids, Vec::new());
        let before = d.revision();
        assert!(d.undo());
        assert!(!d.removed_by_replay(before, prefix));
        assert!(d.removed_by_replay(before, AnnotationId::MAX));
        assert!(d.removed_by_replay(before, 0));
        d.remove_untracked(prefix).unwrap();
        d.insert_untracked(Annotation { layer: Default::default(), id: 0, shape: rect_shape(2.0), style });
        assert!(!d.redo());
        assert!(d.history().can_redo());
    }

    #[test]
    fn tail_hint_requires_the_exact_pre_batch_revision() {
        let mut d = doc();
        let style = Style::default();
        let id = d.add(rect_shape(0.0), style);
        let before = d.revision();
        d.add_many(vec![rect_shape(10.0), rect_shape(20.0)], style);
        let added = d.revision();
        assert_eq!(added, before + 3);
        assert_eq!(d.layer_tail_since(before), Some(1));
        assert_eq!(d.layer_tail_since(before - 1), None);
        assert_eq!(d.layer_tail_since(before + 1), None);
        assert_eq!(d.layer_tail_since(added), None);
        assert_eq!(d.layer_edit_since(before), None);
        assert!(d.undo());
        assert_eq!(d.layer_tail_since(added), Some(3));
        assert_eq!(d.layer_tail_since(before), None);
        let removed = d.revision();
        assert!(d.redo());
        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 40.0, 40.0))));
        assert_eq!(d.layer_tail_since(removed), Some(1));
        assert!(d.update(id, |a| a.style.opacity = 42));
        assert_eq!(d.layer_tail_since(removed), None);
        let full = d.revision();
        assert!(d.clear());
        assert_eq!(d.layer_tail_since(full), Some(3));
        let empty = d.revision();
        assert!(d.undo());
        assert_eq!(d.layer_tail_since(empty), Some(0));
        assert!(d.execute(Command::Batch(vec![Command::Reorder { id, from: 0, to: 2 }])));
        assert_eq!(d.layer_tail_since(empty), None);
    }

    #[test]
    fn a_trailing_crop_never_masks_changes_to_the_layer_list() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        let mut previous = d.revision();
        d.add_many(vec![rect_shape(10.0), rect_shape(20.0)], Style::default());
        let mut changed = |d: &Document| {
            assert_eq!(d.layer_changes_since(previous), LayerChanges::Reconcile);
            previous = d.revision();
            assert_eq!(d.layer_changes_since(previous), LayerChanges::Unchanged);
        };
        changed(&d);
        assert!(d.undo());
        changed(&d);
        assert!(d.redo());
        changed(&d);
        assert!(d.clear());
        changed(&d);
        assert!(d.undo());
        changed(&d);
        let crop = Command::Crop { before: None, after: Some(Rect::new(0.0, 0.0, 40.0, 40.0)) };
        assert!(d.execute(Command::Batch(vec![Command::Reorder { id, from: 0, to: 2 }, crop])));
        changed(&d);
        assert!(d.undo());
        changed(&d);
    }

    #[test]
    fn replacement_hint_requires_one_in_place_revision() {
        let mut d = doc();
        let ids = d.add_many(vec![rect_shape(0.0), rect_shape(20.0)], Style::default());
        let start = d.revision();
        assert_eq!(d.replacement_since(start - 1), None);
        let before = d.items()[1].clone();
        let mut after = before.clone();
        after.shape = rect_shape(30.0);
        d.set_untracked(after.clone());
        assert_eq!(d.replacement_since(start), Some(1));
        d.set_untracked(after.clone());
        assert_eq!(d.replacement_since(d.revision()), None);
        d.record_change(before.clone());
        assert_eq!(d.replacement_since(start), None);
        assert_eq!(d.replacement_since(start + 1), Some(1));
        // Compact history must use the current position after an untracked deletion.
        d.remove_untracked(ids[0]).unwrap();
        assert_eq!(d.replacement_since(d.revision() - 1), None);
        assert!(d.undo());
        assert_eq!(d.replacement_since(d.revision() - 1), Some(0));
        assert_eq!(d.items()[0], before);
        let replace = Command::Replace { before, after };
        assert!(d.execute(replace.clone()));
        assert_eq!(d.replacement_since(d.revision() - 1), Some(0));
        assert!(d.execute(Command::Batch(vec![replace.inverse()])));
        assert_eq!(d.replacement_since(d.revision() - 1), None);
        assert!(d.update(ids[1], |a| a.style.opacity = 35));
        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 50.0, 50.0))));
        assert_eq!(d.replacement_since(d.revision() - 1), None);
    }

    #[test]
    fn insert_and_remove_hints_follow_history_and_live_creation() {
        let mut d = doc();
        let ids = d.add_many(vec![rect_shape(0.0), rect_shape(20.0)], Style::default());
        let rev = d.revision();
        let id = ids[0];
        let removed = LayerEdit::Remove { index: 0, id };
        assert!(d.remove(id));
        assert_eq!(d.layer_edit_since(rev), Some(removed));
        assert_eq!(d.replacement_since(rev), None);
        assert_eq!(d.get(id), None);
        assert!(d.undo());
        assert_eq!(d.layer_edit_since(rev), None);
        assert_eq!(d.layer_edit_since(rev + 1), Some(LayerEdit::Insert(0)));
        assert_eq!(d.index_of(id), Some(0));
        assert!(d.redo());
        assert_eq!(d.layer_edit_since(rev + 2), Some(removed));

        let id = d.new_id();
        let item = Annotation { layer: Default::default(), id, shape: rect_shape(40.0), style: Style::default() };
        d.insert_untracked(item.clone());
        assert_eq!(d.layer_edit_since(rev + 3), Some(LayerEdit::Insert(1)));
        d.insert_untracked(item.clone());
        assert_eq!(d.revision(), rev + 4);
        assert_eq!(d.remove_untracked(id), Some(item.clone()));
        assert_eq!(d.layer_edit_since(rev + 4), Some(LayerEdit::Remove { index: 1, id }));
        assert_eq!(d.get(id), None);
        let insert = Command::Insert { index: 1, item };
        assert!(d.execute(Command::Batch(vec![insert.clone()])));
        assert_eq!(d.layer_edit_since(rev + 5), None);
        assert_eq!(d.layer_edit_since(rev + 6), None);
        assert!(!d.execute(insert));
        assert_eq!(d.revision(), rev + 7);
    }

    #[test]
    fn reorder_hint_tracks_only_one_valid_move() {
        let mut d = doc();
        let ids = d.add_many((0..5).map(|i| rect_shape(f64::from(i))).collect(), Style::default());
        let start = d.revision();
        let cmd = Command::Reorder { id: ids[1], from: 1, to: 3 };
        assert!(d.execute(cmd.clone()));
        assert_eq!(d.revision(), start + 1);
        assert_eq!(d.layer_edit_since(start), Some(LayerEdit::Reorder { from: 1, to: 3 }));
        assert_eq!(d.replacement_since(start), None);
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), [ids[0], ids[2], ids[3], ids[1], ids[4]]);
        assert!(!d.execute(cmd.clone())); // stale source
        assert!(!d.execute(Command::Reorder { id: ids[1], from: 3, to: 5 }));
        assert!(!d.execute(Command::Reorder { id: ids[1], from: usize::MAX, to: 1 }));
        assert_eq!(d.revision(), start + 1);
        assert!(d.undo());
        assert_eq!(d.layer_edit_since(start + 1), Some(LayerEdit::Reorder { from: 3, to: 1 }));
        assert_eq!(d.layer_edit_since(start), None);
        assert!(d.redo());
        assert_eq!(d.layer_edit_since(start + 2), Some(LayerEdit::Reorder { from: 1, to: 3 }));
        assert!(d.execute(Command::Batch(vec![cmd.inverse()])));
        assert_eq!(d.layer_edit_since(d.revision() - 1), None);
        assert_eq!(d.layer_edit_since(start + 3), None);
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn add_undo_redo() {
        let mut d = doc();
        let a = d.add(rect_shape(0.0), Style::default());
        let b = d.add(rect_shape(20.0), Style::default());
        assert_eq!(d.items().len(), 2);
        assert!(d.undo());
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), vec![a]);
        assert!(d.redo());
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), vec![a, b]);
        assert!(!d.redo());
        assert!(d.undo() && d.undo());
        assert!(d.items().is_empty());
        assert!(!d.undo());
    }

    #[test]
    fn new_command_clears_redo() {
        let mut d = doc();
        d.add(rect_shape(0.0), Style::default());
        d.undo();
        assert!(d.history().can_redo());
        d.add(rect_shape(5.0), Style::default());
        assert!(!d.history().can_redo());
    }

    #[test]
    fn ids_are_never_reused_across_undo() {
        let mut d = doc();
        let a = d.add(rect_shape(0.0), Style::default());
        d.undo();
        let b = d.add(rect_shape(0.0), Style::default());
        assert_ne!(a, b);
    }

    #[test]
    fn delete_restores_at_same_z_index() {
        let mut d = doc();
        let ids: Vec<_> = (0..3).map(|i| d.add(rect_shape(i as f64 * 20.0), Style::default())).collect();
        assert!(d.remove(ids[1]));
        assert_eq!(d.items().len(), 2);
        d.undo();
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn update_is_one_step_and_noop_updates_are_not_recorded() {
        let mut d = doc();
        let a = d.add(rect_shape(0.0), Style::default());
        let n = d.history().undo_len();
        assert!(!d.update(a, |_| {}));
        assert_eq!(d.history().undo_len(), n);
        assert!(d.update(a, |x| x.style.color = PALETTE[2]));
        assert_eq!(d.get(a).unwrap().style.color, PALETTE[2]);
        d.undo();
        assert_eq!(d.get(a).unwrap().style.color, PALETTE[0]);
    }

    #[test]
    fn z_order_and_hit_testing_prefers_topmost() {
        let mut d = doc();
        let s = Style::default();
        let a = d.add(Shape::Redact { rect: Rect::new(0.0, 0.0, 50.0, 50.0), mode: Default::default() }, s);
        let b = d.add(Shape::Redact { rect: Rect::new(25.0, 25.0, 50.0, 50.0), mode: Default::default() }, s);
        assert_eq!(d.hit_test(Point::new(30.0, 30.0), 0.0), Some(b));
        assert!(d.send_to_back(b));
        assert_eq!(d.hit_test(Point::new(30.0, 30.0), 0.0), Some(a));
        assert!(d.bring_to_front(b));
        assert_eq!(d.hit_test(Point::new(30.0, 30.0), 0.0), Some(b));
        d.undo();
        assert_eq!(d.items()[0].id, b);
        assert_eq!(d.hit_test(Point::new(150.0, 90.0), 0.0), None);
    }

    #[test]
    fn steps_renumber_on_delete_and_undo() {
        let mut d = doc();
        let s = Style::default();
        let step = |x| Shape::Step { center: Point::new(x, 10.0) };
        let one = d.add(step(10.0), s);
        d.add(rect_shape(50.0), s);
        let two = d.add(step(30.0), s);
        let three = d.add(step(60.0), s);
        assert_eq!(d.next_step_number(), 4);
        assert_eq!([d.step_number(one), d.step_number(two), d.step_number(three)], [Some(1), Some(2), Some(3)]);
        d.remove(two);
        assert_eq!(d.step_number(three), Some(2));
        assert_eq!(d.next_step_number(), 3);
        d.undo();
        assert_eq!(d.step_number(three), Some(3));
        // Z-order changes do not renumber.
        d.send_to_back(three);
        assert_eq!(d.step_number(three), Some(3));
        assert_eq!(d.step_number(d.items()[2].id), None, "a rect has no number");
    }

    #[test]
    fn streamed_and_collected_ops_match_individual_items_across_edits() {
        let check = |doc: &Document| {
            let expected: Vec<_> = doc.items().iter().map(|a| (a.id, doc.render_item(a.id))).collect();
            let mut replay = Vec::new();
            doc.for_each_rendered(|id, ops| replay.push((id, ops.to_vec())));
            assert_eq!(replay, expected);
            assert_eq!(doc.render_all(), expected);
            for (a, step) in doc.items_with_steps() {
                assert_eq!(step, doc.step_number(a.id));
            }
        };
        let mut d = doc();
        check(&d);
        let style = Style::default();
        let badge = Shape::Step { center: Point::new(20.0, 12.0) };
        let first = d.add(badge.clone(), style);
        let rect = d.add(rect_shape(18.0), style);
        // A degenerate arrow still visits its layer with an empty op list.
        d.add(Shape::Arrow { start: Point::ZERO, end: Point::ZERO, control: None }, style);
        let last = d.add(badge.clone(), style);
        check(&d);
        assert!(d.send_to_back(last));
        check(&d);
        assert!(d.update(rect, |a| a.shape = badge));
        assert!(d.remove(first));
        check(&d);
        assert!(d.undo());
        check(&d);
        assert!(d.redo());
        check(&d);
    }

    #[test]
    fn crop_is_clamped_and_undoable() {
        let mut d = doc();
        assert!(d.set_crop(Some(Rect::new(-10.0, 10.0, 100.0, 200.0))));
        assert_eq!(d.crop(), Some(Rect::new(0.0, 10.0, 90.0, 90.0)));
        assert_eq!(d.visible_rect(), Rect::new(0.0, 10.0, 90.0, 90.0));
        // Cropping to the whole canvas means "uncropped".
        assert!(d.set_crop(Some(d.canvas())));
        assert_eq!(d.crop(), None);
        d.undo();
        assert_eq!(d.crop(), Some(Rect::new(0.0, 10.0, 90.0, 90.0)));
        d.undo();
        assert_eq!(d.crop(), None);
        assert!(!d.set_crop(None), "no-op");
    }

    #[test]
    fn live_gestures_record_one_step() {
        let mut d = doc();
        let id = d.new_id();
        let mut item = Annotation { layer: Default::default(), id, shape: rect_shape(0.0), style: Style::default() };
        d.insert_untracked(item.clone());
        for x in 1..20 {
            item.shape = rect_shape(x as f64);
            d.set_untracked(item.clone());
        }
        d.record(Command::Insert { index: 0, item: item.clone() });
        assert_eq!(d.history().undo_len(), 1);
        d.undo();
        assert!(d.items().is_empty());
        d.redo();
        assert_eq!(d.get(id), Some(&item));
    }

    #[test]
    fn batch_is_atomic() {
        let mut d = doc();
        let a = d.add(rect_shape(0.0), Style::default());
        let item = d.get(a).unwrap().clone();
        let bad = Command::Batch(vec![
            Command::Delete { index: 0, item: item.clone() },
            Command::Delete { index: 0, item: item.clone() }, // already gone
        ]);
        assert!(!d.execute(bad));
        assert_eq!(d.items().len(), 1, "rolled back");
        assert!(d.clear());
        assert!(d.items().is_empty());
        d.undo();
        assert_eq!(d.items().len(), 1);
        assert!(!doc().clear());
    }

    #[test]
    fn single_replay_keeps_the_recorded_stroke_and_rechecks_duplicate_ids() {
        let mut d = doc();
        let id = d.add(Shape::Pen { points: vec![Point::ZERO, Point::new(4.0, 8.0)] }, Style::default());
        let original = d.get(id).unwrap().clone();
        let modified = Annotation { shape: rect_shape(5.0), ..original.clone() };
        d.set_untracked(modified.clone());
        assert!(d.undo());
        assert_eq!(d.index_of(id), None);
        d.insert_untracked(modified.clone());
        let rev = d.revision();
        assert!(!d.redo());
        assert_eq!(d.revision(), rev);
        assert_eq!(d.remove_untracked(id), Some(modified.clone()));
        assert!(d.redo());
        assert_eq!(d.items(), std::slice::from_ref(&original));

        assert!(d.remove(id));
        assert!(d.undo());
        d.set_untracked(modified);
        assert!(d.redo());
        assert!(d.undo());
        assert_eq!(d.items(), &[original]);
    }

    #[test]
    fn stroke_replay_moves_the_same_buffer_through_insert_and_delete() {
        let points = vec![Point::ZERO, Point::new(4.0, 8.0)];
        for shape in [Shape::Pen { points: points.clone() }, Shape::Highlighter { points }] {
            let mut d = doc();
            let id = d.add(shape, Style::default());
            let original = d.items()[0].clone();
            let buffer = |d: &Document| match &d.items()[0].shape {
                Shape::Pen { points } | Shape::Highlighter { points } => points.as_ptr(),
                _ => panic!("expected a stroke"),
            };
            let live = buffer(&d);
            for _ in 0..3 {
                let rev = d.revision();
                assert!(d.undo());
                assert_eq!(d.layer_edit_since(rev), Some(LayerEdit::Remove { index: 0, id }));
                assert!(d.redo());
                assert_eq!(d.layer_edit_since(rev + 1), Some(LayerEdit::Insert(0)));
                assert_eq!(buffer(&d), live);
                assert_eq!(d.items()[0], original);
            }

            let above = d.add(rect_shape(8.0), Style::default());
            assert!(d.remove(id));
            for _ in 0..3 {
                assert!(d.undo());
                assert_eq!(buffer(&d), live);
                assert_eq!(d.items()[0], original);
                assert_eq!(d.items()[1].id, above);
                assert!(d.redo());
                assert_eq!(d.items()[0].id, above);
            }
        }
    }

    #[test]
    fn stroke_buffer_returns_through_swaps_reorder_crop_and_clear() {
        let mut d = doc();
        d.add(rect_shape(1.0), Style::default());
        let id = d.add(Shape::Pen { points: vec![Point::ZERO, Point::new(3.0, 4.0)] }, Style::default());
        let original = d.get(id).unwrap().clone();
        let buffer = |shape: &Shape| match shape {
            Shape::Pen { points } => points.as_ptr(),
            _ => panic!("expected the original pen"),
        };
        let live = buffer(&d.get(id).unwrap().shape);
        assert!(d.update(id, |a| a.shape = rect_shape(2.0)));
        assert!(d.send_to_back(id));
        assert!(d.set_crop(Some(Rect::new(1.0, 2.0, 50.0, 40.0))));
        d.add_many(vec![rect_shape(3.0), rect_shape(4.0)], Style::default());
        assert!(d.clear());
        for _ in 0..3 {
            assert!((0..5).all(|_| d.undo()));
            assert_eq!(d.get(id), Some(&original));
            assert_eq!(buffer(&d.get(id).unwrap().shape), live);
            assert!(d.undo());
            let cached = d.history().stroke.as_ref().unwrap();
            assert_eq!(buffer(cached.detached.as_ref().unwrap()), live);
            assert!(d.redo());
            assert_eq!(buffer(&d.get(id).unwrap().shape), live);
            assert!((0..5).all(|_| d.redo()));
            assert!(d.items().is_empty());
        }
    }

    #[test]
    fn paired_strokes_reuse_the_larger_buffer_in_both_directions() {
        let points = |shape: &Shape| match shape {
            Shape::Pen { points } | Shape::Highlighter { points } => points.as_ptr(),
            _ => panic!("expected a stroke"),
        };
        for (pen, marker) in [(8, 2), (2, 8), (8, 8)] {
            let mut added = doc();
            let a = added.add(Shape::Pen { points: vec![Point::ZERO; pen] }, Style::default());
            let b = added.add(Shape::Highlighter { points: vec![Point::new(3.0, 4.0); marker] }, Style::default());
            let both = added.items().to_vec();
            let mut removed = Document::from_parts(added.size(), both.clone(), None).unwrap();
            assert!(removed.remove(b) && removed.remove(a));

            let check = |mut d: Document, detach: fn(&mut Document) -> bool, restore: fn(&mut Document) -> bool| {
                let mut previous = None;
                for _ in 0..3 {
                    assert!(detach(&mut d) && detach(&mut d));
                    assert!(d.is_empty());
                    if let Some((_, ptr)) = previous {
                        let cached = d.history().stroke.as_ref().unwrap();
                        assert_eq!(points(cached.detached.as_ref().unwrap()), ptr);
                    }
                    assert!(restore(&mut d) && restore(&mut d));
                    assert_eq!(d.items(), both);
                    let cached = d.history().stroke.as_ref().unwrap();
                    assert_eq!(cached.revision, d.revision());
                    let item = d.get(cached.id).unwrap();
                    assert_eq!(item.stroke_len(), Some(8));
                    let current = (cached.id, points(&item.shape));
                    if let Some(last) = previous {
                        assert_eq!(current, last);
                    }
                    previous = Some(current);
                }
            };
            check(added, Document::undo, Document::redo);
            assert!(removed.undo() && removed.undo());
            check(removed, Document::redo, Document::undo);
        }
    }

    #[test]
    fn consecutive_restores_share_one_stroke_budget() {
        let buffer = |shape: &Shape| match shape {
            Shape::Pen { points } => points.as_ptr(),
            _ => panic!("expected a pen"),
        };
        for lengths in [[8, 3, 5], [3, 5, 8]] {
            let mut added = doc();
            let ids = lengths.map(|len| {
                let points = vec![Point::new(len as f64, 1.0); len];
                let shape = if len == 8 { Shape::Pen { points } } else { Shape::Highlighter { points } };
                added.add(shape, Style::default())
            });
            let long = ids[if lengths[0] == 8 { 0 } else { 2 }];
            let expected = added.items().to_vec();
            let mut deleted = Document::from_parts(added.size(), expected.clone(), None).unwrap();
            assert!(ids.into_iter().rev().all(|id| deleted.remove(id)));
            assert!((0..3).all(|_| deleted.undo()));

            let check = |mut d: Document, detach: fn(&mut Document) -> bool, restore: fn(&mut Document) -> bool| {
                let mut previous = None;
                for _ in 0..3 {
                    assert!((0..3).all(|_| detach(&mut d)));
                    assert!(d.is_empty());
                    if let Some(ptr) = previous {
                        let cached = d.history().stroke.as_ref().unwrap();
                        assert_eq!(buffer(cached.detached.as_ref().unwrap()), ptr);
                    }
                    assert!((0..3).all(|_| restore(&mut d)));
                    assert_eq!(d.items(), expected);
                    assert_eq!(d.history().stroke.as_ref().unwrap().id, long);
                    let current = buffer(&d.get(long).unwrap().shape);
                    if let Some(ptr) = previous {
                        assert_eq!(current, ptr);
                    }
                    previous = Some(current);
                }
            };
            check(added, Document::undo, Document::redo);
            check(deleted, Document::redo, Document::undo);
        }
    }

    #[test]
    fn exceeding_the_remaining_point_budget_switches_strokes() {
        let mut d = doc();
        let [long, _, last] =
            [8, 3, 6].map(|len| d.add(Shape::Pen { points: vec![Point::ZERO; len] }, Style::default()));
        assert!(d.undo() && d.undo() && d.undo());
        assert!(d.redo() && d.redo());
        assert_eq!(d.history().stroke.as_ref().unwrap().id, long);
        assert!(d.redo());
        assert_eq!(d.history().stroke.as_ref().unwrap().id, last);
    }

    #[test]
    fn replaying_only_the_shorter_stroke_takes_back_the_cache() {
        let mut d = doc();
        let long = d.add(Shape::Pen { points: vec![Point::ZERO; 8] }, Style::default());
        let short = d.add(Shape::Highlighter { points: vec![Point::ZERO; 2] }, Style::default());
        assert!(d.undo() && d.undo() && d.redo() && d.redo());
        assert_eq!(d.history().stroke.as_ref().unwrap().id, long);
        assert!(d.undo() && d.redo());
        assert_eq!(d.history().stroke.as_ref().unwrap().id, short);
    }

    #[test]
    fn stroke_buffer_crosses_other_layers_on_both_sides_of_its_slot() {
        let mut d = doc();
        let other = d.add(rect_shape(1.0), Style::default());
        let id = d.add(Shape::Pen { points: vec![Point::new(1.0, 2.0)] }, Style::default());
        let buffer = |shape: &Shape| match shape {
            Shape::Pen { points } => points.as_ptr(),
            _ => panic!("expected a pen"),
        };
        let live = buffer(&d.get(id).unwrap().shape);
        let before = d.get(other).unwrap().clone();
        let after = Annotation { shape: rect_shape(2.0), ..before.clone() };
        assert!(d.execute(Command::Replace { before, after }));
        assert!(d.remove(other));
        d.add(rect_shape(3.0), Style::default());
        let final_items = d.items().to_vec();
        for _ in 0..3 {
            assert!((0..5).all(|_| d.undo()));
            assert!(d.is_empty());
            let cached = d.history().stroke.as_ref().unwrap();
            assert_eq!(cached.revision, d.revision());
            assert_eq!(buffer(cached.detached.as_ref().unwrap()), live);
            assert!((0..5).all(|_| d.redo()));
            assert_eq!(d.items(), final_items);
            assert_eq!(buffer(&d.get(id).unwrap().shape), live);
        }
    }

    #[test]
    fn deleted_marker_crosses_another_deletion_but_not_an_untracked_edit() {
        let mut d = doc();
        let other = d.add(rect_shape(1.0), Style::default());
        let id = d.add(Shape::Highlighter { points: vec![Point::new(4.0, 5.0)] }, Style::default());
        let original = d.get(id).unwrap().clone();
        let buffer = |item: &Annotation| match &item.shape {
            Shape::Highlighter { points } => points.as_ptr(),
            _ => panic!("expected a highlighter"),
        };
        let live = buffer(d.get(id).unwrap());
        assert!(d.remove(id) && d.remove(other));
        for _ in 0..2 {
            assert!(d.undo() && d.undo());
            assert_eq!(buffer(d.get(id).unwrap()), live);
            assert!(d.redo() && d.redo());
        }
        assert!(d.undo() && d.undo());
        d.set_untracked(Annotation { shape: rect_shape(2.0), ..original.clone() });
        assert!(d.redo() && d.redo() && d.undo() && d.undo());
        assert_eq!(d.get(id), Some(&original));
    }

    #[test]
    fn a_non_stroke_snapshot_can_delete_the_cached_stroke_itself() {
        let mut d = doc();
        let id = d.add(Shape::Highlighter { points: vec![Point::new(2.0, 3.0)] }, Style::default());
        let original = d.get(id).unwrap().clone();
        // Delete checks the index and ID. Its snapshot need not match the live geometry.
        let saved = Annotation { shape: rect_shape(4.0), ..original.clone() };
        assert!(d.execute(Command::Delete { index: 0, item: saved.clone() }));
        assert!(d.history().stroke.is_none());
        for _ in 0..3 {
            assert!(d.undo());
            assert_eq!(d.items(), std::slice::from_ref(&saved));
            assert!(d.undo() && d.redo());
            assert_eq!(d.items(), std::slice::from_ref(&original));
            assert!(d.redo());
            assert!(d.is_empty());
        }
    }

    #[test]
    fn deleted_stroke_survives_replay_on_both_sides_of_its_slot() {
        let mut d = doc();
        let id = d.add(Shape::Highlighter { points: vec![Point::ZERO] }, Style::default());
        assert!(d.update(id, |a| a.shape = a.shape.translated(2.0, 3.0)));
        let saved = d.get(id).unwrap().clone();
        let buffer = |d: &Document| match &d.items()[0].shape {
            Shape::Highlighter { points } => points.as_ptr(),
            _ => panic!("expected a highlighter"),
        };
        let live = buffer(&d);
        assert!(d.remove(id));
        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 20.0, 20.0))));
        for _ in 0..3 {
            assert!(d.undo() && d.undo());
            assert_eq!(buffer(&d), live);
            assert_eq!(d.items(), std::slice::from_ref(&saved));
            assert!(d.undo() && d.redo());
            assert_eq!(buffer(&d), live);
            assert!(d.redo() && d.redo());
            assert!(d.items().is_empty());
        }
    }

    #[test]
    fn stroke_reuse_stops_at_external_snapshots_and_revision_gaps() {
        let mut d = doc();
        let id = d.add(Shape::Pen { points: vec![Point::ZERO] }, Style::default());
        let original = d.get(id).unwrap().clone();
        let other = Annotation { shape: Shape::Pen { points: vec![Point::new(9.0, 9.0)] }, ..original.clone() };
        let replacement = Command::Replace { before: other.clone(), after: original.clone() };
        for cmd in [replacement.clone(), Command::Batch(vec![replacement])] {
            let mut changed = d.clone();
            assert!(changed.execute(cmd));
            for _ in 0..2 {
                assert!(changed.undo());
                assert_eq!(changed.get(id), Some(&other));
                assert!(changed.undo() && changed.redo());
                assert_eq!(changed.get(id), Some(&original));
                assert!(changed.redo());
            }
        }
        // A gesture can bring its own snapshot, even without a revision gap.
        let mut gesture = d.clone();
        gesture.record_change(other.clone());
        assert!(gesture.undo());
        assert_eq!(gesture.get(id), Some(&other));
        assert!(gesture.undo() && gesture.redo());
        assert_eq!(gesture.get(id), Some(&original));

        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 20.0, 20.0))));
        d.set_untracked(other);
        assert!(d.undo() && d.undo() && d.redo());
        assert_eq!(d.get(id), Some(&original));
    }

    #[test]
    fn stroke_slot_follows_eviction_and_is_discarded_on_branch() {
        let mut d = doc();
        let crop = Some(Rect::new(0.0, 0.0, 20.0, 20.0));
        for i in 0..HISTORY_LIMIT {
            d.add(rect_shape(i as f64), Style::default());
        }
        d.add(Shape::Pen { points: vec![Point::ZERO] }, Style::default());
        for slot in (0..HISTORY_LIMIT - 1).rev() {
            assert!(d.set_crop(if d.crop().is_some() { None } else { crop }));
            assert_eq!(d.history().stroke.as_ref().unwrap().slot, slot);
        }
        let mut evicted = d.clone();
        assert!(evicted.clear());
        assert!(evicted.history().stroke.is_none());

        assert!(d.undo() && d.clear());
        assert_eq!(d.history().stroke.as_ref().unwrap().slot, 0);
        assert!((0..HISTORY_LIMIT).all(|_| d.undo()));
        assert!(d.history().stroke.as_ref().unwrap().detached.is_some());
        assert!(d.set_crop(crop));
        assert!(!d.history().can_redo());
        assert!(d.history().stroke.is_none());
    }

    #[test]
    fn branching_at_the_history_limit_releases_the_detached_stroke() {
        let mut d = doc();
        for i in 0..HISTORY_LIMIT {
            d.add(rect_shape(i as f64), Style::default());
        }
        // Evict the oldest step. The stroke now occupies the last retained slot.
        let id = d.add(Shape::Pen { points: vec![Point::ZERO, Point::new(5.0, 6.0)] }, Style::default());
        let saved = d.get(id).unwrap().clone();
        assert_eq!(d.history().undo_len(), HISTORY_LIMIT);
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.get(id), Some(&saved));
        assert!(d.undo());
        assert_eq!(d.history().stroke.as_ref().unwrap().detached.as_ref(), Some(&saved.shape));

        // A non-stroke branch reuses that slot without retaining the discarded points.
        let replacement = d.add(rect_shape(9.0), Style::default());
        assert!(d.history().stroke.is_none());
        assert!(!d.redo());
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.items().last().unwrap().id, replacement);
        assert!(d.get(id).is_none());
    }

    #[test]
    fn adjacent_steps_with_the_same_stroke_id_keep_distinct_snapshots() {
        let mut d = doc();
        let id = d.add(Shape::Pen { points: vec![Point::ZERO] }, Style::default());
        let inserted = d.items()[0].clone();
        d.edit_stroke_untracked(id, |points| {
            points.push(Point::new(2.0, 3.0));
            true
        });
        let deleted = d.items()[0].clone();
        assert!(d.remove(id));
        for _ in 0..2 {
            assert!(d.undo());
            assert_eq!(d.items()[0], deleted);
            assert!(d.undo());
            assert!(d.redo());
            assert_eq!(d.items()[0], inserted);
            assert!(d.redo());
            assert!(d.is_empty());
        }
    }

    #[test]
    fn caller_snapshots_and_untracked_changes_override_stroke_reuse() {
        let mut d = doc();
        let actual = Annotation {
            layer: Default::default(),
            id: 3,
            shape: Shape::Pen { points: vec![Point::ZERO] },
            style: Style::default(),
        };
        let saved = Annotation { shape: Shape::Highlighter { points: vec![Point::new(8.0, 4.0)] }, ..actual.clone() };
        d.insert_untracked(actual.clone());
        d.record(Command::Insert { index: 0, item: saved.clone() });
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.items()[0], saved);

        d.set_untracked(actual.clone());
        assert!(d.undo());
        assert!(d.redo());
        assert_eq!(d.items()[0], saved);
        assert!(d.execute(Command::Delete { index: 0, item: actual.clone() }));
        assert!(d.undo());
        assert_eq!(d.items()[0], actual);
        assert!(d.redo());

        // Reusing the id while detached must not consume the undo step.
        d.insert_untracked(saved);
        let rev = d.revision();
        assert!(!d.undo());
        assert_eq!(d.revision(), rev);
        assert_eq!(d.history().undo_len(), 2);
        d.remove_untracked(actual.id).unwrap();
        assert!(d.undo());
        assert_eq!(d.items()[0], actual);
    }

    #[test]
    fn consecutive_removals_replay_in_reverse_order_without_reusing_live_ids() {
        let items: Vec<_> = (0..5)
            .map(|id| Annotation {
                layer: Default::default(),
                id,
                shape: rect_shape(id as f64),
                style: Style::default(),
            })
            .collect();
        for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0]] {
            let mut d = Document::from_parts(doc().size(), items.clone(), None).unwrap();
            for id in order {
                assert!(d.remove(id));
            }
            for _ in 0..2 {
                assert_eq!(d.history.verified.undo, items.len());
                assert!(!d.execute(Command::Insert { index: 1, item: items[0].clone() }));
                for id in order.into_iter().rev() {
                    let rev = d.revision();
                    assert!(d.undo());
                    let index = d.index_of(id).unwrap();
                    assert_eq!(d.layer_edit_since(rev), Some(LayerEdit::Insert(index)));
                    assert!(!d.execute(Command::Insert { index, item: items[id as usize].clone() }));
                }
                assert_eq!(d.items(), items);
                for _ in order {
                    assert!(d.redo());
                }
                assert!(d.is_empty());
            }
        }
    }

    #[test]
    fn recorded_insertion_cannot_discard_an_unrelated_top_layer() {
        let mut d = doc();
        let style = Style::default();
        d.add_many(vec![rect_shape(0.0), rect_shape(1.0)], style);
        let all = d.items().to_vec();
        for index in [1, usize::MAX] {
            d.record(Command::Insert { index, item: all[0].clone() });
            let before = d.revision();
            let depth = d.history().undo_len();
            assert!(!d.undo());
            assert_eq!(d.items(), all);
            assert_eq!(d.revision(), before);
            assert_eq!(d.history().undo_len(), depth);
        }
    }

    #[test]
    fn tail_and_single_removals_count_steps_across_different_revision_deltas() {
        let mut d = doc();
        let style = Style::default();
        d.add(rect_shape(0.0), style);
        d.add_many(vec![rect_shape(1.0), rect_shape(2.0)], style);
        d.add(rect_shape(3.0), style);
        d.add_many(vec![rect_shape(4.0); 3], style);
        let all = d.items().to_vec();
        for _ in 0..2 {
            for (run, len, delta) in [(1, 4, 4), (2, 3, 1), (3, 1, 3)] {
                let before = d.revision();
                let old_len = d.items().len();
                assert!(d.undo());
                assert_eq!(d.revision(), before + delta);
                assert_eq!(d.layer_tail_since(before), (delta > 1).then_some(old_len));
                assert_eq!(d.items(), &all[..len]);
                assert_eq!(d.history.verified.redo, run);
            }
            for (left, len, delta) in [(2, 3, 3), (1, 4, 1), (0, 7, 4)] {
                let before = d.revision();
                let old_len = d.items().len();
                assert!(d.redo());
                assert_eq!(d.revision(), before + delta);
                assert_eq!(d.layer_tail_since(before), (delta > 1).then_some(old_len));
                assert_eq!(d.items(), &all[..len]);
                assert_eq!(d.history.verified.redo, left);
            }
        }
    }

    #[test]
    fn clear_keeps_prior_deletions_restorable_even_after_branching() {
        let mut d = doc();
        let ids = d.add_many(vec![rect_shape(1.0); 4], Style::default());
        let all = d.items().to_vec();
        let mut d = Document::from_parts(d.size(), all.clone(), None).unwrap();
        assert!(d.remove(ids[1]));
        assert!(d.clear());
        for _ in 0..2 {
            assert_eq!(d.history.verified.undo, 2);
            assert!(d.undo());
            assert_eq!(d.history.verified.undo, 1);
            assert!(d.undo());
            assert_eq!(d.items(), all);
            assert!(d.redo());
            assert!(d.redo());
        }
        assert!(d.undo());
        assert!(d.remove(ids[2]));
        assert!(!d.redo());
        assert!(d.clear());
        assert_eq!(d.history.verified.undo, 3);
        assert!(d.undo() && d.undo() && d.undo());
        assert_eq!(d.items(), all);
    }

    #[test]
    fn intervening_prefix_collision_breaks_a_tail_run_even_at_the_same_length() {
        let mut d = doc();
        let style = Style::default();
        let base = d.add(rect_shape(0.0), style);
        let first = d.add_many(vec![rect_shape(1.0)], style);
        let second = d.add_many(vec![rect_shape(2.0), rect_shape(3.0)], style);
        let saved = d.items().to_vec();
        assert!(d.undo());
        // Leave the first group intact but put a detached ID into its prefix.
        d.remove_untracked(base).unwrap();
        d.remove_untracked(first[0]).unwrap();
        d.insert_untracked(saved[3].clone());
        d.insert_untracked(saved[1].clone());
        assert!(d.undo());
        assert_eq!(d.history.verified.redo, 1);
        assert!(d.redo());
        let rev = d.revision();
        assert!(!d.redo());
        assert_eq!(d.revision(), rev);
        assert_eq!(d.history().undo_len(), 2);
        assert_eq!(d.items(), &[saved[3].clone(), saved[1].clone()]);
        d.remove_untracked(second[1]).unwrap();
        d.insert_untracked(saved[0].clone());
        assert!(d.redo());
        assert_eq!(d.items()[2..], saved[2..]);
    }

    #[test]
    fn untracked_insertion_interrupts_a_run_and_allows_retry_after_removal() {
        let mut d = doc();
        for i in 0..5 {
            d.add(rect_shape(i as f64), Style::default());
        }
        let items = d.items().to_vec();
        for _ in &items {
            assert!(d.undo());
        }
        d.insert_untracked(items[2].clone());
        assert!(d.redo());
        assert!(d.redo());
        assert_eq!(d.items(), &items[..3]);
        let rev = d.revision();
        assert!(!d.redo());
        assert_eq!(d.revision(), rev);
        assert_eq!(d.history().undo_len(), 2);
        assert_eq!(d.remove_untracked(items[2].id).as_ref(), Some(&items[2]));
        for _ in &items[2..] {
            assert!(d.redo());
        }
        assert_eq!(d.items(), items);
    }

    #[test]
    fn verified_splices_track_sparse_ids_across_eviction_and_partial_replay() {
        let items: Vec<_> = (0..=HISTORY_LIMIT)
            .map(|i| Annotation {
                layer: Default::default(),
                id: i as u64 * 3,
                shape: rect_shape(i as f64),
                style: Style::default(),
            })
            .collect();
        let mut d = Document::from_parts(doc().size(), items.clone(), None).unwrap();
        for item in items.iter().rev() {
            assert!(d.remove(item.id));
        }
        assert_eq!(d.history.verified.undo, HISTORY_LIMIT);
        assert!(d.undo());
        assert!(d.undo());
        assert!(d.redo());
        // Replace the last redo with a new deletion of the remaining item.
        assert!(d.remove(items[0].id));
        assert!(!d.redo());
        for _ in 0..HISTORY_LIMIT {
            assert!(d.undo());
        }
        assert!(!d.undo());
        assert_eq!(d.items(), &items[..HISTORY_LIMIT]);
    }

    #[test]
    fn branching_after_undo_cannot_validate_an_unapplied_deletion() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        let other = d.add(rect_shape(1.0), Style::default());
        let saved = d.items().to_vec();
        // Public record can describe a deletion that never happened.
        d.record(Command::Delete { index: 0, item: d.get(id).unwrap().clone() });
        d.add(rect_shape(2.0), Style::default());
        assert!(d.undo());
        assert!(d.remove(other));
        assert!(d.undo());
        let rev = d.revision();
        assert!(!d.undo());
        assert_eq!(d.revision(), rev);
        assert_eq!(d.items(), saved);
        assert!(d.redo());
        assert_eq!(d.items(), &saved[..1]);
    }

    #[test]
    fn removal_of_other_ids_and_bulk_restoration_still_reject_duplicates() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        let item = d.get(id).unwrap().clone();
        let other = d.add(rect_shape(1.0), Style::default());
        assert!(d.remove(other));
        assert!(!d.execute(Command::Insert { index: 1, item: item.clone() }));

        // Undo clear restores the same ID that the untracked edit removed.
        assert!(d.clear());
        d.insert_untracked(item.clone());
        d.remove_untracked(id).unwrap();
        assert_eq!(d.index_of(id), None);
        assert!(d.undo());
        assert_eq!(d.index_of(id), Some(0));
        assert!(!d.execute(Command::Insert { index: 1, item }));
        assert_eq!(d.items().len(), 1);
        assert!(d.redo());
    }

    #[test]
    fn failed_nested_undo_reapplies_the_completed_suffix_in_forward_order() {
        let mut d = doc();
        let item =
            |id| Annotation { layer: Default::default(), id, shape: rect_shape(id as f64), style: Style::default() };
        let first = item(1);
        let second = item(2);
        let changed = Annotation { shape: rect_shape(40.0), ..second.clone() };
        let crop = Rect::new(5.0, 5.0, 80.0, 50.0);
        assert!(d.execute(Command::Batch(vec![
            Command::Insert { index: 0, item: first.clone() },
            Command::Batch(vec![
                Command::Insert { index: 1, item: second.clone() },
                Command::Replace { before: second, after: changed.clone() },
            ]),
            // Rollback can only move layer 2 after it has replayed the nested batch.
            Command::Reorder { id: 2, from: 1, to: 0 },
            Command::Crop { before: None, after: Some(crop) },
        ])));
        // Keep the same indices but invalidate the first insertion.
        assert_eq!(d.remove_untracked(1), Some(first.clone()));
        d.insert_untracked(item(3));
        let rev = d.revision();
        assert!(!d.undo());
        assert_eq!(d.revision(), rev + 10);
        assert_eq!(d.items(), &[changed.clone(), item(3)]);
        assert_eq!(d.crop(), Some(crop));
        assert_eq!(d.history().undo_len(), 1);
        assert!(!d.history().can_redo());
        d.remove_untracked(3).unwrap();
        d.insert_untracked(first.clone());
        assert!(d.undo());
        assert!(d.items().is_empty());
        assert_eq!(d.crop(), None);
        assert!(d.redo());
        assert_eq!(d.items(), &[changed, first]);
        assert_eq!(d.crop(), Some(crop));
    }

    #[test]
    fn inverse_is_an_involution() {
        let item = Annotation { layer: Default::default(), id: 7, shape: rect_shape(0.0), style: Style::default() };
        let cmds = [
            Command::Insert { index: 0, item: item.clone() },
            Command::Reorder { id: 7, from: 0, to: 2 },
            Command::Crop { before: None, after: Some(Rect::new(0.0, 0.0, 1.0, 1.0)) },
            Command::Batch(vec![Command::Insert { index: 0, item }, Command::Reorder { id: 7, from: 1, to: 0 }]),
        ];
        for c in cmds {
            assert_eq!(c.inverse().inverse(), c);
        }
    }

    #[test]
    fn crop_and_replace_preserve_splice_checks_until_an_untracked_collision() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        let kept = d.add(rect_shape(1.0), Style::default());
        let saved = d.items().to_vec();
        assert!(d.remove(id));
        let before = saved[1].clone();
        let after = Annotation { shape: rect_shape(2.0), ..before.clone() };
        assert!(d.execute(Command::Replace { before, after }));
        assert!(d.set_crop(Some(Rect::new(0.0, 0.0, 50.0, 50.0))));
        assert!(d.history.verified.covers(d.revision(), true));
        assert_eq!(d.history.verified.undo, 5);
        for _ in 0..3 {
            assert!(d.undo());
        }
        assert_eq!(d.items(), saved);
        assert_eq!(d.history.verified.redo, 3);
        for _ in 0..3 {
            assert!(d.redo());
        }

        // Replaying the crop and replacement must not revalidate the old deletion.
        d.insert_untracked(saved[0].clone());
        assert!(d.undo());
        assert!(d.undo());
        assert_eq!(d.get(kept), Some(&saved[1]));
        let revision = d.revision();
        assert!(!d.undo());
        assert_eq!(d.revision(), revision);
        assert_eq!(d.history().undo_len(), 3);
        d.remove_untracked(id).unwrap();
        assert!(d.undo());
        assert_eq!(d.items(), saved);
    }

    #[test]
    fn mixed_replay_does_not_extend_verification_across_batches_or_public_records() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        let item = d.items()[0].clone();
        d.record(Command::Delete { index: 0, item: item.clone() });
        assert!(!d.history.verified.covers(d.revision(), true));
        // Start a fresh run so the batch must break it independently.
        d.add(rect_shape(1.0), Style::default());
        assert!(d.history.verified.covers(d.revision(), true));
        let crop = Some(Rect::new(1.0, 1.0, 30.0, 30.0));
        assert!(d.execute(Command::Batch(vec![Command::Crop { before: None, after: crop }])));
        assert!(!d.history.verified.covers(d.revision(), true));
        assert!(d.update(id, |a| a.shape = rect_shape(2.0)));
        assert!(!d.history.verified.covers(d.revision(), true));
        assert!(d.undo());
        assert!(d.undo());
        assert!(!d.history.verified.covers(d.revision(), false));
        assert!(d.undo());
        assert!(!d.undo());
        assert_eq!(d.items(), &[item]);
        assert!(d.redo());
        assert!(d.redo());
        assert!(d.redo());
        assert!(!d.history.verified.covers(d.revision(), true));
        assert_eq!(d.crop(), crop);
    }

    #[test]
    fn mixed_history_round_trips_in_order_with_batch_revisions() {
        let mut d = doc();
        let style = Style::default();
        let pen = Shape::Pen { points: vec![Point::ZERO, Point::new(3.0, 4.0)] };
        let mut states = vec![d.items().to_vec()];
        let first = d.add_many(vec![pen, rect_shape(10.0)], style);
        states.push(d.items().to_vec());
        let more = d.add_many(vec![rect_shape(20.0), rect_shape(30.0)], style);
        states.push(d.items().to_vec());
        assert!(d.update(first[0], |a| {
            a.id = 99;
            a.shape = a.shape.translated(3.0, 2.0);
        }));
        assert_eq!(d.items()[0].id, first[0]);
        states.push(d.items().to_vec());
        assert!(d.bring_to_front(first[0]));
        states.push(d.items().to_vec());
        assert!(d.remove(more[0]));
        states.push(d.items().to_vec());
        assert!(d.clear());
        states.push(d.items().to_vec());

        let deltas = [3, 3, 1, 1, 1, 4];
        assert_eq!(d.revision(), deltas.iter().sum::<u64>());
        assert_eq!(d.history.verified.undo, deltas.len());
        for _ in 0..3 {
            for (i, delta) in deltas.iter().enumerate().rev() {
                let revision = d.revision();
                assert!(d.undo());
                assert_eq!(d.revision(), revision + delta);
                assert_eq!(d.items(), states[i]);
                assert_eq!(d.history().undo_len(), i);
                assert!(d.history.verified.covers(d.revision(), false));
                assert_eq!(d.history.verified.undo, i);
                assert_eq!(d.history.verified.redo, deltas.len() - i);
            }
            assert!(!d.undo());
            assert!(!d.clear());
            assert!(d.add_many(Vec::new(), style).is_empty());
            assert!(d.history().can_redo());
            for (i, delta) in deltas.iter().enumerate() {
                let revision = d.revision();
                assert!(d.redo());
                assert_eq!(d.revision(), revision + delta);
                assert_eq!(d.items(), states[i + 1]);
                assert!(d.history.verified.covers(d.revision(), true));
                assert_eq!(d.history.verified.undo, i + 1);
                assert_eq!(d.history.verified.redo, deltas.len() - i - 1);
            }
            assert!(!d.redo());
        }
        assert!(d.undo());
        let mut branch = d.clone();
        assert!(!branch.update(first[0], |_| {}));
        assert!(branch.history().can_redo());
        assert!(branch.add_many(vec![rect_shape(50.0)], style)[0] > more[1]);
        assert!(!branch.redo());
        assert!(d.redo());
        assert!(d.items().is_empty());
    }

    #[test]
    fn lookup_follows_replayed_layer_and_falls_back_after_removal() {
        let mut d = doc();
        let ids = d.add_many(vec![rect_shape(0.0), rect_shape(20.0), rect_shape(40.0)], Style::default());
        let check = |d: &Document| {
            for &id in &ids {
                let position = d.items().iter().position(|a| a.id == id);
                assert_eq!(d.index_of(id), position);
                assert_eq!(d.get(id), position.map(|i| &d.items()[i]));
            }
        };
        assert!(d.update(ids[2], |a| a.shape = rect_shape(60.0)));
        check(&d);
        assert!(d.undo());
        check(&d);
        assert!(d.redo());
        check(&d);
        assert!(d.send_to_back(ids[2]));
        check(&d);
        assert!(d.undo());
        check(&d);
        d.remove_untracked(ids[0]).unwrap();
        check(&d);
        assert!(!d.redo());
        assert!(d.undo());
        check(&d);
        assert!(d.clear());
        check(&d);
    }

    #[test]
    fn clear_rechecks_both_sides_after_untracked_edits() {
        let mut d = doc();
        let style = Style::default();
        let ids = d.add_many(vec![rect_shape(0.0), rect_shape(20.0)], style);
        assert!(d.clear());
        assert!(d.undo());
        assert!(d.redo());
        let extra = Annotation { layer: Default::default(), id: d.new_id(), shape: rect_shape(40.0), style };
        d.insert_untracked(extra.clone());
        let revision = d.revision();
        assert!(!d.undo());
        assert_eq!(d.revision(), revision);
        assert_eq!(d.remove_untracked(extra.id), Some(extra));
        assert!(d.undo());
        let first = d.remove_untracked(ids[0]).unwrap();
        d.insert_untracked(first);
        let revision = d.revision();
        assert!(!d.redo());
        assert_eq!(d.revision(), revision);
        assert!(d.history().can_redo());
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), [ids[1], ids[0]]);
        let second = d.remove_untracked(ids[1]).unwrap();
        d.insert_untracked(second);
        assert!(d.redo());
        assert!(d.is_empty());
    }

    #[test]
    fn stale_group_does_not_remove_other_layers_or_consume_history() {
        let mut d = doc();
        let style = Style::default();
        let base = d.add(rect_shape(0.0), style);
        let ids = d.add_many(vec![rect_shape(1.0), rect_shape(2.0)], style);
        let last = d.remove_untracked(ids[1]).unwrap();
        let extra = Annotation { layer: Default::default(), id: d.new_id(), shape: rect_shape(3.0), style };
        d.insert_untracked(extra.clone());
        let before = d.items().to_vec();
        let revision = d.revision();
        assert!(!d.undo());
        assert_eq!(d.items(), before);
        assert_eq!(d.revision(), revision);
        assert!(!d.history().can_redo());
        d.remove_untracked(extra.id);
        d.insert_untracked(last.clone());
        assert!(d.undo());
        let prefix = d.remove_untracked(base).unwrap();
        d.insert_untracked(last);
        assert!(!d.redo());
        assert_eq!(d.items().len(), 1);
        d.remove_untracked(ids[1]);
        d.insert_untracked(prefix);
        assert!(d.redo());
        assert_eq!(d.items().iter().map(|a| a.id).collect::<Vec<_>>(), [base, ids[0], ids[1]]);
    }

    #[test]
    fn history_is_bounded() {
        let mut d = doc();
        for i in 0..(HISTORY_LIMIT + 10) {
            d.add(rect_shape(i as f64), Style::default());
        }
        assert_eq!(d.history().undo_len(), HISTORY_LIMIT);
        let all = d.items().to_vec();
        for _ in 0..HISTORY_LIMIT {
            assert!(d.undo());
        }
        assert!(!d.undo());
        assert_eq!(d.items(), &all[..10]);
        for _ in 0..HISTORY_LIMIT {
            assert!(d.redo());
        }
        assert!(!d.redo());
        assert_eq!(d.items(), all);
    }

    #[test]
    fn branching_at_the_limit_preserves_the_oldest_retained_step() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        for i in 1..=2 * HISTORY_LIMIT {
            assert!(d.update(id, |a| a.shape = rect_shape(i as f64)));
        }
        for _ in 0..HISTORY_LIMIT / 2 {
            assert!(d.undo());
        }
        assert!(d.history().can_redo());
        assert!(d.clear());
        assert_eq!(d.history().undo_len(), HISTORY_LIMIT / 2 + 1);
        assert!(!d.redo());
        assert!(d.undo());
        for i in (HISTORY_LIMIT..HISTORY_LIMIT + HISTORY_LIMIT / 2).rev() {
            assert!(d.undo());
            assert_eq!(d.get(id).unwrap().shape, rect_shape(i as f64));
        }
        assert!(!d.undo());
        for _ in 0..=HISTORY_LIMIT / 2 {
            assert!(d.redo());
        }
        assert!(d.is_empty());
        assert!(!d.redo());
    }

    #[test]
    fn failed_replay_keeps_both_sides_of_the_cursor_retryable() {
        let mut d = doc();
        let id = d.add(rect_shape(0.0), Style::default());
        assert!(d.update(id, |a| a.shape = rect_shape(1.0)));
        assert!(d.update(id, |a| a.shape = rect_shape(2.0)));
        assert!(d.undo());
        let item = d.remove_untracked(id).unwrap();
        let revision = d.revision();
        assert!(!d.undo());
        assert!(!d.redo());
        assert_eq!(d.revision(), revision);
        assert_eq!(d.history().undo_len(), 2);
        assert!(d.history().can_redo());
        d.insert_untracked(item);
        assert!(d.undo());
        assert_eq!(d.get(id).unwrap().shape, rect_shape(0.0));
        assert!(d.redo());
        assert_eq!(d.get(id).unwrap().shape, rect_shape(1.0));
        assert!(d.redo());
        assert_eq!(d.get(id).unwrap().shape, rect_shape(2.0));
        assert!(!d.redo());
    }

    #[test]
    fn render_all_is_bottom_to_top_and_revision_moves() {
        let mut d = doc();
        let r0 = d.revision();
        let a = d.add(rect_shape(0.0), Style::default());
        let b = d.add(Shape::Step { center: Point::new(5.0, 5.0) }, Style::default());
        assert!(d.revision() > r0);
        let all = d.render_all();
        assert_eq!(all.iter().map(|x| x.0).collect::<Vec<_>>(), vec![a, b]);
        assert!(!d.render_item(b).is_empty());
        assert!(d.render_item(999).is_empty());
    }
}
