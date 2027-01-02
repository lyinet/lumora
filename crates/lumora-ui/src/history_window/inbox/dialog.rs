use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSComboBox, NSEventModifierFlags};

pub type Image = CFRetained<CGImage>;

pub(super) fn name(mtm: MainThreadMarker, title: Msg, hint: Msg, names: &[&str], initial: &str) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(title)));
    alert.setInformativeText(&NSString::from_str(tr(hint)));
    let field = NSComboBox::initWithFrame(NSComboBox::alloc(mtm), cg_rect(Rect::new(0., 0., 400., 28.)));
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(title))));
    for name in names {
        // SAFETY: the combo box retains each NSString.
        unsafe { field.addItemWithObjectValue(&NSString::from_str(name)) };
    }
    field.setStringValue(&NSString::from_str(initial));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::InboxAdd)));
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

pub(super) fn discard(mtm: MainThreadMarker) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::InboxDiscardTitle)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::InboxResume))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::InboxDiscard))).setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub(super) fn show(mtm: MainThreadMarker, card: &Card, image: Option<&Image>) -> Action {
    const WIDTH: f64 = 540.;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&card.title));
    let active = card.caption.is_some();
    let help = if !active && !card.can_undo { Msg::InboxEmpty } else { Msg::InboxHelp };
    alert.setInformativeText(&NSString::from_str(tr(help)));
    let top = if active { 390. } else { 36. };
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, top + 24.)));
    let progress = image_controls::label(mtm, &form, Rect::new(4., top, WIDTH - 8., 22.), &card.progress);
    progress.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
    if let Some(caption) = &card.caption {
        if let Some(image) = image {
            let (w, h) = lumora_capture::image::pixel_size(image);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
            let picture = NSImageView::imageViewWithImage(&ns, mtm);
            picture.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            picture.setFrame(cg_rect(Rect::new(0., 106., WIDTH, 278.)));
            picture.setAccessibilityLabel(Some(&NSString::from_str(caption)));
            form.addSubview(&picture);
        } else {
            image_controls::label(mtm, &form, Rect::new(4., 230., WIDTH - 8., 24.), tr(Msg::InboxUnavailable));
        }
        image_controls::label(mtm, &form, Rect::new(4., 78., WIDTH - 8., 22.), caption);
    }

    let chosen = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    for (i, (action, key, label)) in SHORTCUTS.into_iter().enumerate() {
        if !active && (action != Action::Undo || !card.can_undo) {
            continue;
        }
        let pending = chosen.clone();
        let target = ActionTarget::new(mtm, move |_| {
            pending.set(Some(action));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        let title = format!("{}  ·  {}", key.to_ascii_uppercase(), tr(label));
        // SAFETY: targets retains all callbacks until the modal loop ends.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(&title),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        let x = if active { (i % 3) as f64 * 180. } else { 0. };
        let y = if i < 3 { 38. } else { 2. };
        button.setFrame(cg_rect(Rect::new(x, y, 178., 32.)));
        button.setEnabled(card.enabled(action));
        button.setKeyEquivalent(&NSString::from_str(key));
        button.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
        form.addSubview(&button);
        targets.push(target);
    }
    alert.setAccessoryView(Some(&form));
    let close = if card.can_save {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
        Msg::HistoryCancel
    } else {
        Msg::HistoryStatsClose
    };
    alert.addButtonWithTitle(&NSString::from_str(tr(close))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let result = alert.runModal();
    chosen.get().unwrap_or(if card.can_save && result == NSAlertFirstButtonReturn {
        Action::Save
    } else {
        Action::Close
    })
}
