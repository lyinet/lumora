//! Extract from the click snapshot off the main thread. A modal review may
//! outlive the window, an index edit or an OCR backfill.
use super::{on_main, preference_queue, user_initiated, App, Notice};
use lumora_core::history::ocr_entities::{Confirmed, EntityPlan};
use lumora_core::history::CheckedOcr;
use lumora_core::i18n::Msg;
use lumora_ui::history_window::ocr_entities::{review, Destination};
use std::rc::Rc;
use std::sync::atomic::Ordering;

impl App {
    pub(super) fn entities_ready(&self, generation: u64) -> bool {
        let h = self.history.borrow();
        if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
            return false;
        }
        if h.pending_preferences != 0 || h.cleanup_running || h.refresh_running || h.integrity_running {
            drop(h);
            self.notify(Notice::Warning(Msg::HistoryOcrReplaceBusy), None);
            return false;
        }
        true
    }

    pub(super) fn history_entities(self: &Rc<Self>, checked: Option<CheckedOcr>) {
        let Some(checked) = checked else {
            return self.notify(Notice::Warning(Msg::HistoryEntitiesNone), None);
        };
        let generation = self.history.borrow().generation.load(Ordering::SeqCst);
        if !self.entities_ready(generation) {
            return;
        }
        user_initiated().exec_async(move || {
            let preview = EntityPlan::preview(checked);
            on_main(move |app| {
                if !app.entities_ready(generation) {
                    return;
                }
                match preview.and_then(|plan| review(app.mtm, plan)) {
                    Err(reason) => app.notify(Notice::Warning(reason), None),
                    Ok(Some((destination, confirmed))) if app.entities_ready(generation) => match destination {
                        Destination::Clipboard => app.copy_entities(confirmed),
                        Destination::Notes => app.append_entities(confirmed, generation, Msg::HistoryEntitiesSaved),
                    },
                    _ => {}
                }
            });
        });
    }

    fn copy_entities(&self, confirmed: Confirmed) {
        // Start a clipboard request only after explicit confirmation. Use
        // literal list copy so automatic OCR correction cannot alter a value.
        let can_copy = self.history_copy_guard();
        let h = self.history.borrow();
        let shared = h.index.clone();
        let revision = h.snapshot_revision;
        drop(h);
        Self::history_copy_list(
            Msg::HistoryEntitiesCopied,
            None,
            move |app| {
                if !can_copy(app) {
                    return false;
                }
                if app.history.borrow().snapshot_revision != revision {
                    app.notify(Notice::Warning(Msg::HistoryEntitiesConflict), None);
                    return false;
                }
                true
            },
            move || {
                let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let index = state.index.as_ref().ok_or(Msg::HistoryEntitiesConflict)?;
                confirmed.copy_text(index)
            },
        );
    }

    pub(super) fn append_entities(&self, confirmed: Confirmed, generation: u64, saved: Msg) {
        let (shared, live) = {
            let mut h = self.history.borrow_mut();
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.clone())
        };
        let path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let changed = state
                    .index
                    .as_mut()
                    .filter(|_| live.load(Ordering::SeqCst) == generation)
                    .ok_or(Msg::HistoryEntitiesConflict)
                    .and_then(|index| {
                        confirmed.append_notes(index, &path).map(|n| (n != 0).then(|| index.items.clone()))
                    });
                changed.map(|items| {
                    items.map(|rows| {
                        state.revision += 1;
                        (rows, state.revision)
                    })
                })
            };
            on_main(move |app| {
                let current = {
                    let mut h = app.history.borrow_mut();
                    h.pending_preferences -= 1;
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                match result {
                    Ok(Some(snapshot)) => {
                        app.history_loaded(snapshot);
                        if current {
                            app.notify(Notice::Success(saved), None);
                        }
                    }
                    Ok(None) if current => app.notify(Notice::Warning(Msg::HistoryEntitiesUnchanged), None),
                    Err(reason) if current => app.notify(Notice::Error(reason), None),
                    _ => {}
                }
            });
        });
    }
}
