//! Route the checked snapshot through local Vision, review and one index update.
use super::{on_main, user_initiated, App, Notice};
use lumora_capture::{image, ocr};
use lumora_core::history::mask::{Error, Preview, Scan, Selection, MAX_IMAGES};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_ui::history_window::mask;
use std::rc::Rc;
use std::sync::atomic::Ordering;

fn failure(reason: Error) -> Msg {
    match reason {
        Error::Rules => Msg::HistoryMaskInvalid,
        Error::Recognition => Msg::HistoryMaskFailed,
        Error::Changed => Msg::HistoryMaskChanged,
        Error::TooLarge => Msg::HistoryMaskLarge,
        Error::Write => Msg::HistoryMaskWrite,
        Error::Rollback => Msg::HistoryMaskRollback,
    }
}

impl App {
    fn mask_current(&self, generation: u64) -> bool {
        let h = self.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
    }

    pub(super) fn history_mask(self: &Rc<Self>, selection: Option<Selection>) {
        let Some(selection) = selection else {
            return self.notify(Notice::Warning(Msg::HistoryMask), Some(trf(Msg::HistoryMaskSelect, &[&MAX_IMAGES])));
        };
        let generation = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.mask_running {
                drop(h);
                return self.notify(Notice::Warning(Msg::ToastBusy), None);
            }
            h.mask_running = true;
            h.generation.load(Ordering::SeqCst)
        };
        let Some(rules) = mask::configure(self.mtm).filter(|_| self.mask_current(generation)) else {
            self.history.borrow_mut().mask_running = false;
            return;
        };
        user_initiated().exec_async(move || {
            let result = selection.preview(&rules, |bytes| {
                objc2::rc::autoreleasepool(|_| {
                    let image = image::decode_image(bytes)?;
                    let boxes = ocr::recognize_boxes_sync(&image).ok()?;
                    let (width, height, bgra) = image::bgra_pixels(&image)?;
                    Some(Scan { width, height, bgra, boxes })
                })
            });
            on_main(move |app| {
                if app.review_mask(generation, result).is_none() {
                    app.history.borrow_mut().mask_running = false;
                }
            });
        });
    }

    fn review_mask(self: &Rc<Self>, generation: u64, result: Result<Preview, Error>) -> Option<()> {
        if !self.mask_current(generation) {
            return None;
        }
        let failed = |e| self.notify(Notice::Error(failure(e)), None);
        let preview = result.map_err(failed).ok()?;
        if preview.matched() == 0 {
            self.notify(Notice::Warning(Msg::HistoryMaskNone), None);
            return None;
        }
        let checked = mask::review(self.mtm, &preview).map_err(failed).ok()??;
        if !self.mask_current(generation) {
            return None;
        }
        let parent =
            lumora_ui::util::choose_export_directory(self.mtm, tr(Msg::HistoryMaskChoose), tr(Msg::RedactApply))?;
        if !self.mask_current(generation) {
            return None;
        }
        let shared = self.history.borrow().index.clone();
        let file = self.history_index_path();
        user_initiated().exec_async(move || {
            let staged = preview.stage(&parent, &checked, |w, h, pixels| {
                objc2::rc::autoreleasepool(|_| {
                    let masked = image::from_bgra(w, h, pixels).ok()?;
                    image::png_bytes(&masked, 1.0).ok()
                })
            });
            let result = staged.and_then(|batch| {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                let index = state.index.as_mut().ok_or(Error::Changed)?;
                batch.commit(index, &file)?;
                let items = index.items.clone();
                state.revision += 1;
                Ok((items, state.revision))
            });
            on_main(move |app| {
                app.history.borrow_mut().mask_running = false;
                match result {
                    Ok(snapshot) => {
                        app.history_loaded(snapshot);
                        app.notify(Notice::Success(Msg::HistoryMaskDone), None);
                    }
                    Err(error) => app.notify(Notice::Error(failure(error)), None),
                }
            });
        });
        Some(())
    }
}
