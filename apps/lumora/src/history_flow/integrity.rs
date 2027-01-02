//! Background history integrity scan and safe repair commit.

use super::{on_main, preference_queue, utility, App, Notice};
use lumora_core::history::{IntegrityError, IntegrityPlan, IntegrityReport, NameMatcher};
use lumora_core::i18n::Msg;
use std::rc::Rc;
use std::sync::atomic::Ordering;

fn failure(error: IntegrityError) -> Msg {
    match error {
        IntegrityError::Changed => Msg::HistoryIntegrityChanged,
        IntegrityError::Write(_) => Msg::HistoryIntegrityFailed,
    }
}

impl App {
    pub(super) fn history_integrity_check(self: &Rc<Self>) {
        let (generation, shared, folder, names) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none()
                || h.pending_preferences != 0
                || h.cleanup_running
                || h.refresh_running
                || h.integrity_running
            {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryIntegrityBusy), None);
                return;
            }
            h.integrity_running = true;
            let settings = self.settings.borrow();
            (
                h.generation.load(Ordering::SeqCst),
                h.index.clone(),
                settings.save_folder(&self.home),
                NameMatcher::new(&settings.general.filename_template),
            )
        };
        utility().exec_async(move || {
            let (index, revision) = {
                let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                (state.index.clone(), state.revision)
            };
            let report = index.map(|index| IntegrityReport::scan(&index, &folder, &names));
            on_main(move |app| {
                app.history.borrow_mut().integrity_running = false;
                if !app.history_open() || app.history.borrow().generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let Some(report) = report else {
                    app.notify(Notice::Warning(Msg::HistoryIntegrityBusy), None);
                    return;
                };
                if app.history.borrow().snapshot_revision != revision {
                    app.notify(Notice::Warning(Msg::HistoryIntegrityChanged), None);
                    return;
                }
                if let Some(plan) = lumora_ui::history_window::integrity::review(app.mtm, report) {
                    app.history_repair_integrity(generation, revision, plan);
                }
            });
        });
    }

    fn history_repair_integrity(self: &Rc<Self>, generation: u64, revision: u64, plan: IntegrityPlan) {
        let index_path = self.history_index_path();
        let shared = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none()
                || h.generation.load(Ordering::SeqCst) != generation
                || h.pending_preferences != 0
                || h.cleanup_running
                || h.refresh_running
            {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryIntegrityBusy), None);
                return;
            }
            h.pending_preferences += 1;
            h.index.clone()
        };
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = (state.revision == revision)
                    .then_some(())
                    .ok_or(IntegrityError::Changed)
                    .and_then(|_| state.index.as_mut().ok_or(IntegrityError::Changed))
                    .and_then(|index| plan.repair(index, &index_path).map(|report| (report, index.items.clone())));
                result.map(|(report, rows)| {
                    state.revision += 1;
                    (report, (rows, state.revision))
                })
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                let current =
                    app.history_open() && app.history.borrow().generation.load(Ordering::SeqCst) == generation;
                match result {
                    Ok((report, snapshot)) => {
                        app.history_loaded(snapshot);
                        if current {
                            let unit = if report.fixed == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
                            app.notify(
                                Notice::Success(Msg::HistoryIntegrityDone),
                                Some(lumora_core::i18n::trf(unit, &[&report.fixed])),
                            );
                        }
                    }
                    Err(error) if current => app.notify(Notice::Error(failure(error)), None),
                    _ => {}
                }
            });
        });
    }
}
