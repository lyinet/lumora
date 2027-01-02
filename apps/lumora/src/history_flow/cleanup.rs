//! Keep the last successful batch available after the result panel closes.
//! All file moves, checksum checks and index commits run off the main queue.
use super::{on_main, system, user_initiated, App, Notice};
use lumora_core::history::duplicates::{CleanupBatch, CleanupError, Plan};
use lumora_core::i18n::{trf, Msg};
use lumora_ui::history_window::duplicates as dialogs;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

enum Change {
    Recycle(Plan),
    Restore(Arc<CleanupBatch>),
}

impl App {
    pub(super) fn commit_cleanup(self: &Rc<Self>, generation: u64, plan: Plan) {
        self.run_cleanup(generation, Change::Recycle(plan));
    }

    pub(super) fn history_undo_cleanup(self: &Rc<Self>) {
        let Some(generation) = self.begin_duplicate_review() else { return };
        let batch = self.history.borrow().last_cleanup.clone();
        let Some(batch) = batch else {
            self.end_duplicate_review();
            return dialogs::message(self.mtm, Msg::CleanupNoUndo);
        };
        if !dialogs::confirm_undo(self.mtm, &batch) {
            return self.end_duplicate_review();
        }
        self.run_cleanup(generation, Change::Restore(batch));
    }

    fn run_cleanup(self: &Rc<Self>, generation: u64, change: Change) {
        let h = self.history.borrow();
        if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
            drop(h);
            return self.end_duplicate_review();
        }
        if h.pending_preferences != 0 || h.refresh_running || h.integrity_running {
            drop(h);
            self.end_duplicate_review();
            return dialogs::message(self.mtm, Msg::HistoryCleanupChanged);
        }
        let shared = h.index.clone();
        let live = h.generation.clone();
        drop(h);
        let path = self.history_index_path();
        user_initiated().exec_async(move || {
            let result = (|| {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let index = state
                    .index
                    .as_mut()
                    .filter(|_| live.load(Ordering::SeqCst) == generation)
                    .ok_or(CleanupError::Changed)?;
                let (receipt, count) = match change {
                    Change::Recycle(plan) => {
                        let batch = Arc::new(plan.recycle(index, &path, system::trash_with_receipt)?);
                        (Some(batch.clone()), batch.count())
                    }
                    Change::Restore(batch) => {
                        batch.restore(index, &path)?;
                        (None, batch.count())
                    }
                };
                let items = index.items.clone();
                state.revision += 1;
                Ok::<_, CleanupError>((receipt, count, (items, state.revision)))
            })();
            on_main(move |app| {
                let current = app.history_open() && live.load(Ordering::SeqCst) == generation;
                match result {
                    Ok((receipt, count, snapshot)) => {
                        // A close can suppress the dialog, never the committed
                        // snapshot or the new undo slot.
                        app.history.borrow_mut().last_cleanup = receipt.clone();
                        app.history_loaded(snapshot);
                        if current {
                            if let Some(batch) = receipt {
                                if dialogs::cleanup_result(app.mtm, count) {
                                    return app.run_cleanup(generation, Change::Restore(batch));
                                }
                            } else {
                                app.notify(
                                    Notice::Success(Msg::CleanupRestore),
                                    Some(trf(Msg::CleanupRestored, &[&count])),
                                );
                            }
                        }
                    }
                    Err(error) => {
                        let key = match error {
                            CleanupError::Changed => Msg::CleanupChanged,
                            CleanupError::Trash => Msg::CleanupRefused,
                            CleanupError::Save => Msg::CleanupSaveFailed,
                            CleanupError::Recovery => Msg::CleanupRecovery,
                        };
                        if current {
                            dialogs::message(app.mtm, key);
                        }
                        if error == CleanupError::Recovery && app.history_open() {
                            app.end_duplicate_review();
                            return app.refresh_history();
                        }
                    }
                }
                app.end_duplicate_review();
            });
        });
    }
}
