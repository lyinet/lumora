//! Review mode uses original-image points. Only the editor overlay paints
//! these pins. Neither the flattened PNG nor the drawing layers contain them.
use super::State;
use lumora_core::annotate::review::{Edit, Message, Review, Thread};
use lumora_core::geometry::Point;
use lumora_core::i18n::{language, tr, trf, Msg};
use std::cell::Cell;

mod panel;
pub(super) use panel::{Panel, WIDTH};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Select(usize),
    Reply,
    ToggleStatus,
    Export,
    Close,
}

#[derive(Default)]
pub(super) struct Session {
    pub open: Cell<bool>,
    selected: Cell<usize>,
}

impl Session {
    pub fn active(&self, review: &Review) -> Option<usize> {
        Some(self.selected.get().min(review.threads().len().checked_sub(1)?))
    }
}

pub(super) fn toggle(state: &State) {
    let open = !state.comments.open.get();
    if open {
        let busy = {
            let ed = state.editor.borrow();
            ed.is_interacting() || ed.pending_crop().is_some() || state.redact_job.borrow().is_some()
                || state.ai_request.get() != 0
        };
        if busy {
            return panel::notice(state, Msg::ReviewBusy);
        }
    }
    state.comments.open.set(open);
    state.set_review_layout(open);
    sync(state);
}

pub(super) fn sync(state: &State) {
    if !state.comments.open.get() {
        return;
    }
    let ed = state.editor.borrow();
    let review = ed.document().review();
    let selected = state.comments.active(review);
    state.comments.selected.set(selected.unwrap_or(0));
    state.review_panel.render(review, selected);
}

pub(super) fn radius(index: usize, selected: Option<usize>) -> f64 {
    if Some(index) == selected { 17. } else { 13. }
}

pub(super) fn click(state: &State, at: Point, shift: bool) {
    if !state.comments.open.get() || state.closed.get() {
        return;
    }
    let ed = state.editor.borrow();
    let doc = ed.document();
    let review = doc.review();
    if !shift {
        let selected = state.comments.active(review);
        let contains = |i: usize| {
            let pt = review.threads()[i].point();
            (at.x - pt.x).hypot(at.y - pt.y) * state.zoom.get() <= radius(i, selected)
        };
        let hit = selected.filter(|&i| contains(i)).or_else(|| (0..review.threads().len()).rev().find(|&i| contains(i)));
        if let Some(i) = hit {
            drop(ed);
            return act(state, Action::Select(i));
        }
    }
    if doc.canvas().contains(at) {
        drop(ed);
        compose(state, Some(at));
    }
}

pub(super) fn act(state: &State, action: Action) {
    if !state.comments.open.get() || state.closed.get() {
        return;
    }
    if matches!(action, Action::Close) {
        return toggle(state);
    }
    let ed = state.editor.borrow();
    let review = ed.document().review();
    let Some(index) = state.comments.active(review) else { return };
    match action {
        Action::Select(i) if i < review.threads().len() => {
            drop(ed);
            state.comments.selected.set(i);
            sync(state);
            state.draw_chrome();
        }
        Action::Reply => {
            drop(ed);
            compose(state, None);
        }
        Action::ToggleStatus => {
            let resolved = review.threads()[index].resolved;
            drop(ed);
            apply(state, Edit::Resolve(index, !resolved));
        }
        Action::Export => {
            let snapshot = review.clone();
            drop(ed);
            state.export_review(snapshot);
        }
        _ => {}
    }
}

fn compose(state: &State, point: Option<Point>) {
    let revision = state.editor.borrow().document().revision();
    let index = state.comments.selected.get();
    let mut draft = (String::new(), String::new());
    let mut invalid = false;
    while let Some(input) = panel::input(state, point.is_none(), &draft, invalid) {
        if state.closed.get() || !state.comments.open.get() {
            return;
        }
        if state.editor.borrow().document().revision() != revision || state.comments.selected.get() != index {
            return panel::notice(state, Msg::ReviewChanged);
        }
        draft = input;
        let Ok(message) = Message::new(&draft.0, &draft.1) else {
            invalid = true;
            continue;
        };
        return apply(state, match point {
            Some(at) => Edit::Pin(at, message),
            None => Edit::Reply(index, message),
        });
    }
}

fn apply(state: &State, edit: Edit) {
    let result = state.editor.borrow_mut().edit_review(edit);
    match result {
        Ok(index) => {
            state.comments.selected.set(index);
            state.sync(None);
        }
        Err(reason) => panel::notice(state, reason),
    }
}

fn summary(review: &Review) -> String {
    let resolved = review.threads().iter().filter(|t| t.resolved).count();
    trf(Msg::ReviewCount, &[&(review.threads().len() - resolved), &resolved])
}

fn heading(i: usize, thread: &Thread) -> String {
    format!("#{} · {} · {}", i + 1, tr(thread.status()), thread.comment.by(language()))
}

fn discussion(thread: &Thread) -> String {
    let mut body = format!("{}\n{}", thread.position(language()), thread.comment.text);
    for reply in &thread.replies {
        body.push_str(&format!("\n\n↳ {}\n{}", reply.by(language()), reply.text));
    }
    body
}
