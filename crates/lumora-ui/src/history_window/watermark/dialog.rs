use super::super::image_controls::{bitmap, field, label};
use super::*;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertThirdButtonReturn, NSFontAttributeName, NSForegroundColorAttributeName,
    NSStringDrawing,
};
use objc2_foundation::NSDictionary;

const WIDTH: f64 = 564.;

pub(super) fn edit(mtm: MainThreadMarker, draft: &mut Draft, help: &str) -> Option<()> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryWatermark)));
    alert.setInformativeText(&NSString::from_str(help));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::WatermarkPreview)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 260.)));
    let input = |x, y, width, key, value: &str| {
        label(mtm, &view, Rect::new(x, y + 30., width, 22.), tr(key));
        let item = field(mtm, &view, Rect::new(x, y, width, 26.), tr(key), value);
        item.setUsesSingleLineMode(true);
        item
    };
    let text = input(0., 206., WIDTH, Msg::WatermarkText, &draft.text);
    let opacity = input(0., 0., 178., Msg::WatermarkOpacity, &draft.opacity);
    let font = input(192., 0., 178., Msg::WatermarkFont, &draft.font);
    let margin = input(384., 0., 180., Msg::WatermarkMargin, &draft.margin);
    label(mtm, &view, Rect::new(0., 172., WIDTH, 22.), tr(Msg::WatermarkPosition));
    let mut buttons = Vec::new();
    // A shared target and selector group these nine radio buttons in AppKit.
    let target = ActionTarget::new(mtm, |_| {});
    for (i, key) in [
        Msg::WatermarkTL,
        Msg::WatermarkTC,
        Msg::WatermarkTR,
        Msg::WatermarkML,
        Msg::WatermarkMC,
        Msg::WatermarkMR,
        Msg::WatermarkBL,
        Msg::WatermarkBC,
        Msg::WatermarkBR,
    ]
    .into_iter()
    .enumerate()
    {
        // SAFETY: the target lives through the modal session.
        let b = unsafe {
            NSButton::radioButtonWithTitle_target_action(
                &NSString::from_str(tr(key)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        b.setFrame(cg_rect(Rect::new((i % 3) as f64 * 192., 140. - (i / 3) as f64 * 36., 180., 28.)));
        b.setState(if draft.position == i { NSControlStateValueOn } else { NSControlStateValueOff });
        view.addSubview(&b);
        buttons.push(b);
    }
    alert.setAccessoryView(Some(&view));
    alert.window().setInitialFirstResponder(Some(&text));
    if alert.runModal() != NSAlertFirstButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    draft.text = text.stringValue().to_string();
    draft.position = buttons.iter().position(|b| b.state() == NSControlStateValueOn)?;
    draft.opacity = opacity.stringValue().to_string();
    draft.font = font.stringValue().to_string();
    draft.margin = margin.stringValue().to_string();
    Some(())
}

pub(super) fn draw(text: &str, size: usize) -> Option<(usize, usize, Vec<u8>)> {
    let text = NSString::from_str(text);
    let font = NSFont::systemFontOfSize_weight(size as f64, weight::SEMIBOLD);
    let white = NSColor::whiteColor();
    let black = NSColor::blackColor();
    // SAFETY: both dictionaries pair standard NSString keys with NSFont and NSColor.
    let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let ink = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &[&*font, &*white]);
    let shadow = NSDictionary::<NSString, AnyObject>::from_slices(&keys, &[&*font, &*black]);
    let bounds = unsafe { text.sizeWithAttributes(Some(&ink)) };
    let offset = (size as f64 / 20.).ceil();
    let width = bounds.width.ceil() + 8. + offset;
    let height = bounds.height.ceil() + 8. + offset;
    if !(1. ..=8192.).contains(&width) || !(1. ..=512.).contains(&height) {
        return None;
    }
    let pixels = bitmap(width as usize, height as usize, || {
        // SAFETY: a flipped graphics context is active and both dictionaries are live.
        unsafe {
            let rect = Rect::new(3., 3., width - 4. - offset, height - 4. - offset);
            text.drawInRect_withAttributes(cg_rect(rect.offset(offset, offset)), Some(&shadow));
            text.drawInRect_withAttributes(cg_rect(rect), Some(&ink));
        }
    })?;
    Some((width as usize, height as usize, pixels))
}

pub(super) fn show(mtm: MainThreadMarker, title: &str, lines: &[String], preview: Option<&Preview>) -> Choice {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryWatermark)));
    alert.setInformativeText(&NSString::from_str(title));
    let sample = preview.and_then(Preview::sample);
    let list_height = (lines.len() as f64 * 26.).min(182.);
    let height = list_height + if sample.is_some() { 270. } else { 0. };
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, height)));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, list_height)));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., WIDTH - 20., lines.len() as f64 * 26.)));
    for (i, line) in lines.iter().enumerate() {
        label(mtm, &rows, Rect::new(0., i as f64 * 26., WIDTH - 20., 24.), line);
    }
    scroll.setDocumentView(Some(&rows));
    view.addSubview(&scroll);
    let mut ready = false;
    if let Some((w, h, pixels)) = sample {
        if let Ok(cg) = lumora_capture::image::from_bgra(w, h, pixels) {
            let image = NSImageView::initWithFrame(
                NSImageView::alloc(mtm),
                cg_rect(Rect::new(0., list_height + 8., WIDTH, 260.)),
            );
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), &cg, CGSize::new(w as f64, h as f64));
            image.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            image.setImage(Some(&ns));
            image.setAccessibilityLabel(Some(&NSString::from_str(title)));
            view.addSubview(&image);
            ready = true;
        } else {
            alert.setInformativeText(&NSString::from_str(tr(Msg::WatermarkRender)));
        }
    }
    alert.setAccessoryView(Some(&view));
    if preview.is_none() {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersDone)));
        alert.runModal();
        return Choice::Cancel;
    }
    let create = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::WatermarkCreate)));
    create.setEnabled(ready);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::WatermarkBack)));
    match alert.runModal() {
        r if r == NSAlertFirstButtonReturn && ready => Choice::Create,
        r if r == NSAlertThirdButtonReturn => Choice::Back,
        _ => Choice::Cancel,
    }
}
