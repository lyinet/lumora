use super::*;
use crate::util::ns_rgb8;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};

mod build;
mod canvas;
pub(super) use build::run;

#[derive(Clone, Copy)]
enum Action {
    Copy(Format),
    Text,
    Background,
    Check,
    Switch,
    Choose,
    New,
    Rename,
    Delete,
    Add,
    Replace,
    Remove,
}

struct Controls {
    mtm: MainThreadMarker,
    panel: RefCell<Panel>,
    copy: fn(&str) -> bool,
    loupe: Retained<NSImageView>,
    point: Retained<NSTextField>,
    sample: Retained<NSTextField>,
    values: [Retained<NSTextField>; 3],
    text: Retained<NSTextField>,
    background: Retained<NSTextField>,
    example: Retained<NSTextField>,
    result: Retained<NSTextField>,
    palettes: Retained<NSPopUpButton>,
    colors: Retained<NSPopUpButton>,
    status: Retained<NSTextField>,
    buttons: Vec<(Action, Retained<NSButton>)>,
}

fn image((w, h, bytes): (usize, usize, Vec<u8>)) -> Option<Retained<NSImage>> {
    let cg = lumora_capture::image::from_bgra(w, h, &bytes).ok()?;
    Some(NSImage::initWithCGImage_size(NSImage::alloc(), &cg, CGSize::new(w as f64, h as f64)))
}

fn set(field: &NSTextField, text: &str) {
    let value = NSString::from_str(text);
    field.setStringValue(&value);
    field.setToolTip(Some(&value));
}

impl Controls {
    fn refresh_sample(&self) {
        let p = self.panel.borrow();
        let (x, y) = p.position;
        if p.sampled {
            let grid = image(p.image.loupe(x, y));
            self.loupe.setImage(grid.as_deref());
            set(&self.point, &trf(Msg::HistoryPalettePoint, &[&x, &y]));
        } else {
            self.loupe.setImage(None);
            set(&self.point, tr(Msg::HistoryPaletteColors));
        }
        self.sample.setBackgroundColor(Some(&ns_rgb8(p.color)));
        let ink = if p.color.prefers_dark_text() { NSColor::blackColor() } else { NSColor::whiteColor() };
        self.sample.setTextColor(Some(&ink));
        set(&self.sample, &p.color.hex());
        for (label, format) in self.values.iter().zip([Format::Hex, Format::Rgb, Format::Hsl]) {
            set(label, &p.value(format));
        }
    }

    fn check(&self) {
        let mut p = self.panel.borrow_mut();
        if !p.compare(&self.text.stringValue().to_string(), &self.background.stringValue().to_string()) {
            self.example.setHidden(true);
            set(&self.result, tr(Msg::HistoryPaletteInvalid));
            return;
        }
        self.example.setHidden(false);
        self.example.setTextColor(Some(&ns_rgb8(p.text)));
        self.example.setBackgroundColor(Some(&ns_rgb8(p.background)));
        set(&self.result, &p.report());
    }

    fn refresh_library(&self) {
        let p = self.panel.borrow();
        self.palettes.removeAllItems();
        if p.palettes().is_empty() {
            self.palettes.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryPaletteEmpty)));
        }
        for (i, palette) in p.palettes().iter().enumerate() {
            let title = format!("{}. {} · {}", i + 1, palette.name, palette.colors.len());
            self.palettes.addItemWithTitle(&NSString::from_str(&title));
        }
        self.palettes.selectItemAtIndex(p.active as isize);
        self.palettes.setEnabled(p.palette().is_some());
        self.colors.removeAllItems();
        self.colors.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryPaletteLoad)));
        let swatches = p.palette().map_or(&[][..], |s| s.colors.as_slice());
        for (i, color) in swatches.iter().enumerate() {
            self.colors.addItemWithTitle(&NSString::from_str(&color.hex()));
            if let Some(item) = self.colors.itemAtIndex((i + 1) as isize) {
                let tile = image((14, 14, [color.b, color.g, color.r, 255].repeat(14 * 14)));
                item.setImage(tile.as_deref());
            }
        }
        self.colors.selectItemAtIndex(p.selected.map_or(0, |i| i + 1) as isize);
        self.colors.setEnabled(!swatches.is_empty());
        for (action, button) in &self.buttons {
            button.setEnabled(match action {
                Action::New => p.library.is_some(),
                Action::Delete | Action::Rename | Action::Add => p.palette().is_some(),
                Action::Remove | Action::Replace => p.selected.is_some(),
                _ => true,
            });
        }
    }

    fn perform(&self, action: Action) {
        match action {
            Action::Copy(format) => set(&self.status, &self.panel.borrow().copy(format, self.copy)),
            Action::Text | Action::Background | Action::Check => {
                let hex = self.panel.borrow().color.hex();
                match action {
                    Action::Text => set(&self.text, &hex),
                    Action::Background => set(&self.background, &hex),
                    _ => {}
                }
                self.check();
            }
            Action::Switch => {
                self.panel.borrow_mut().switch(self.palettes.indexOfSelectedItem() as usize);
                self.refresh_library();
                set(&self.status, "");
            }
            Action::Choose => {
                let i = self.colors.indexOfSelectedItem();
                self.panel.borrow_mut().choose(usize::try_from(i - 1).ok());
                self.refresh_sample();
                self.refresh_library();
                set(&self.status, "");
            }
            _ => self.edit(action),
        }
    }

    fn edit(&self, action: Action) {
        // No RefCell borrows across nested AppKit modal loops.
        let (active, selected, color, name) = {
            let p = self.panel.borrow();
            (p.active, p.selected, p.color, p.palette().map(|s| s.name.clone()).unwrap_or_default())
        };
        let edit = match action {
            Action::New | Action::Rename => {
                let new = matches!(action, Action::New);
                let Some(value) = name_prompt(self.mtm, if new { "" } else { &name }, color) else { return };
                if new {
                    Edit::Create(value, color)
                } else {
                    Edit::Rename(active, value)
                }
            }
            Action::Delete => {
                let alert = NSAlert::new(self.mtm);
                alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryPaletteConfirm, &[&name])));
                alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
                alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryPaletteDeleteNow)));
                if alert.runModal() != NSAlertSecondButtonReturn {
                    return;
                }
                Edit::Delete(active)
            }
            Action::Add => Edit::Add(active, color),
            Action::Replace | Action::Remove => {
                let Some(i) = selected else { return };
                if matches!(action, Action::Replace) {
                    Edit::Replace(active, i, color)
                } else {
                    Edit::Remove(active, i)
                }
            }
            _ => return,
        };
        let result = self.panel.borrow_mut().edit(edit);
        match result {
            Ok(()) => {
                self.refresh_library();
                set(&self.status, tr(Msg::HistoryPaletteSaved));
            }
            Err(error) => set(&self.status, &reason(error)),
        }
    }
}

fn name_prompt(mtm: MainThreadMarker, original: &str, color: Rgb8) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryPaletteName)));
    if original.is_empty() {
        alert.setInformativeText(&NSString::from_str(&trf(Msg::HistoryPaletteNewHelp, &[&color.hex()])));
    }
    let field = NSTextField::textFieldWithString(&NSString::from_str(original), mtm);
    field.setFrame(cg_rect(Rect::new(0., 0., 324., 28.)));
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryPaletteName))));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}
