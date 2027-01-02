//! Only indexed text goes to the comparison window. Check the source
//! off main before preview and again after each explicit copy request.
use super::*;
use lumora_ui::history_window::ocr_translation::Panel;

impl App {
    pub(super) fn history_translate_ocr(&self, path: Option<PathBuf>) {
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::HistoryTranslateSelect), None);
        };
        let Some(item) = self.history_item(&path) else {
            return self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
        };
        let generation = self.history.borrow().generation.load(Ordering::SeqCst);
        let lang = language();
        let settings = self.settings_path.clone();
        user_initiated().exec_async(move || {
            let result = item.check_source().and_then(|_| Panel::new(&item, lang, settings.as_deref()));
            on_main(move |app| {
                if !app.history_ocr_current(generation, &item) {
                    return;
                }
                match result {
                    Ok(panel) => app.history_translation_panel(generation, item, panel),
                    Err(reason) => app.notify(Notice::Warning(reason), None),
                }
            });
        });
    }

    fn history_translation_panel(&self, generation: u64, item: HistoryItem, mut panel: Panel) {
        let Some(copy) = panel.review(self.mtm, &item) else { return };
        let can_copy = self.history_copy_guard();
        user_initiated().exec_async(move || {
            let source = item.check_source();
            on_main(move |app| {
                if !can_copy(app) || !app.history_ocr_current(generation, &item) {
                    return;
                }
                if let Err(reason) = source {
                    return app.notify(Notice::Warning(reason), None);
                }
                if !lumora_capture::clipboard::copy_text(&copy.text) {
                    return app.notify(Notice::Warning(Msg::TextCopyFailed), None);
                }
                if let Some(index) = copy.line {
                    // Return to the same row for subsequent copies. Only
                    // display the confirmation after a successful write.
                    panel.copied(index);
                    app.history_translation_panel(generation, item, panel);
                } else {
                    app.notify(Notice::Success(Msg::HistoryTranslateCopied), None);
                }
            });
        });
    }
}
