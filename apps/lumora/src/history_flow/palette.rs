//! Decode a verified history screenshot once. Sampling and copying then
//! use the same immutable snapshot as the displayed image.
use super::{on_main, user_initiated, App, Notice};
use lumora_capture::{clipboard, image};
use lumora_core::history::palette::Screenshot;
use lumora_core::i18n::Msg;
use lumora_ui::history_window::palette::Panel;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

impl App {
    pub(super) fn history_palette(&self, path: Option<PathBuf>) {
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::HistoryPaletteSelect), None);
        };
        let Some(item) = self.history_item(&path) else {
            return self.notify(Notice::Warning(Msg::HistoryPaletteChanged), None);
        };
        let generation = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.palette_running {
                drop(h);
                return self.notify(Notice::Warning(Msg::ToastBusy), None);
            }
            h.palette_running = true;
            h.generation.load(Ordering::SeqCst)
        };
        let settings = self.settings_path.clone();
        user_initiated().exec_async(move || {
            let result = Screenshot::load(&item, |bytes| {
                objc2::rc::autoreleasepool(|_| image::bgra_pixels(&image::decode_image(bytes)?))
            })
            .map(|image| Panel::new(image, settings.as_deref()));
            on_main(move |app| {
                let current = {
                    let h = app.history.borrow();
                    h.window.is_some() && h.generation.load(Ordering::SeqCst) == generation
                };
                if current {
                    let result = if app
                        .history_item(&path)
                        .is_some_and(|row| row.kind == item.kind && row.file_identity == item.file_identity)
                    {
                        result.and_then(|panel| panel.show(app.mtm, clipboard::copy_text))
                    } else {
                        Err(Msg::HistoryPaletteChanged)
                    };
                    if let Err(reason) = result {
                        app.notify(Notice::Warning(reason), None);
                    }
                }
                app.history.borrow_mut().palette_running = false;
            });
        });
    }
}
