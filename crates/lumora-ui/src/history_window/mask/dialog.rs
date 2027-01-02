use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

mod canvas;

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
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 500., 192.)));
    let phone = check(mtm, tr(Msg::RedactPhone), Rect::new(0., 162., 245., 24.), draft.phone);
    let email = check(mtm, tr(Msg::RedactEmail), Rect::new(250., 162., 245., 24.), draft.email);
    let id = check(mtm, tr(Msg::RedactIdCard), Rect::new(0., 134., 245., 24.), draft.id);
    let bank = check(mtm, tr(Msg::RedactBankCard), Rect::new(250., 134., 245., 24.), draft.bank_card);
    for button in [&phone, &email, &id, &bank] {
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
    if alert.runModal() != NSAlertFirstButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    draft.phone = phone.state() == NSControlStateValueOn;
    draft.email = email.state() == NSControlStateValueOn;
    draft.id = id.state() == NSControlStateValueOn;
    draft.bank_card = bank.state() == NSControlStateValueOn;
    draft.keywords = keywords.stringValue().to_string();
    draft.pattern = regex.stringValue().to_string();
    Some(())
}

pub(super) fn show(
    mtm: MainThreadMarker,
    title: &str,
    help: &str,
    items: &[Row],
    selection: &mut Confirmation,
    edits: &mut [Edit],
) -> Result<Option<bool>, Error> {
    use super::super::image_controls::{field, label};
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(help));
    let height: f64 = items.iter().map(|r| 116. + r.thumbnail.1 as f64 + r.labels.len() as f64 * 24.).sum();
    let visible = height.min(365.);
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 520., visible + 34.)));
    let archive = check(mtm, tr(Msg::HistoryMaskArchive), Rect::new(0., 0., 510., 26.), selection.archive);
    form.addSubview(&archive);
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 34., 520., visible)));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., 500., height)));
    scroll.setDocumentView(Some(&rows));
    form.addSubview(&scroll);
    let mut y = 0.;
    let mut controls = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let button = check(mtm, &item.title, Rect::new(0., y, 490., 24.), selection.checked[i]);
        rows.addSubview(&button);
        label(mtm, &rows, Rect::new(4., y + 25., 488., 20.), &item.detail);
        y += 47.;
        let (w, h, pixels) = &item.thumbnail;
        let image = lumora_capture::image::from_bgra(*w, *h, pixels).map_err(|_| Error::Recognition)?;
        let size = CGSize::new(*w as f64, *h as f64);
        let ns = NSImage::initWithCGImage_size(NSImage::alloc(), &image, size);
        let thumb = NSImageView::imageViewWithImage(&ns, mtm);
        thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        let frame = cg_rect(Rect::new(4., y, size.width, size.height));
        thumb.setFrame(frame);
        rows.addSubview(&thumb);
        y += size.height + 3.;
        let mut hits = Vec::new();
        for (text, &enabled) in item.labels.iter().zip(&edits[i].enabled) {
            let hit = check(mtm, text, Rect::new(12., y, 480., 24.), enabled);
            rows.addSubview(&hit);
            hits.push(hit);
            y += 24.;
        }
        let hint = tr(Msg::HistoryMaskManual);
        label(mtm, &rows, Rect::new(4., y, 490., 21.), hint);
        let input = field(mtm, &rows, Rect::new(4., y + 23., 480., 26.), hint, &edits[i].manual);
        input.setUsesSingleLineMode(true);
        input.setPlaceholderString(Some(&NSString::from_str("10,20,80,30; 150,40,60,20")));
        let canvas = canvas::Canvas::new(mtm, frame, item.size, &input);
        rows.addSubview(&canvas);
        controls.push((button, hits, input, canvas));
        y += 66.;
    }
    alert.setAccessoryView(Some(&form));
    for key in [Msg::HistoryCancel, Msg::HistoryMaskRefresh, Msg::RedactApply] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key)));
    }
    let answer = alert.runModal();
    if (answer != NSAlertSecondButtonReturn && answer != NSAlertThirdButtonReturn)
        || !alert.window().makeFirstResponder(None)
    {
        return Ok(None);
    }
    selection.archive = archive.state() == NSControlStateValueOn;
    let mut apply = answer == NSAlertThirdButtonReturn;
    for (i, (button, hits, input, canvas)) in controls.iter().enumerate() {
        apply &= !canvas.has_pending();
        selection.checked[i] = button.state() == NSControlStateValueOn;
        edits[i].enabled = hits.iter().map(|b| b.state() == NSControlStateValueOn).collect();
        edits[i].manual = input.stringValue().to_string();
    }
    Ok(Some(apply))
}
