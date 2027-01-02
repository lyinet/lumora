use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};

fn check(mtm: MainThreadMarker, text: &str, frame: Rect, enabled: bool) -> Retained<NSButton> {
    let title = NSString::from_str(text);
    // SAFETY: a standard checkbox with no target or selector.
    let button = unsafe { NSButton::checkboxWithTitle_target_action(&title, None, None, mtm) };
    button.setFrame(cg_rect(frame));
    button.setToolTip(Some(&title));
    button.setAccessibilityLabel(Some(&title));
    button.setState(if enabled { NSControlStateValueOn } else { NSControlStateValueOff });
    button
}

pub(super) fn edit(mtm: MainThreadMarker, draft: &mut Draft, help: &str) -> Option<()> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryMask)));
    alert.setInformativeText(&NSString::from_str(help));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 500., 164.)));
    let phone = check(mtm, tr(Msg::RedactPhone), Rect::new(0., 134., 166., 24.), draft.phone);
    let email = check(mtm, tr(Msg::RedactEmail), Rect::new(168., 134., 162., 24.), draft.email);
    let id = check(mtm, tr(Msg::RedactIdCard), Rect::new(332., 134., 168., 24.), draft.id);
    for button in [&phone, &email, &id] {
        form.addSubview(button);
    }
    let field = |y, key, value: &str| {
        let title = NSString::from_str(tr(key));
        let label = NSTextField::labelWithString(&title, mtm);
        label.setFrame(cg_rect(Rect::new(0., y + 30., 500., 22.)));
        let input = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
        input.setFrame(cg_rect(Rect::new(0., y, 500., 28.)));
        input.setAccessibilityLabel(Some(&title));
        form.addSubview(&label);
        form.addSubview(&input);
        input
    };
    let keywords = field(66., Msg::HistoryMaskKeywordInput, &draft.keywords);
    let regex = field(4., Msg::HistoryMaskRegexInput, &draft.pattern);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&keywords));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryMaskScan)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    draft.phone = phone.state() == NSControlStateValueOn;
    draft.email = email.state() == NSControlStateValueOn;
    draft.id = id.state() == NSControlStateValueOn;
    draft.keywords = keywords.stringValue().to_string();
    draft.pattern = regex.stringValue().to_string();
    Some(())
}

pub(super) fn show(mtm: MainThreadMarker, title: &str, help: &str, items: &[Row]) -> Result<Option<Vec<bool>>, Error> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(help));
    let height: f64 = items.iter().map(|r| 60. + r.thumbnail.as_ref().map_or(0., |t| t.1 as f64)).sum();
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 0., 520., height.min(380.))));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., 500., height)));
    scroll.setDocumentView(Some(&rows));
    let mut y = 0.;
    let mut checks = Vec::new();
    for item in items {
        let active = item.thumbnail.is_some();
        let button = check(mtm, &item.title, Rect::new(0., y, 490., 24.), active);
        button.setEnabled(active);
        rows.addSubview(&button);
        checks.push(button);
        let detail = NSString::from_str(&item.detail);
        let label = NSTextField::labelWithString(&detail, mtm);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        label.setToolTip(Some(&detail));
        label.setFrame(cg_rect(Rect::new(4., y + 25., 488., 20.)));
        rows.addSubview(&label);
        if let Some((w, h, pixels)) = &item.thumbnail {
            let image = lumora_capture::image::from_bgra(*w, *h, pixels).map_err(|_| Error::Recognition)?;
            let size = CGSize::new(*w as f64, *h as f64);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), &image, size);
            let thumb = NSImageView::imageViewWithImage(&ns, mtm);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setFrame(cg_rect(Rect::new(4., y + 47., 480., size.height)));
            rows.addSubview(&thumb);
            y += size.height;
        }
        y += 60.;
    }
    alert.setAccessoryView(Some(&scroll));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::RedactApply)));
    if alert.runModal() != NSAlertSecondButtonReturn {
        return Ok(None);
    }
    Ok(Some(checks.iter().map(|c| c.state() == NSControlStateValueOn).collect()))
}
