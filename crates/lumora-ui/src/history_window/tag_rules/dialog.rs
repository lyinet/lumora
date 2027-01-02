use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

fn panel(mtm: MainThreadMarker, title: &str, help: &str, buttons: &[Msg]) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(help));
    for key in buttons {
        alert.addButtonWithTitle(&NSString::from_str(tr(*key)));
    }
    alert
}

pub(super) fn choose(mtm: MainThreadMarker, rules: &Rules, selected: usize) -> Command {
    let entries = rules.entries();
    let help = trf(Msg::TagRulesHelp, &[&entries.len(), &MAX_RULES]);
    let mut buttons = vec![Msg::LayersDone, Msg::TagRulesEdit];
    if !entries.is_empty() {
        buttons.push(Msg::TagRulesPreview);
    }
    let alert = panel(mtm, tr(Msg::TagRulesMenu), &help, &buttons);
    let menu =
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), cg_rect(Rect::new(0., 0., 520., 28.)), false);
    menu.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::TagRulesMenu))));
    for (i, rule) in entries.iter().enumerate() {
        menu.addItemWithTitle(&NSString::from_str(&format!("{}. {}", i + 1, description(rule))));
    }
    if entries.len() < MAX_RULES {
        menu.addItemWithTitle(&NSString::from_str(tr(Msg::OcrRulesAdd)));
    }
    menu.selectItemAtIndex(selected as isize);
    alert.setAccessoryView(Some(&menu));
    alert.window().setInitialFirstResponder(Some(&menu));
    match alert.runModal() {
        response if response == NSAlertSecondButtonReturn && menu.indexOfSelectedItem() >= 0 => {
            Command::Edit(menu.indexOfSelectedItem() as usize)
        }
        response if response == NSAlertThirdButtonReturn => Command::Preview,
        _ => Command::Close,
    }
}

pub(super) fn edit(mtm: MainThreadMarker, draft: &Rule, existing: bool, error: Option<Msg>) -> Edit {
    let mut help = trf(Msg::TagRulesFields, &[&MAX_TEXT, &MAX_TAG]);
    if let Some(reason) = error {
        help = format!("{}\n{help}", tr(reason));
    }
    let mut buttons = vec![Msg::Save, Msg::HistoryCancel];
    if existing {
        buttons.push(Msg::Delete);
    }
    let alert = panel(mtm, tr(Msg::TagRulesEdit), &help, &buttons);
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 456., 228.)));
    let input = |key, value: &str, y| {
        image_controls::label(mtm, &form, Rect::new(0., y + 28., 456., 20.), tr(key));
        image_controls::field(mtm, &form, Rect::new(0., y, 456., 26.), tr(key), value)
    };
    let ocr = input(Msg::TagRulesOcr, &draft.ocr, 174.);
    let title = input(Msg::TagRulesTitle, &draft.title, 116.);
    image_controls::label(mtm, &form, Rect::new(0., 86., 456., 20.), tr(Msg::HistoryTagStatusLabel));
    let status = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(0., 58., 456., 26.)),
        false,
    );
    status.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryTagStatusLabel))));
    for (i, value) in HistoryTagStatus::ALL.into_iter().enumerate() {
        status.addItemWithTitle(&NSString::from_str(tr(status_label(value))));
        if value == draft.status {
            status.selectItemAtIndex(i as isize);
        }
    }
    form.addSubview(&status);
    let tag = input(Msg::TagRulesTarget, &draft.tag, 0.);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&ocr));
    match alert.runModal() {
        response if response == NSAlertFirstButtonReturn => {
            let Some(&status) = HistoryTagStatus::ALL.get(status.indexOfSelectedItem() as usize) else {
                return Edit::Cancel;
            };
            Edit::Save(Rule {
                ocr: ocr.stringValue().to_string(),
                title: title.stringValue().to_string(),
                status,
                tag: tag.stringValue().to_string(),
            })
        }
        response if response == NSAlertThirdButtonReturn && existing => Edit::Delete,
        _ => Edit::Cancel,
    }
}

pub(super) fn delete(mtm: MainThreadMarker, rule: &Rule) -> bool {
    panel(mtm, tr(Msg::TagRulesDelete), &description(rule), &[Msg::HistoryCancel, Msg::Delete]).runModal()
        == NSAlertSecondButtonReturn
}

pub fn review(mtm: MainThreadMarker, plan: &mut Plan, start: usize, images: &[Option<CFRetained<CGImage>>]) -> Choice {
    const ROW: f64 = 100.;
    let total = plan.rows().len();
    let end = start + images.len();
    let title = trf(Msg::TagRulesRange, &[&(start + 1), &end, &total]);
    let mut buttons = vec![Msg::HistoryCancel, if end < total { Msg::LayersNext } else { Msg::TagRulesApply }];
    if start > 0 {
        buttons.push(Msg::LayersPrevious);
    }
    let alert = panel(mtm, &title, tr(Msg::TagRulesProtection), &buttons);
    let height = images.len() as f64 * ROW;
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 0., 590., height.min(3. * ROW))));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., 570., height)));
    scroll.setDocumentView(Some(&rows));
    let mut checks = Vec::new();
    for (i, image) in images.iter().enumerate() {
        let row = &plan.rows()[start + i];
        let y = i as f64 * ROW;
        let text = lines(start + i, row);
        // SAFETY: untargeted checkboxes are read only after the modal closes.
        let check = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::new(), None, None, mtm) };
        check.setState(if row.included() { NSControlStateValueOn } else { NSControlStateValueOff });
        check.setEnabled(row.selectable());
        check.setFrame(cg_rect(Rect::new(0., y + 36., 24., 24.)));
        check.setAccessibilityLabel(Some(&NSString::from_str(&text.join(" · "))));
        rows.addSubview(&check);
        checks.push(check);
        if let Some(image) = image {
            let (w, h) = lumora_capture::image::pixel_size(image);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
            let thumb = NSImageView::imageViewWithImage(&ns, mtm);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setFrame(cg_rect(Rect::new(28., y + 4., 122., ROW - 8.)));
            thumb.setAccessibilityLabel(Some(&NSString::from_str(&text[0])));
            rows.addSubview(&thumb);
        }
        for (line, value) in text.iter().enumerate() {
            image_controls::label(mtm, &rows, Rect::new(160., y + 12. + line as f64 * 25., 406., 22.), value);
        }
    }
    alert.setAccessoryView(Some(&scroll));
    let response = alert.runModal();
    for (i, check) in checks.iter().enumerate() {
        plan.set_included(start + i, check.state() == NSControlStateValueOn);
    }
    match response {
        response if response == NSAlertSecondButtonReturn && end < total => Choice::Next,
        response if response == NSAlertSecondButtonReturn => Choice::Confirm,
        response if response == NSAlertThirdButtonReturn && start > 0 => Choice::Previous,
        _ => Choice::Cancel,
    }
}

pub fn confirm(mtm: MainThreadMarker, batch: &Batch) -> bool {
    let (help, rows) = summary(batch);
    let action = if batch.undoing() { Msg::TagRulesRemove } else { Msg::TagRulesApply };
    let alert = panel(mtm, tr(action), &help, &[Msg::HistoryCancel, action]);
    super::super::duplicates::list(mtm, &alert, &rows);
    alert.runModal() == NSAlertSecondButtonReturn
}
