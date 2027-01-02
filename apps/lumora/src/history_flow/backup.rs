//! Validate on the preference queue, release the lock for the preview, then
//! commit only against the exact index revision the user reviewed.
use super::{on_main, preference_queue, App, HistoryItem, Notice, VersionedIndex};
use lumora_core::history::backup::{Backup, BackupError, Preview, Strategy, EXTENSION};
use lumora_core::i18n::{tr, trf, Msg};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;

type Snapshot = (Vec<HistoryItem>, u64);
type Prepared = (Backup, Preview, u64);

fn failure(error: BackupError) -> Msg {
    match error {
        BackupError::Empty => Msg::HistoryBackupEmpty,
        BackupError::Version => Msg::HistoryBackupVersion,
        BackupError::Corrupt => Msg::HistoryBackupCorrupt,
        BackupError::Read => Msg::HistoryBackupRead,
        BackupError::Write => Msg::HistoryBackupWrite,
        BackupError::LiveIndex => Msg::HistoryBackupLive,
        BackupError::Changed => Msg::HistoryBackupChanged,
        BackupError::Rollback => Msg::HistoryBackupRollback,
    }
}

impl VersionedIndex {
    fn commit_restore(
        &mut self,
        prepared: Prepared,
        live: &Path,
        folder: &Path,
        strategy: Strategy,
    ) -> Result<(usize, Option<Snapshot>), BackupError> {
        let (backup, _, revision) = prepared;
        if self.revision != revision {
            return Err(BackupError::Changed);
        }
        let current = self.index.as_mut().ok_or(BackupError::Changed)?;
        let restored = backup.restore(current, live, folder, strategy)?;
        if restored == 0 {
            return Ok((0, None));
        }
        self.revision += 1;
        Ok((restored, Some((current.items.clone(), self.revision))))
    }
}

impl App {
    pub(super) fn history_index_transfer(&self, restore: bool) {
        let generation = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            if h.pending_preferences != 0 || h.cleanup_running || h.refresh_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryBackupBusy), None);
                return;
            }
            if !restore && h.snapshot.is_empty() {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryOverviewNoLibrary), None);
                return;
            }
            h.generation.load(Ordering::SeqCst)
        };
        let file = if restore {
            lumora_ui::util::choose_file_with_extensions(self.mtm, &[EXTENSION])
        } else {
            let dir = self.settings.borrow().save_folder(&self.home);
            lumora_ui::util::choose_save_path(self.mtm, &dir, tr(Msg::HistoryBackupName), EXTENSION)
        };
        let Some(file) = file else { return };
        let shared = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if h.pending_preferences != 0 || h.cleanup_running || h.refresh_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryBackupBusy), None);
                return;
            }
            h.pending_preferences += 1;
            h.index.clone()
        };
        let live = self.history_index_path();
        preference_queue().exec_async(move || {
            if restore {
                let prepared = Backup::read(&file, &live).and_then(|backup| {
                    let state = shared.lock().unwrap_or_else(|p| p.into_inner());
                    let preview = backup.preview(state.index.as_ref().ok_or(BackupError::Changed)?);
                    Ok((backup, preview, state.revision))
                });
                on_main(move |app| app.preview_restore(generation, prepared));
            } else {
                let frozen = shared.lock().unwrap_or_else(|p| p.into_inner()).index.clone();
                let result = frozen
                    .ok_or(BackupError::Changed)
                    .and_then(|index| index.save_backup(&file, &live))
                    .map(|count| (count, None));
                on_main(move |app| app.finish_transfer(generation, Msg::HistoryBackupSaved, result));
            }
        });
    }

    fn preview_restore(self: &Rc<Self>, generation: u64, result: Result<Prepared, BackupError>) {
        let prepared = match result {
            Ok(prepared) => prepared,
            Err(error) => return self.finish_transfer(generation, Msg::HistoryRestored, Err(error)),
        };
        let current = || {
            let h = self.history.borrow();
            h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
        };
        let strategy = if current() { lumora_ui::history_window::backup::choose(self.mtm, prepared.1) } else { None };
        let Some(strategy) = strategy.filter(|_| current()) else {
            self.history.borrow_mut().pending_preferences -= 1;
            return;
        };
        let shared = {
            let h = self.history.borrow();
            if h.pending_preferences != 1 || h.cleanup_running || h.refresh_running {
                drop(h);
                return self.finish_transfer(generation, Msg::HistoryRestored, Err(BackupError::Changed));
            }
            h.index.clone()
        };
        let live = self.history_index_path();
        let folder = self.settings.borrow().save_folder(&self.home);
        let title = if strategy == Strategy::Merge { Msg::HistoryMerged } else { Msg::HistoryRestored };
        preference_queue().exec_async(move || {
            let result =
                shared.lock().unwrap_or_else(|p| p.into_inner()).commit_restore(prepared, &live, &folder, strategy);
            on_main(move |app| app.finish_transfer(generation, title, result));
        });
    }

    fn finish_transfer(
        self: &Rc<Self>,
        generation: u64,
        title: Msg,
        result: Result<(usize, Option<Snapshot>), BackupError>,
    ) {
        self.history.borrow_mut().pending_preferences -= 1;
        let current = self.history_open() && self.history.borrow().generation.load(Ordering::SeqCst) == generation;
        match result {
            Ok((count, snapshot)) => {
                if let Some(snapshot) = snapshot {
                    self.history_loaded(snapshot);
                }
                if current {
                    if count == 0 {
                        self.notify(Notice::Warning(Msg::HistoryMergeUnchanged), None);
                    } else {
                        let unit = if count == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
                        self.notify(Notice::Success(title), Some(trf(unit, &[&count])));
                    }
                }
            }
            Err(error) if current => self.notify(Notice::Error(failure(error)), None),
            Err(_) => {}
        }
    }
}
