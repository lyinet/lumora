//! Freeze the checked history revision off the main thread. A modal session
//! never holds a history borrow or a lock, including during confirmations.
use super::*;
use history::projects::{Error, Workspace};
use lumora_ui::history_window::projects;

impl App {
    pub(super) fn history_projects(&self, checked: Vec<PathBuf>) {
        let (shared, generation, shown) = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            if h.pending_preferences != 0 || h.refresh_running || h.cleanup_running || h.integrity_running {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            (h.index.clone(), h.generation.load(Ordering::SeqCst), h.snapshot_revision)
        };
        user_initiated().exec_async(move || {
            let draft = {
                let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                state
                    .index
                    .as_ref()
                    .filter(|_| state.revision == shown)
                    .and_then(|index| Workspace::new(index, &checked).ok())
            };
            on_main(move |app| {
                let current = || {
                    let h = app.history.borrow();
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                if !current() {
                    return;
                }
                let Some(mut draft) = draft else {
                    return app.notify(Notice::Warning(Msg::ProjectConflict), None);
                };
                if !projects::review(app.mtm, &mut draft) || !draft.changed() || !current() {
                    return;
                }
                app.history_save_preferences(Msg::ProjectWriteFailed, PreferenceEdit::Projects, move |index, path| {
                    match draft.save(index, path) {
                        Ok(()) => Ok(1),
                        Err(Error::Conflict) => Ok(0),
                        Err(_) => Err(std::io::Error::other("project write failed")),
                    }
                });
            });
        });
    }
}
