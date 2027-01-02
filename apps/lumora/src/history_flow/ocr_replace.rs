//! Review frozen checked rows on main, then publish a single index revision.
use super::{full_image, on_main, preference_queue, user_initiated, App, HistoryState, Notice};
use lumora_core::history::ocr_replace::{ReplaceError, ReplacePlan};
use lumora_core::history::ocr_review::ReviewQueue;
use lumora_core::history::CheckedOcr;
use lumora_core::i18n::Msg;
use lumora_ui::history_window::{ocr_replace, ocr_review};
use std::path::PathBuf;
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

struct OcrEdit {
    generation: u64,
    previous: Option<Arc<ReplacePlan>>,
}

impl App {
    fn begin_ocr_edit(&self) -> Option<OcrEdit> {
        let h = self.history.borrow();
        h.window.as_ref()?;
        if busy(&h) {
            drop(h);
            self.notify(Notice::Warning(Msg::HistoryOcrReplaceBusy), None);
            return None;
        }
        Some(OcrEdit { generation: h.generation.load(Ordering::SeqCst), previous: h.last_ocr_replace.clone() })
    }

    pub(super) fn history_review_ocr(self: &Rc<Self>, path: Option<PathBuf>) {
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::HistoryReviewSelect), None);
        };
        let Some(edit) = self.begin_ocr_edit() else { return };
        let Some(item) = self.history_item(&path) else {
            return self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
        };
        let kind = item.kind;
        user_initiated().exec_async(move || {
            let result = ReviewQueue::prepare(item, || {
                objc2::rc::autoreleasepool(|_| {
                    let image = full_image(&path, kind)?;
                    lumora_capture::ocr::recognize_boxes_sync(&image).ok()
                })
            });
            on_main(move |app| {
                let queue = match result {
                    Ok(queue) => queue,
                    Err(reason) => {
                        let h = app.history.borrow();
                        if h.window.is_some() && h.generation.load(Ordering::SeqCst) == edit.generation {
                            drop(h);
                            app.notify(Notice::Warning(reason), None);
                        }
                        return;
                    }
                };
                if !app.history_ocr_current(edit.generation, queue.source()) {
                    return;
                }
                if let Some(plan) = ocr_review::review(app.mtm, queue) {
                    app.commit_ocr_edit(edit, Arc::new(plan), false);
                }
            });
        });
    }

    /// None requests undo, which intentionally doesn't use today's selection.
    pub(super) fn history_replace_ocr(self: &Rc<Self>, checked: Option<CheckedOcr>) {
        let Some(edit) = self.begin_ocr_edit() else { return };
        let undo = checked.is_none();
        let plan = if let Some(rows) = checked {
            match ocr_replace::preview(self.mtm, rows) {
                Ok(Some(plan)) => Arc::new(plan),
                Ok(None) => return,
                Err(error) => return self.notify(Notice::Warning(failure(error)), None),
            }
        } else if let Some(plan) = edit.previous.clone() {
            plan
        } else {
            return self.notify(Notice::Warning(Msg::HistoryOcrReplaceUndoNone), None);
        };
        if !ocr_replace::confirm(self.mtm, &plan, undo) {
            return;
        }
        self.commit_ocr_edit(edit, plan, undo);
    }

    fn commit_ocr_edit(&self, edit: OcrEdit, plan: Arc<ReplacePlan>, undo: bool) {
        let OcrEdit { generation, previous } = edit;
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
