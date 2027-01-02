//! Review frozen checked rows on main, then publish a single index revision.
use super::{on_main, preference_queue, App, HistoryState, Notice};
use lumora_core::history::ocr_replace::ReplaceError;
use lumora_core::history::CheckedOcr;
use lumora_core::i18n::Msg;
use lumora_ui::history_window::ocr_replace;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn failure(error: ReplaceError) -> Msg {
    match error {
        ReplaceError::Invalid => Msg::HistoryOcrReplaceInvalid,
        ReplaceError::TooLarge => Msg::HistoryOcrReplaceLarge,
        ReplaceError::NoChanges => Msg::HistoryOcrReplaceNoMatches,
        ReplaceError::Conflict => Msg::HistoryOcrReplaceConflict,
        ReplaceError::Write => Msg::HistoryOcrReplaceFailed,
    }
}

fn busy(history: &HistoryState) -> bool {
    history.pending_preferences != 0 || history.cleanup_running || history.refresh_running || history.integrity_running
}

impl App {
    /// None requests undo, which intentionally doesn't use today's selection.
    pub(super) fn history_replace_ocr(self: &Rc<Self>, checked: Option<CheckedOcr>) {
        let (generation, previous) = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            if busy(&h) {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryOcrReplaceBusy), None);
                return;
            }
            (h.generation.load(Ordering::SeqCst), h.last_ocr_replace.clone())
        };
        let undo = checked.is_none();
        let plan = if let Some(rows) = checked {
            match ocr_replace::preview(self.mtm, rows) {
                Ok(Some(plan)) => Arc::new(plan),
                Ok(None) => return,
                Err(error) => return self.notify(Notice::Warning(failure(error)), None),
            }
        } else if let Some(plan) = previous.clone() {
            plan
        } else {
            return self.notify(Notice::Warning(Msg::HistoryOcrReplaceUndoNone), None);
        };
        if !ocr_replace::confirm(self.mtm, &plan, undo) {
            return;
        }
        let (shared, live_generation) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            // Nested modal events can complete another operation. Do not
            // consume an undo slot that wasn't the one reviewed.
            if busy(&h) || h.last_ocr_replace.as_ref().map(Arc::as_ptr) != previous.as_ref().map(Arc::as_ptr) {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryOcrReplaceBusy), None);
                return;
            }
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.clone())
        };
        let path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = state
                    .index
                    .as_mut()
                    .filter(|_| live_generation.load(Ordering::SeqCst) == generation)
                    .ok_or(ReplaceError::Conflict)
                    .and_then(|index| plan.apply(index, &path).map(|reverse| (reverse, index.items.clone())));
                result.map(|(reverse, rows)| {
                    state.revision += 1;
                    (reverse, (rows, state.revision))
                })
            };
            on_main(move |app| {
                let current = {
                    let mut h = app.history.borrow_mut();
                    h.pending_preferences -= 1;
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                match result {
                    Ok((reverse, snapshot)) => {
                        app.history.borrow_mut().last_ocr_replace = (!undo).then(|| Arc::new(reverse));
                        app.history_loaded(snapshot);
                        if current {
                            let key = if undo { Msg::HistoryOcrReplaceUndone } else { Msg::HistoryOcrReplaceDone };
                            app.notify(Notice::Success(key), None);
                        }
                    }
                    Err(error) if current => app.notify(Notice::Error(failure(error)), None),
                    _ => {}
                }
            });
        });
    }
}
