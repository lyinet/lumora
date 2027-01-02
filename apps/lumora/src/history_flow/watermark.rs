//! Render text on main, decode and publish each checked screenshot on the worker.
//! Share the composition slot with stitch and collage to guard nested panels.
use super::{long_image::decode, on_main, user_initiated, App, Notice};
use lumora_capture::image;
use lumora_core::history::long_image::Error;
use lumora_core::history::watermark::{Draft, Preview, Selection, MAX_IMAGES};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_ui::history_window::watermark::{self, Choice};
use std::rc::Rc;

impl App {
    pub(super) fn history_watermark(self: &Rc<Self>, selection: Option<Selection>) {
        let Some(selection) = selection else {
            return self
                .notify(Notice::Warning(Msg::HistoryWatermark), Some(trf(Msg::WatermarkSelect, &[&MAX_IMAGES])));
        };
        let Some(generation) = self.begin_composition() else { return };
        self.configure_watermark(generation, selection, Draft::default());
    }

    fn configure_watermark(self: &Rc<Self>, generation: u64, selection: Selection, mut draft: Draft) {
        let stamp = watermark::configure(self.mtm, &mut draft);
        let Some(stamp) = stamp.filter(|_| self.stitch_current(generation)) else {
            self.history.borrow_mut().long_image_running = false;
            return;
        };
        user_initiated().exec_async(move || {
            let preview = selection.prepare(stamp, decode);
            on_main(move |app| {
                if app.review_watermark(generation, selection, draft, preview).is_none() {
                    app.history.borrow_mut().long_image_running = false;
                }
            });
        });
    }

    fn review_watermark(
        self: &Rc<Self>,
        generation: u64,
        selection: Selection,
        draft: Draft,
        preview: Preview,
    ) -> Option<()> {
        if !self.stitch_current(generation) {
            return None;
        }
        let choice = watermark::review(self.mtm, &preview);
        if !self.stitch_current(generation) {
            return None;
        }
        match choice {
            Choice::Back => {
                self.configure_watermark(generation, selection, draft);
                return Some(());
            }
            Choice::Create if preview.sample().is_some() => {}
            _ => return None,
        }
        let folder =
            lumora_ui::util::choose_export_directory(self.mtm, tr(Msg::WatermarkChoose), tr(Msg::WatermarkCreate))?;
        if !self.stitch_current(generation) {
            return None;
        }
        let shared = self.history.borrow().index.clone();
        let file = self.history_index_path();
        user_initiated().exec_async(move || {
            let mut updated = false;
            let rows = preview.publish(&folder, decode, image::write_watermark_png, |staged| {
                let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                staged.commit(state.index.as_mut().ok_or(Error::Changed)?, &file)?;
                state.revision += 1;
                updated = true;
                Ok(())
            });
            let snapshot = if updated {
                let state = shared.lock().unwrap_or_else(|e| e.into_inner());
                state.index.as_ref().map(|index| (index.items.clone(), state.revision))
            } else {
                None
            };
            on_main(move |app| {
                app.history.borrow_mut().long_image_running = false;
                if let Some(snapshot) = snapshot {
                    app.history_loaded(snapshot);
                }
                if app.stitch_current(generation) {
                    watermark::report(app.mtm, &rows);
                }
            });
        });
        Some(())
    }
}
