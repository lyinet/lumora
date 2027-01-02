use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

pub(super) fn show(mtm: MainThreadMarker, page: &Page<'_>, checks: &mut [bool], report: &Report) -> Navigate {
    const WIDTH: f64 = 590.;
    const ROW: f64 = 46.;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&page.title));
    alert.setInformativeText(&NSString::from_str(&page.summary));
    let navigation = page.previous || page.next;
    let height = 74. + ROW * page.rows.len() as f64 + if navigation { 36. } else { 0. };
    let form = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., WIDTH, height)));
    let chosen = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    let mut button = |title: &str, action: Navigate, frame: Rect, enabled: bool| {
        let result = chosen.clone();
        let callback = ActionTarget::new(mtm, move |_| {
            result.set(Some(action));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        // SAFETY: keep the targets alive until the modal session returns.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(&callback),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        button.setFrame(cg_rect(frame));
        button.setEnabled(enabled);
        form.addSubview(&button);
        targets.push(callback);
    };
    for (i, group) in Kind::ALL.into_iter().enumerate() {
        let frame = Rect::new((i % 2) as f64 * 295., (i / 2) as f64 * 34., 292., 32.);
        button(&page.groups[i], Navigate::Group(group), frame, report.count(group) > 0 && page.active != group);
    }
    if navigation {
        button(tr(Msg::LayersPrevious), Navigate::Previous, Rect::new(0., height - 34., 145., 32.), page.previous);
        button(tr(Msg::LayersNext), Navigate::Next, Rect::new(WIDTH - 145., height - 34., 145., 32.), page.next);
    }

    let mut boxes = Vec::new();
    for (i, issue) in page.rows.iter().enumerate() {
        let y = 74. + ROW * i as f64;
        let labels = lines(issue);
        // SAFETY: the modal reads untargeted checkboxes after user input.
        let check = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::new(), None, None, mtm) };
        check.setFrame(cg_rect(Rect::new(2., y + 9., 24., 24.)));
        check.setEnabled(issue.action().selectable());
        check.setState(if checks[i] { NSControlStateValueOn } else { NSControlStateValueOff });
        check.setAccessibilityLabel(Some(&NSString::from_str(&labels.join(" · "))));
        form.addSubview(&check);
        boxes.push(check);
        for (n, label) in labels.iter().enumerate() {
            let frame = Rect::new(32., y + n as f64 * 20., WIDTH - 34., 20.);
            let field = image_controls::label(mtm, &form, frame, label);
            if n == 0 {
                field.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
            }
        }
    }
    alert.setAccessoryView(Some(&form));
    let can_review = !page.rows.is_empty();
    if can_review {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::AuditReview)));
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let result = alert.runModal();
    for (check, value) in boxes.iter().zip(checks) {
        *value = check.state() == NSControlStateValueOn;
    }
    chosen.get().unwrap_or(if can_review && result == NSAlertFirstButtonReturn {
        Navigate::Review
    } else {
        Navigate::Close
    })
}

pub(super) fn step(mtm: MainThreadMarker, title: &str, detail: &str, tag: Option<&str>) -> Decision {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(detail));
    let input = tag.map(|value| {
        let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 420., 52.)));
        image_controls::label(mtm, &form, Rect::new(0., 30., 420., 20.), tr(Msg::HistoryTagName));
        let field = image_controls::field(mtm, &form, Rect::new(0., 0., 420., 26.), tr(Msg::HistoryTagName), value);
        alert.setAccessoryView(Some(&form));
        alert.window().setInitialFirstResponder(Some(&field));
        field
    });
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::AuditStop))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::InboxSkip)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::AuditRun))).setKeyEquivalent(&NSString::new());
    match alert.runModal() {
        result if result == NSAlertSecondButtonReturn => Decision::Skip,
        result if result == NSAlertThirdButtonReturn => {
            Decision::Apply(input.map(|field| field.stringValue().to_string()).unwrap_or_default())
        }
        _ => Decision::Stop,
    }
}

pub(super) fn undo(mtm: MainThreadMarker, summary: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::AuditUndo)));
    alert.setInformativeText(&NSString::from_str(summary));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel))).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::AuditRestore))).setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}
