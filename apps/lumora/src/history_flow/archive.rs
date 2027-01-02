//! Check once after the opening scan. No alert runs under an index lock.
//! Confirmation queues only the reviewed identities, never a fresh cutoff.
use super::{on_main, preference_queue, system, App, Notice};
use lumora_core::history::{ArchiveError, ArchivePlan, ArchiveRules};
use lumora_core::i18n::{trf, Msg};
use lumora_ui::history_window::archive as dialogs;
use std::sync::atomic::Ordering;

impl App {
    pub(super) fn history_archive_rules(&self) {
        let rules = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            let saved =
                h.index.try_lock().ok().and_then(|state| state.index.as_ref().map(|idx| idx.archive_rules.clone()));
            saved
        };
        match rules {
            Some(rules) => self.review_archive(rules, false),
            None => self.notify(Notice::Warning(Msg::HistoryArchiveBusy), None),
        }
    }

    pub(super) fn review_archive(&self, saved: ArchiveRules, automatic: bool) {
        if automatic && saved.disabled() {
            return;
        }
        let (generation, rows) = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            if h.pending_preferences != 0 || h.cleanup_running || h.refresh_running {
                drop(h);
                if !automatic {
                    self.notify(Notice::Warning(Msg::HistoryArchiveBusy), None);
                }
                return;
            }
            (h.generation.load(Ordering::SeqCst), h.snapshot.clone())
        };
        let rules = if automatic {
            saved.clone()
        } else {
            let Some(edited) = dialogs::edit(self.mtm, &saved) else { return };
            edited
        };
        let plan = rules.preview(&rows, system::unix_now());
        drop(rows);
        if automatic && plan.count() == 0 {
            return;
        }
        if let Some(confirmed) = dialogs::review(self.mtm, &rules, plan, automatic) {
            let title = if confirmed.count() == 0 { Msg::HistoryArchiveSaved } else { Msg::HistoryArchiveDone };
            self.commit_archive(confirmed, Some(saved), generation, title);
        }
    }

    pub(super) fn history_restore_archived(&self, plan: ArchivePlan) {
        if plan.count() == 0 {
            self.notify(Notice::Warning(Msg::HistoryArchiveCheck), None);
            return;
        }
        let generation = self.history.borrow().generation.load(Ordering::SeqCst);
        self.commit_archive(plan, None, generation, Msg::HistoryArchiveRestored);
    }

    fn commit_archive(&self, plan: ArchivePlan, saved: Option<ArchiveRules>, generation: u64, title: Msg) {
        let shared = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || generation != h.generation.load(Ordering::SeqCst) {
                return;
            }
            if h.pending_preferences != 0
                || h.cleanup_running
                || h.refresh_running
                || self.pending_history_favorite_or_close(false)
            {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryArchiveBusy), None);
                return;
            }
            h.pending_preferences += 1;
            h.index.clone()
        };
        let file = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = state.index.as_mut().ok_or(ArchiveError::Changed).and_then(|index| {
                    let count = plan.commit(index, &file, saved.as_ref())?;
                    Ok((count, index.items.clone()))
                });
                result.map(|(count, rows)| {
                    state.revision += 1;
                    (count, (rows, state.revision))
                })
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                let current =
                    app.history_open() && generation == app.history.borrow().generation.load(Ordering::SeqCst);
                match result {
                    Ok((count, snapshot)) => {
                        app.history_loaded(snapshot);
                        if current {
                            let unit = if count == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
                            app.notify(Notice::Success(title), (count > 0).then(|| trf(unit, &[&count])));
                        }
                    }
                    Err(error) if current => {
                        let msg = if error == ArchiveError::Write {
                            Msg::HistoryArchiveFailed
                        } else {
                            Msg::HistoryArchiveChanged
                        };
                        app.notify(Notice::Error(msg), None);
                    }
                    _ => {}
                }
            });
        });
    }
}
