use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

const WIDTH: f64 = 500.0;

fn label(mtm: MainThreadMarker, view: &NSView, frame: Rect, text: &str) -> Retained<NSTextField> {
    let text = NSString::from_str(text);
    let field = NSTextField::labelWithString(&text, mtm);
    field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
    field.setToolTip(Some(&text));
    field.setFrame(cg_rect(frame));
    view.addSubview(&field);
    field
}

fn field(mtm: MainThreadMarker, view: &NSView, frame: Rect, title: &str, value: &str) -> Retained<NSTextField> {
    let input = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
    input.setFrame(cg_rect(frame));
    input.setAccessibilityLabel(Some(&NSString::from_str(title)));
    view.addSubview(&input);
    input
}

fn panel(mtm: MainThreadMarker, count: usize, row: f64, bottom: f64) -> (Retained<NSView>, Retained<FlippedView>) {
    let height = count as f64 * row;
    let viewport = height.min(225.0);
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, viewport + bottom)));
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, bottom, WIDTH, viewport)));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, height)));
    scroll.setDocumentView(Some(&rows));
    view.addSubview(&scroll);
    (view, rows)
}

pub(super) fn arrange(mtm: MainThreadMarker, names: &[String], setup: &mut Setup, help: &str) -> Option<Action> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryLongImage)));
    alert.setInformativeText(&NSString::from_str(help));
    let (view, rows) = panel(mtm, names.len(), 25.0, 94.0);
    let popup = |key, x, width| {
        label(mtm, &view, Rect::new(x, 66.0, width, 20.0), tr(key));
        let menu = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(x, 38.0, width, 28.0)),
            false,
        );
        menu.setAccessibilityLabel(Some(&NSString::from_str(tr(key))));
        view.addSubview(&menu);
        menu
    };
    let source = popup(Msg::HistoryLongSource, 0.0, 354.0);
    let position = popup(Msg::HistoryLongPosition, 366.0, 134.0);
    for (i, name) in names.iter().enumerate() {
        label(mtm, &rows, Rect::new(0.0, i as f64 * 25.0, WIDTH - 20.0, 22.0), name);
        source.addItemWithTitle(&NSString::from_str(name));
        position.addItemWithTitle(&NSString::from_str(&(i + 1).to_string()));
    }
    source.selectItemAtIndex(0);
    position.selectItemAtIndex(0);
    label(mtm, &view, Rect::new(0.0, 6.0, 92.0, 22.0), tr(Msg::HistoryLongGap));
    label(mtm, &view, Rect::new(240.0, 6.0, 114.0, 22.0), tr(Msg::HistoryLongColor));
    let gap = field(mtm, &view, Rect::new(96.0, 2.0, 100.0, 28.0), tr(Msg::HistoryLongGap), &setup.gap);
    let color = field(mtm, &view, Rect::new(366.0, 2.0, 134.0, 28.0), tr(Msg::HistoryLongColor), &setup.color);
    alert.setAccessoryView(Some(&view));
    alert.window().setInitialFirstResponder(Some(&source));
    for key in [Msg::HistoryLongReview, Msg::HistoryCancel, Msg::HistoryLongMove] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key)));
    }
    let answer = alert.runModal();
    setup.gap = gap.stringValue().to_string();
    setup.color = color.stringValue().to_string();
    if answer == NSAlertFirstButtonReturn {
        Some(Action::Review)
    } else if answer == NSAlertThirdButtonReturn {
        Some(Action::Move(source.indexOfSelectedItem() as usize, position.indexOfSelectedItem() as usize))
    } else {
        None
    }
}

pub(super) fn crop(mtm: MainThreadMarker, items: &[Row], draft: &mut [String], help: &str) -> Option<()> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryLongReview)));
    alert.setInformativeText(&NSString::from_str(help));
    let (view, rows) = panel(mtm, items.len(), 56.0, 0.0);
    let mut fields = Vec::new();
    for (i, row) in items.iter().enumerate() {
        let y = 56.0 * i as f64;
        let name = label(mtm, &rows, Rect::new(0.0, y, WIDTH - 24.0, 20.0), &row.name);
        name.setToolTip(Some(&NSString::from_str(&row.path)));
        if i == 0 {
            continue;
        }
        label(mtm, &rows, Rect::new(0.0, y + 24.0, 224.0, 22.0), &row.suggestion);
        let title = tr(Msg::HistoryLongTrim);
        label(mtm, &rows, Rect::new(232.0, y + 24.0, 130.0, 22.0), title);
        let hint = format!("{} · {title}", row.name);
        fields.push(field(mtm, &rows, Rect::new(366.0, y + 20.0, 110.0, 28.0), &hint, &draft[i]));
    }
    alert.setAccessoryView(Some(&view));
    alert.window().setInitialFirstResponder(Some(&fields[0]));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryLongExport)));
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    for (value, input) in draft[1..].iter_mut().zip(fields) {
        *value = input.stringValue().to_string();
    }
    Some(())
}
