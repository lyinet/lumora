//! Follow a single frozen capture through review, repeated copies and save.
use super::*;
use history::ocr_entities::Workbench;
use lumora_ui::history_window::ocr_workbench::{review, Action};

impl App {
    pub(super) fn history_workbench(&self, path: Option<PathBuf>) {
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::WorkbenchSelect), None);
        };
        let Some(item) = self.history_item(&path) else {
            return self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
        };
        let generation = self.history.borrow().generation.load(Ordering::SeqCst);
        if !self.entities_ready(generation) {
            return;
        }
        user_initiated().exec_async(move || {
            let result = item.check_source().and_then(|_| Workbench::new(item));
            on_main(move |app| match result {
                Ok(panel) if app.workbench_current(generation, &panel) => app.review_workbench(generation, panel, None),
                Err(reason) if app.entities_ready(generation) => app.notify(Notice::Warning(reason), None),
                _ => {}
            });
        });
    }

    // OCR backfill and history refresh can land independently in the window
    // and index. Never publish a stale result or accept ambiguous file paths.
    fn workbench_current(&self, generation: u64, panel: &Workbench) -> bool {
        if !self.entities_ready(generation) {
            return false;
        }
        let unique = |items: &[HistoryItem]| {
            let mut rows = items.iter().filter(|item| item.path == panel.source().path);
            rows.next() == Some(panel.source()) && rows.next().is_none()
        };
        let h = self.history.borrow();
        let reason = match h.index.try_lock() {
            Ok(state) if state.index.as_ref().is_some_and(|index| unique(&index.items)) && unique(&h.snapshot) => {
                return true;
            }
            Ok(_) => Msg::HistoryEntitiesConflict,
            Err(_) => Msg::HistoryOcrReplaceBusy,
        };
        drop(h);
        self.notify(Notice::Warning(reason), None);
        false
    }

    fn review_workbench(&self, generation: u64, panel: Workbench, copied: Option<usize>) {
        let action = review(self.mtm, &panel, copied);
        if matches!(action, Action::Close) || !self.workbench_current(generation, &panel) {
            return;
        }
        let row = match action {
            Action::Close => return,
            Action::Save => return self.append_entities(panel.into_note(language()), generation, Msg::WorkbenchSaved),
            Action::Copy(i) => Some(i),
            Action::CopyAll => None,
        };
        let can_copy = self.history_copy_guard();
        user_initiated().exec_async(move || {
            let result =
                panel.source().check_source().and_then(|_| panel.copy_text(row).ok_or(Msg::HistoryEntitiesConflict));
            on_main(move |app| {
                if !can_copy(app) || !app.workbench_current(generation, &panel) {
                    return;
                }
                match result {
                    Err(reason) => app.notify(Notice::Warning(reason), None),
                    Ok(text) if !lumora_capture::clipboard::copy_text(&text) => {
                        app.notify(Notice::Warning(Msg::TextCopyFailed), None);
                    }
                    Ok(_) if row.is_some() => app.review_workbench(generation, panel, row),
                    Ok(_) => app.notify(Notice::Success(Msg::WorkbenchCopiedAll), None),
                }
            });
        });
    }
}
