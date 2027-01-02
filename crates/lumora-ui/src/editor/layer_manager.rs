//! The list is front-to-back. The document and its paint cache remain
//! back-to-front. Never keep a borrow of the editor across an AppKit loop.
use super::{toolbar::tool_tip, State};
use lumora_core::annotate::{AnnotationId, Arrangement, Effect, Grid, LayerAction, LayerError, LayerState, Tool};
use lumora_core::i18n::{tr, trf, Msg};
use std::collections::HashSet;

mod dialog;

const PAGE: usize = 8;

struct Row {
    id: AnnotationId,
    kind: String,
    name: String,
    hidden: bool,
    locked: bool,
}

impl Row {
    fn title(&self) -> String {
        if self.name.is_empty() {
            self.kind.clone()
        } else {
            format!("{} · {}", self.name, self.kind)
        }
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Done,
    Previous,
    Next,
    Visibility(usize),
    Lock(usize),
    Raise(usize),
    Lower(usize),
    Rename(usize),
    Delete,
    Arrange(Arrangement),
    ToggleGrid,
    Spacing,
}

fn current(state: &State, revision: u64) -> bool {
    let ed = state.editor.borrow();
    !state.closed.get()
        && state.text.borrow().is_none()
        && state.redact_job.borrow().is_none()
        && state.ai_request.get() == 0
        && !ed.is_interacting()
        && ed.pending_crop().is_none()
        && ed.document().revision() == revision
}

fn rename(state: &State, row: &Row, revision: u64) -> Option<String> {
    let mut draft = row.name.clone();
    let mut invalid = false;
    loop {
        let mut help = trf(Msg::LayersRenameHelp, &[&row.kind]);
        if invalid {
            help.push('\n');
            help.push_str(&trf(Msg::LayersInvalid, &[&LayerState::MAX_NAME]));
        }
        draft = dialog::input(state, &draft, &help, Msg::LayersRename)?;
        if !current(state, revision) || LayerState::valid_name(draft.trim()) {
            return Some(draft);
        }
        invalid = true;
    }
}

fn edit_spacing(state: &State, revision: u64) {
    let grid = state.editor.borrow().grid();
    let mut draft = grid.spacing().to_string();
    let help = trf(Msg::GridHelp, &[&Grid::MAX]);
    let mut prompt = help.clone();
    while let Some(value) = dialog::input(state, &draft, &prompt, Msg::GridSpacing) {
        if !current(state, revision) {
            return;
        }
        if let Ok(step) = value.trim().parse() {
            if state.editor.borrow_mut().set_grid(grid.enabled, step) {
                return;
            }
        }
        draft = value;
        prompt = format!("{}\n{help}", tr(Msg::GridInvalid));
    }
}

pub(super) fn show(state: &State) {
    let (mut revision, mut first) = {
        let ed = state.editor.borrow();
        let doc = ed.document();
        let selected = ed.selected().and_then(|id| doc.index_of(id)).map_or(0, |i| doc.items().len() - i - 1);
        (doc.revision(), selected / PAGE * PAGE)
    };
    let mut checked = HashSet::new();
    loop {
        if !current(state, revision) {
            if !state.closed.get() {
                dialog::notice(state, Msg::LayersBusy);
            }
            return;
        }
        let (total, rows) = {
            let ed = state.editor.borrow();
            let items = ed.document().items();
            first = first.min(items.len().saturating_sub(1) / PAGE * PAGE);
            let rows: Vec<_> = items
                .iter()
                .rev()
                .skip(first)
                .take(PAGE)
                .map(|a| Row {
                    id: a.id,
                    kind: format!("{} #{}", tr(tool_tip(Tool::for_shape(&a.shape))), a.id),
                    name: a.layer.name.clone(),
                    hidden: a.layer.hidden,
                    locked: a.layer.locked,
                })
                .collect();
            (items.len(), rows)
        };
        if rows.is_empty() {
            return dialog::notice(state, Msg::LayersEmpty);
        }
        let range = trf(Msg::LayersRange, &[&(first + 1), &(first + rows.len()), &total]);
        let choice = dialog::list(state, &rows, first, total, &range, &mut checked);
        if !current(state, revision) {
            continue;
        }
        let action = match choice {
            Choice::Done => return,
            Choice::Next => {
                if first + PAGE < total {
                    first += PAGE;
                }
                continue;
            }
            Choice::Previous => {
                first = first.saturating_sub(PAGE);
                continue;
            }
            Choice::Visibility(i) => LayerAction::Visible(rows[i].id, rows[i].hidden),
            Choice::Lock(i) => {
                checked.remove(&rows[i].id);
                LayerAction::Locked(rows[i].id, !rows[i].locked)
            }
            Choice::Raise(i) => {
                first = (first + i).saturating_sub(1) / PAGE * PAGE;
                LayerAction::Raise(rows[i].id)
            }
            Choice::Lower(i) => {
                first = (first + i + 1).min(total - 1) / PAGE * PAGE;
                LayerAction::Lower(rows[i].id)
            }
            Choice::Rename(i) => {
                let Some(name) = rename(state, &rows[i], revision) else { continue };
                LayerAction::Rename(rows[i].id, name)
            }
            Choice::Arrange(op) => LayerAction::Arrange(op, checked.iter().copied().collect()),
            Choice::ToggleGrid => {
                let mut ed = state.editor.borrow_mut();
                let grid = ed.grid();
                ed.set_grid(!grid.enabled, grid.spacing());
                continue;
            }
            Choice::Spacing => {
                edit_spacing(state, revision);
                continue;
            }
            Choice::Delete => {
                if checked.is_empty() {
                    dialog::notice(state, Msg::LayersSelect);
                    continue;
                }
                let prompt = trf(Msg::LayersConfirm, &[&checked.len()]);
                if !dialog::confirm(state, &prompt) {
                    continue;
                }
                LayerAction::Delete(checked.drain().collect())
            }
        };
        // Rename and confirm can independently dispatch a version restore
        // or a close. Never apply their results to a changed document.
        if !current(state, revision) {
            continue;
        }
        let result = state.editor.borrow_mut().edit_layer(action);
        match result {
            Ok(Effect::Redraw) => {
                revision = state.editor.borrow().document().revision();
                state.sync(None);
            }
            Ok(_) => {}
            Err(LayerError::Hidden | LayerError::TooFew) => dialog::notice(state, Msg::ArrangeSelection),
            Err(LayerError::Locked) => dialog::notice(state, Msg::LayersLocked),
            Err(_) => return dialog::notice(state, Msg::LayersBusy),
        }
    }
}
