//! Stitched images and comparisons share a single export slot and the same
//! exclusive PNG publication transaction. AppKit always runs on main.
use super::{on_main, user_initiated, App, Notice};
use lumora_capture::image;
use lumora_core::history::collage::{self, Issue};
use lumora_core::history::long_image::{Error, Preview, Selection, MAX_IMAGES};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_ui::history_window::{collage as comparison, long_image};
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

pub(super) fn decode(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    objc2::rc::autoreleasepool(|_| {
        let source = image::decode_image(bytes)?;
        image::bgra_pixels(&source)
    })
}

enum Review {
    Stitch(Preview),
    Compare(collage::Selection, collage::Preview),
}

impl App {
    pub(super) fn stitch_current(&self, generation: u64) -> bool {
        let h = self.history.borrow();
        h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
    }

    pub(super) fn begin_composition(&self) -> Option<u64> {
        let mut h = self.history.borrow_mut();
        h.window.as_ref()?;
        if h.long_image_running {
            drop(h);
            self.notify(Notice::Warning(Msg::ToastBusy), None);
            return None;
        }
        h.long_image_running = true;
        Some(h.generation.load(Ordering::SeqCst))
    }

    pub(super) fn history_stitch(self: &Rc<Self>, selection: Option<Selection>) {
        let Some(selection) = selection else {
            return self
                .notify(Notice::Warning(Msg::HistoryLongImage), Some(trf(Msg::HistoryLongSelect, &[&MAX_IMAGES])));
        };
        let Some(generation) = self.begin_composition() else { return };
        let Some((selection, layout)) =
            long_image::configure(self.mtm, selection).filter(|_| self.stitch_current(generation))
        else {
            self.history.borrow_mut().long_image_running = false;
            return;
        };
        user_initiated().exec_async(move || {
            let preview = selection.prepare(layout, decode).map(Review::Stitch).map_err(|e| (e, vec![]));
            on_main(move |app| app.review_composition(generation, preview));
        });
    }

    pub(super) fn history_collage(self: &Rc<Self>, selection: Option<collage::Selection>) {
        let Some(selection) = selection else {
            return self.notify(
                Notice::Warning(Msg::HistoryCollage),
                Some(trf(Msg::HistoryLongSelect, &[&collage::MAX_IMAGES])),
            );
        };
        let Some(generation) = self.begin_composition() else { return };
        user_initiated().exec_async(move || {
            let preview = match selection.prepare(decode) {
                Ok(preview) => Ok(Review::Compare(selection, preview)),
                Err(error) => Err((error, selection.issues())),
            };
            on_main(move |app| app.review_composition(generation, preview));
        });
    }

    fn composition_error(&self, error: Error, issues: &[Issue], compare: bool) {
        if !issues.is_empty() {
            comparison::show_issues(self.mtm, issues);
        } else {
            let msg = if compare && error == Error::Write { Msg::HistoryCollageWrite } else { failure(error) };
            self.notify(Notice::Error(msg), None);
        }
    }

    fn review_composition(self: &Rc<Self>, generation: u64, result: Result<Review, (Error, Vec<Issue>)>) {
        let started = self.stitch_current(generation).then_some(result).and_then(|result| match result {
            Err((error, issues)) => {
                self.composition_error(error, &issues, false);
                None
            }
            Ok(Review::Stitch(preview)) => {
                let image = long_image::review(self.mtm, preview)?;
                self.export_composition(generation, None, move |path| image.stage(path, image::write_long_png))
            }
            Ok(Review::Compare(selection, preview)) => {
                let image = comparison::review(self.mtm, preview)?;
                self.export_composition(generation, Some(selection), move |path| {
                    image.stage(path, image::write_collage_png)
                })
            }
        });
        if started.is_none() {
            self.history.borrow_mut().long_image_running = false;
        }
    }

    /// Check the window generation after each nested modal loop, including
    /// the system save panel. Never hold the index lock while encoding.
    fn export_composition(
        self: &Rc<Self>,
        generation: u64,
        sources: Option<collage::Selection>,
        stage: impl FnOnce(std::path::PathBuf) -> Result<lumora_core::history::long_image::Staged, Error> + Send + 'static,
    ) -> Option<()> {
        if !self.stitch_current(generation) {
            return None;
        }
        let compare = sources.is_some();
        let name = if compare { Msg::HistoryCollageName } else { Msg::HistoryLongName };
        let folder = self.settings.borrow().save_folder(&self.home);
        let output = lumora_ui::util::choose_save_path(self.mtm, &folder, tr(name), "png")?;
        if !self.stitch_current(generation) {
            return None;
        }
        let index_path = self.history_index_path();
        let shared = self.history.borrow().index.clone();
        user_initiated().exec_async(move || {
            let result = stage(output)
                .and_then(|staged| {
                    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                    let index = state.index.as_mut().ok_or(Error::Changed)?;
                    staged.commit(index, &index_path)?;
                    let items = index.items.clone();
                    state.revision += 1;
                    Ok((items, state.revision))
                })
                .map_err(|e| (e, sources.as_ref().map_or_else(Vec::new, collage::Selection::issues)));
            on_main(move |app| {
                app.history.borrow_mut().long_image_running = false;
                match result {
                    Ok(snapshot) => {
                        app.history_loaded(snapshot);
                        let saved = if compare { Msg::HistoryCollageSaved } else { Msg::HistoryLongSaved };
                        app.notify(Notice::Success(saved), None);
                    }
                    Err((error, issues)) => app.composition_error(error, &issues, compare),
                }
            });
        });
        Some(())
    }
}
