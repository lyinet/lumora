//! Share the image export slot with composition. Only dialog and save-panel
//! decisions run on the main thread. The history index stays read-only.
use super::{on_main, user_initiated, App, Notice};
use lumora_capture::image;
use lumora_core::history::long_image::Error;
use lumora_core::history::metadata::{Mode, Preview, Selection};
use lumora_core::i18n::{tr, Msg};
use lumora_ui::history_window::metadata_inspector;
use std::rc::Rc;

fn failure(error: Error) -> Msg {
    match error {
        Error::Changed => Msg::HistoryLongChanged,
        Error::Destination => Msg::HistoryLongDestination,
        Error::Size => Msg::MetadataSize,
        Error::Decode => Msg::MetadataDecode,
        _ => Msg::MetadataWrite,
    }
}

impl App {
    pub(super) fn history_metadata(self: &Rc<Self>, selection: Option<Selection>) {
        let Some(selection) = selection else {
            return self.notify(Notice::Warning(Msg::MetadataSelect), None);
        };
        let Some(generation) = self.begin_composition() else { return };
        user_initiated().exec_async(move || {
            let result = selection.inspect(image::validate_screenshot_png);
            on_main(move |app| {
                if app.review_metadata(generation, result).is_none() {
                    app.history.borrow_mut().long_image_running = false;
                }
            });
        });
    }

    fn review_metadata(&self, generation: u64, result: Result<Preview, Error>) -> Option<()> {
        if !self.stitch_current(generation) {
            return None;
        }
        let preview = match result {
            Ok(preview) => preview,
            Err(error) => {
                self.notify(Notice::Error(failure(error)), None);
                return None;
            }
        };
        let mode = metadata_inspector::review(self.mtm, &preview)?;
        if !self.stitch_current(generation) {
            return None;
        }
        let name = match mode {
            Mode::Strip => Msg::MetadataStripName,
            Mode::Keep => Msg::MetadataKeepName,
        };
        let folder = self.settings.borrow().save_folder(&self.home);
        let path = lumora_ui::util::choose_save_path(self.mtm, &folder, tr(name), "png")?;
        if !self.stitch_current(generation) {
            return None;
        }
        let shared = self.history.borrow().index.clone();
        user_initiated().exec_async(move || {
            let result = preview.stage(path, mode).and_then(|staged| {
                let state = shared.lock().unwrap_or_else(|e| e.into_inner());
                staged.publish_copy(state.index.as_ref().ok_or(Error::Changed)?)
            });
            on_main(move |app| {
                app.history.borrow_mut().long_image_running = false;
                let notice = match result {
                    Ok(()) => Notice::Success(Msg::MetadataSaved),
                    Err(error) => Notice::Error(failure(error)),
                };
                app.notify(notice, None);
            });
        });
        Some(())
    }
}
