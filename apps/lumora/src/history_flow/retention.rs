//! Preview on a worker, ask on main without a lock, then verify and apply
//! under the index lock. No timer or settings change can start a move.

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use lumora_core::format::file_size;
use lumora_core::history::{CleanupPreview, HistorySettings};
use lumora_core::i18n::{tr, trf, Msg};

use super::{on_main, system, trash, user_initiated, App, Notice, VersionedIndex};

#[derive(Clone, Copy)]
struct Request {
    policy: HistorySettings,
    now: u64,
    generation: u64,
}

impl Request {
    fn current(self, app: &App) -> bool {
        let h = app.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == self.generation
    }

    fn preferences_unchanged(self, app: &App) -> bool {
        app.history.borrow().pending_preferences == 0 && app.settings.borrow().history == self.policy
    }

    fn preview(self, state: &VersionedIndex) -> Result<CleanupPreview, Msg> {
        let index = state.index.as_ref().ok_or(Msg::HistoryCleanupChanged)?;
        self.policy.cleanup_preview(&index.items, self.now).map_err(|_| Msg::HistoryCleanupUnavailable)
    }

    fn apply(
        self,
        state: &mut VersionedIndex,
        path: &Path,
        confirmed: CleanupPreview,
        move_file: impl FnMut(&Path) -> trash::FileMove,
    ) -> Result<trash::Batch, Msg> {
        // Use the original cutoff. Even a newly expired row must wait for
        // another preview. Recheck preferences, file identities and sidecars.
        if self.preview(state).as_ref() != Ok(&confirmed) {
            return Err(Msg::HistoryCleanupChanged);
        }
        let index = state.index.as_mut().ok_or(Msg::HistoryCleanupChanged)?;
        let batch = trash::run_groups(confirmed.into_file_groups(), move_file);
        if index.remove_many(&batch.gone) {
            state.revision += 1;
            // The files have moved. Keep the live index accurate even on a
            // failed save and let the subsequent refresh retry persistence.
            index.save(path).map_err(|_| Msg::HistoryCleanupSaveFailed)?;
        }
        Ok(batch)
    }
}

impl App {
    pub(super) fn history_trash_expired(self: &Rc<Self>) {
        let policy = self.settings.borrow().history;
        let Some(days) = policy.retention.days() else { return };
        let (shared, request) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || h.cleanup_running {
                return;
            }
            h.cleanup_running = true;
            let generation = h.generation.load(Ordering::SeqCst);
            (h.index.clone(), Request { policy, now: system::unix_now(), generation })
        };
        user_initiated().exec_async(move || {
            let result = request.preview(&shared.lock().unwrap_or_else(|p| p.into_inner()));
            on_main(move |app| {
                if !request.current(app) {
                    app.history.borrow_mut().cleanup_running = false;
                    return;
                }
                let preview = match result {
                    Ok(plan) if plan.count() > 0 && request.preferences_unchanged(app) => plan,
                    other => {
                        app.cleanup_finished(Err(other.err().unwrap_or(Msg::HistoryCleanupChanged)));
                        return;
                    }
                };
                let confirmed = lumora_ui::util::confirm_alert(
                    app.mtm,
                    &trf(Msg::HistoryRetentionConfirmTitle, &[&days]),
                    &trf(Msg::HistoryRetentionConfirmDetail, &[&preview.count(), &file_size(preview.bytes())]),
                    tr(Msg::HistoryMoveToTrash),
                    tr(Msg::HistoryCancel),
                );
                if !confirmed || !request.current(app) {
                    app.history.borrow_mut().cleanup_running = false;
                    return;
                }
                if !request.preferences_unchanged(app) {
                    app.cleanup_finished(Err(Msg::HistoryCleanupChanged));
                    return;
                }
                let path = app.history_index_path();
                user_initiated().exec_async(move || {
                    let result =
                        request.apply(&mut shared.lock().unwrap_or_else(|p| p.into_inner()), &path, preview, |file| {
                            if system::move_to_trash(file) {
                                trash::FileMove::Moved
                            } else {
                                trash::FileMove::Failed
                            }
                        });
                    on_main(move |app| app.cleanup_finished(result));
                });
            });
        });
    }

    fn cleanup_finished(self: &Rc<Self>, result: Result<trash::Batch, Msg>) {
        self.history.borrow_mut().cleanup_running = false;
        match result {
            Ok(batch) => self.history_trash_feedback(&batch),
            Err(msg) => self.notify(Notice::Error(msg), None),
        }
        if self.history_open() {
            self.refresh_history();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::history::{FileMeta, HistoryIndex, HistoryItem, ItemKind, Retention};
    use std::fs;
    use std::path::PathBuf;

    fn fixture(name: &str) -> (Request, VersionedIndex, PathBuf) {
        let dir = std::env::temp_dir().join(format!("lumora-retention-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut index = HistoryIndex::default();
        for name in ["a.png", "b.png", "c.png"] {
            let path = dir.join(name);
            fs::write(&path, [1; 9]).unwrap();
            let meta = FileMeta::of(&path).unwrap();
            index.items.push(HistoryItem::new(path, ItemKind::Screenshot, meta));
        }
        index.items[2].tags.insert("keep".into());
        let request = Request {
            policy: HistorySettings { retention: Retention::Days30, ..Default::default() },
            now: index.items[0].created_at + 31 * 86400,
            generation: 0,
        };
        let file = dir.join("history.json");
        index.save(&file).unwrap();
        (request, VersionedIndex { index: Some(index), revision: 1 }, file)
    }

    #[test]
    fn confirmation_rechecks_preferences_and_files_before_any_move() {
        let (req, mut state, file) = fixture("stale");
        let plan = req.preview(&state).unwrap();
        state.index.as_mut().unwrap().items[0].favorite = true;
        let result = req.apply(&mut state, &file, plan, |_| panic!("stale preference"));
        assert_eq!(result.err(), Some(Msg::HistoryCleanupChanged));

        let plan = req.preview(&state).unwrap();
        fs::write(file.with_file_name("b.png"), [1; 10]).unwrap();
        let result = req.apply(&mut state, &file, plan, |_| panic!("file changed"));
        assert_eq!(result.err(), Some(Msg::HistoryCleanupChanged));
        assert_eq!(state.revision, 1);
        assert_eq!(HistoryIndex::load(&file).unwrap().items.len(), 3);
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn partial_cleanup_persists_only_successes_and_preserves_tags() {
        let (req, mut state, file) = fixture("partial");
        let preview = req.preview(&state).unwrap();
        assert_eq!((preview.count(), preview.bytes()), (2, 18));
        let failed = file.with_file_name("a.png");
        let batch = req
            .apply(&mut state, &file, preview, |path| {
                if path == failed {
                    return trash::FileMove::Failed;
                }
                fs::rename(path, path.with_extension("synthetic-trash")).unwrap();
                trash::FileMove::Moved
            })
            .unwrap();
        assert_eq!(batch.first_failure.as_deref(), Some("a.png"));
        assert_eq!(batch.gone, [file.with_file_name("b.png")]);
        assert_eq!(state.revision, 2);
        let loaded = HistoryIndex::load(&file).unwrap();
        assert_eq!(loaded.items, state.index.unwrap().items);
        assert_eq!(loaded.items.len(), 2);
        assert_eq!(loaded.items[0].path, failed);
        assert!(loaded.items[1].tags.contains("keep"));
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
