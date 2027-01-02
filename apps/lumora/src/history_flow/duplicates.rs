//! Discover on the history queue, ask on main with no lock held, then
//! revalidate only confirmed paths against the live index before moving.

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use lumora_capture::image::bgra_pixels;
use lumora_core::history::duplicates::{
    find, find_cleanup, find_visual, Group, PerceptualHash, Plan, Report, TrashMove, Undo,
};
use lumora_core::i18n::Msg;
use lumora_ui::history_window::duplicates::{self as dialogs, Choice};

use super::{on_main, system, user_initiated, App, Thumbnailer, VersionedIndex};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Duplicates,
    Visual,
    Cleanup,
}

struct Review {
    generation: u64,
    mode: Mode,
    groups: std::vec::IntoIter<Group>,
    total: usize,
    plan: Plan,
}

impl VersionedIndex {
    fn apply_duplicates(
        &mut self,
        plan: Plan,
        path: &Path,
        trash: impl FnMut(&Path) -> TrashMove,
    ) -> Result<(Report, bool, Undo), Msg> {
        let index = self.index.as_mut().ok_or(Msg::HistoryCleanupChanged)?;
        let (report, undo) = plan.apply_recoverable(index, trash);
        let mut saved = true;
        if report.index_changed() {
            self.revision += 1;
            // Keep individual failures visible even if saving the index fails.
            saved = index.save(path).is_ok();
        }
        Ok((report, saved, undo))
    }

    fn restore_duplicates(&mut self, undo: Undo, path: &Path) -> (usize, bool) {
        let Some(index) = self.index.as_mut() else { return (0, false) };
        let count = undo.restore(index);
        if count == 0 {
            return (0, true);
        }
        self.revision += 1;
        (count, index.save(path).is_ok())
    }
}

impl Review {
    fn current(&self, app: &App) -> bool {
        let h = app.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == self.generation
    }

    // Decode only the group being reviewed. Never reuse a path-based thumbnail
    // that might have been generated for a replaced screenshot.
    fn next(mut self) {
        let Some(group) = self.groups.next() else {
            on_main(move |app| {
                app.end_duplicate_review();
                if self.current(app) {
                    let key = match self.mode {
                        Mode::Cleanup => Msg::CleanupNone,
                        Mode::Visual => Msg::HistoryNearNone,
                        Mode::Duplicates => Msg::HistoryDuplicatesNone,
                    };
                    dialogs::message(app.mtm, key);
                }
            });
            return;
        };
        let decoder = Thumbnailer::new(204);
        let images: Vec<_> = group.members().iter().map(|m| decoder.file(&m.item().path)).collect();
        on_main(move |app| {
            if !self.current(app) {
                app.end_duplicate_review();
                return;
            }
            let number = self.total - self.groups.len();
            let choice = dialogs::review(app.mtm, &group, number, self.total, &images);
            if !self.current(app) {
                app.end_duplicate_review();
                return;
            }
            match choice {
                Choice::Keep(i) => self.plan.keep(group, i),
                Choice::Checked(i, flags) => self.plan.keep_checked(group, i, &flags),
                Choice::Skip => {}
                Choice::Cancel => {
                    app.end_duplicate_review();
                    return;
                }
            }
            if self.groups.len() == 0 {
                self.confirm(app);
            } else {
                user_initiated().exec_async(move || self.next());
            }
        });
    }

    fn confirm(self, app: &Rc<App>) {
        if self.plan.group_count() == 0 {
            app.end_duplicate_review();
            dialogs::message(app.mtm, Msg::HistoryDuplicatesNoTargets);
            return;
        }
        if !dialogs::confirm(app.mtm, &self.plan, self.mode == Mode::Cleanup) || !self.current(app) {
            app.end_duplicate_review();
            return;
        }
        // A star or tag edit may still be queued behind another index writer.
        if app.history.borrow().pending_preferences != 0 {
            app.end_duplicate_review();
            dialogs::message(app.mtm, Msg::HistoryCleanupChanged);
            return;
        }
        if self.mode == Mode::Cleanup {
            return app.commit_cleanup(self.generation, self.plan);
        }
        let shared = app.history.borrow().index.clone();
        let live = app.history.borrow().generation.clone();
        let path = app.history_index_path();
        let generation = self.generation;
        user_initiated().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                if live.load(Ordering::SeqCst) != generation {
                    Err(Msg::HistoryCleanupChanged)
                } else {
                    state.apply_duplicates(self.plan, &path, |p| {
                        if self.mode == Mode::Visual {
                            system::trash_with_receipt(p)
                        } else if system::move_to_trash(p) {
                            TrashMove::Moved(None)
                        } else {
                            TrashMove::Failed
                        }
                    })
                }
            };
            on_main(move |app| {
                if app.history.borrow().generation.load(Ordering::SeqCst) == generation {
                    match result {
                        Ok((report, saved, undo)) => {
                            let total = undo.count();
                            if dialogs::result(app.mtm, &report, saved, total)
                                && total > 0
                                && app.history.borrow().generation.load(Ordering::SeqCst) == generation
                            {
                                user_initiated().exec_async(move || {
                                    let (count, saved) = shared
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .restore_duplicates(undo, &path);
                                    on_main(move |app| {
                                        app.finish_duplicate_moves();
                                        if app.history.borrow().generation.load(Ordering::SeqCst) == generation {
                                            dialogs::restored(app.mtm, count, total, saved);
                                        }
                                    });
                                });
                                return;
                            }
                        }
                        Err(msg) => dialogs::message(app.mtm, msg),
                    }
                }
                app.finish_duplicate_moves();
            });
        });
    }
}

impl App {
    pub(super) fn history_find_duplicates(self: &Rc<Self>, visual: bool) {
        self.start_duplicate_review(if visual { Mode::Visual } else { Mode::Duplicates });
    }

    pub(super) fn history_cleanup_similar(self: &Rc<Self>) {
        self.start_duplicate_review(Mode::Cleanup);
    }

    pub(super) fn begin_duplicate_review(&self) -> Option<u64> {
        let mut h = self.history.borrow_mut();
        if h.window.is_none() || h.cleanup_running {
            return None;
        }
        if h.pending_preferences != 0 || h.refresh_running || h.integrity_running {
            drop(h);
            dialogs::message(self.mtm, Msg::HistoryCleanupChanged);
            return None;
        }
        h.cleanup_running = true;
        if let Some(window) = &h.window {
            window.set_duplicate_busy(true);
        }
        Some(h.generation.load(Ordering::SeqCst))
    }

    fn start_duplicate_review(self: &Rc<Self>, mode: Mode) {
        let Some(generation) = self.begin_duplicate_review() else { return };
        let shared = self.history.borrow().index.clone();
        user_initiated().exec_async(move || {
            let items = shared.lock().unwrap_or_else(|p| p.into_inner()).index.as_ref().map(|idx| idx.items.clone());
            let groups = match items {
                Some(rows) if !rows.is_empty() && mode != Mode::Duplicates => {
                    let decoder = Thumbnailer::new(144);
                    let decode = |path: &Path| {
                        let image = decoder.file(path)?;
                        let (width, height, pixels) = bgra_pixels(&image)?;
                        PerceptualHash::from_bgra(width, height, &pixels)
                    };
                    if mode == Mode::Cleanup {
                        find_cleanup(&rows, decode)
                    } else {
                        find_visual(&rows, decode)
                    }
                }
                Some(rows) if !rows.is_empty() => find(&rows),
                other => {
                    let msg =
                        if other.is_some() { Msg::HistoryDuplicatesEmpty } else { Msg::HistoryCleanupUnavailable };
                    on_main(move |app| {
                        app.end_duplicate_review();
                        if app.history_open() && app.history.borrow().generation.load(Ordering::SeqCst) == generation {
                            dialogs::message(app.mtm, msg);
                        }
                    });
                    return;
                }
            };
            Review { generation, mode, total: groups.len(), groups: groups.into_iter(), plan: Plan::default() }.next();
        });
    }

    fn finish_duplicate_moves(self: &Rc<Self>) {
        self.end_duplicate_review();
        if self.history_open() {
            self.refresh_history();
        }
    }

    pub(super) fn end_duplicate_review(&self) {
        let mut h = self.history.borrow_mut();
        h.cleanup_running = false;
        if let Some(window) = &h.window {
            window.set_duplicate_busy(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::history::{FileMeta, HistoryIndex, HistoryItem, ItemKind};
    use std::fs;

    #[test]
    fn only_partial_move_saves_surviving_document_instead_of_missing_png() {
        let dir = std::env::temp_dir().join(format!("lumora-duplicate-partial-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut index = HistoryIndex::default();
        let doc = dir.join("old.lumora");
        fs::write(&doc, b"editable").unwrap();
        for name in ["old.png", "latest.png"] {
            let path = dir.join(name);
            fs::write(&path, b"synthetic").unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            if name == "old.png" {
                row.created_at = 1;
                row.document = Some(doc.clone());
                row.details.note = "keep with edits".into();
                row.ocr_text = Some("PNG only".into());
            }
            index.items.push(row);
        }
        let mut plan = Plan::default();
        let group = find(&index.items).pop().unwrap();
        let latest = group.newest_index();
        plan.keep(group, latest);
        let file = dir.join("history.json");
        index.save(&file).unwrap();
        let mut state = VersionedIndex { index: Some(index), revision: 1 };
        let (report, saved, _) = state
            .apply_duplicates(plan, &file, |p| {
                if p.ends_with("old.png") && fs::rename(p, dir.join("synthetic-trash")).is_ok() {
                    TrashMove::Moved(None)
                } else {
                    TrashMove::Failed
                }
            })
            .unwrap();
        assert_eq!((report.moved, report.failures.len(), saved, state.revision), (0, 1, true, 2));
        let reloaded = HistoryIndex::load(&file).unwrap();
        assert_eq!(reloaded.items.len(), 2);
        assert!(reloaded.get(&dir.join("old.png")).is_none());
        let orphan = reloaded.get(&doc).unwrap();
        assert_eq!(orphan.kind, ItemKind::Document);
        assert_eq!(orphan.details.note, "keep with edits");
        assert!(orphan.ocr_text.is_none());
        assert!(reloaded.items.iter().all(|i| i.path.is_file()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_only_successful_rows_and_keep_errors_on_save_failure() {
        for save_ok in [true, false] {
            let dir = std::env::temp_dir().join(format!("lumora-duplicate-save-{save_ok}-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let mut index = HistoryIndex::default();
            for name in ["a.png", "b.png", "c.png"] {
                let path = dir.join(name);
                fs::write(&path, b"synthetic").unwrap();
                let meta = FileMeta::of(&path).unwrap();
                let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
                item.favorite = name == "a.png";
                index.items.push(item);
            }
            let mut plan = Plan::default();
            plan.keep(find(&index.items).pop().unwrap(), 0);
            let mut state = VersionedIndex { index: Some(index), revision: 7 };
            let file = if save_ok { dir.join("history.json") } else { dir.clone() };
            let (report, saved, _) = state
                .apply_duplicates(plan, &file, |p| {
                    if p.ends_with("c.png") {
                        TrashMove::Moved(None)
                    } else {
                        TrashMove::Failed
                    }
                })
                .unwrap();
            assert_eq!(report.moved, 1);
            assert_eq!(report.failures.len(), 1);
            assert_eq!(saved, save_ok);
            assert_eq!(state.revision, 8);
            assert_eq!(state.index.as_ref().unwrap().items.len(), 2);
            if saved {
                let reloaded = HistoryIndex::load(&file).unwrap();
                assert!(reloaded.get(&dir.join("a.png")).unwrap().favorite);
                assert!(reloaded.get(&dir.join("b.png")).is_some());
                assert!(reloaded.get(&dir.join("c.png")).is_none());
            }
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
