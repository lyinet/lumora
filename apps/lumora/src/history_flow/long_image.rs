//! Keep AppKit on main and all decoding, encoding and file checks off main.
use super::{on_main, user_initiated, App, Notice};
use lumora_capture::image;
use lumora_core::history::long_image::{Error, Preview, Selection, MAX_IMAGES};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_ui::history_window::long_image;
use std::rc::Rc;
use std::sync::atomic::Ordering;

fn failure(error: Error) -> Msg {
    match error {
        Error::Changed => Msg::HistoryLongChanged,
        Error::Decode => Msg::HistoryLongDecode,
        Error::Size => Msg::HistoryLongSize,
        Error::Crop => Msg::HistoryLongCrop,
        Error::Destination => Msg::HistoryLongDestination,
        Error::Write => Msg::HistoryLongWrite,
        Error::Rollback => Msg::HistoryLongRollback,
    }
}

impl App {
    fn stitch_current(&self, generation: u64) -> bool {
        let h = self.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
    }

    pub(super) fn history_stitch(self: &Rc<Self>, selection: Option<Selection>) {
        let Some(selection) = selection else {
            return self
                .notify(Notice::Warning(Msg::HistoryLongImage), Some(trf(Msg::HistoryLongSelect, &[&MAX_IMAGES])));
        };
        let generation = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.long_image_running {
                drop(h);
                return self.notify(Notice::Warning(Msg::ToastBusy), None);
            }
            h.long_image_running = true;
            h.generation.load(Ordering::SeqCst)
        };
        let Some((selection, layout)) =
            long_image::configure(self.mtm, selection).filter(|_| self.stitch_current(generation))
        else {
            self.history.borrow_mut().long_image_running = false;
            return;
        };
        user_initiated().exec_async(move || {
            let preview = selection.prepare(layout, |bytes| {
                objc2::rc::autoreleasepool(|_| {
                    let source = image::decode_image(bytes)?;
                    image::bgra_pixels(&source)
                })
            });
            on_main(move |app| {
                if app.review_stitch(generation, preview).is_none() {
                    app.history.borrow_mut().long_image_running = false;
                }
            });
        });
    }

    /// A cancelled panel never starts an export. Check the window generation
    /// after each nested modal loop, including the system save panel.
    fn review_stitch(self: &Rc<Self>, generation: u64, preview: Result<Preview, Error>) -> Option<()> {
        if !self.stitch_current(generation) {
            return None;
        }
        let preview = preview.map_err(|e| self.notify(Notice::Error(failure(e)), None)).ok()?;
        let image = long_image::review(self.mtm, preview)?;
        if !self.stitch_current(generation) {
            return None;
        }
        let folder = self.settings.borrow().save_folder(&self.home);
        let output = lumora_ui::util::choose_save_path(self.mtm, &folder, tr(Msg::HistoryLongName), "png")?;
        if !self.stitch_current(generation) {
            return None;
        }
        let index_path = self.history_index_path();
        let shared = self.history.borrow().index.clone();
        // After explicit confirmation finish the export even if the user
        // closes History. Never hold its lock while streaming pixels.
        user_initiated().exec_async(move || {
            let result = image.stage(output, image::write_long_png).and_then(|staged| {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                let index = state.index.as_mut().ok_or(Error::Changed)?;
                staged.commit(index, &index_path)?;
                let items = index.items.clone();
                state.revision += 1;
                Ok((items, state.revision))
            });
            on_main(move |app| {
                app.history.borrow_mut().long_image_running = false;
                match result {
                    Ok(snapshot) => {
                        app.history_loaded(snapshot);
                        app.notify(Notice::Success(Msg::HistoryLongSaved), None);
                    }
                    Err(e) => app.notify(Notice::Error(failure(e)), None),
                }
            });
        });
        Some(())
    }
}
