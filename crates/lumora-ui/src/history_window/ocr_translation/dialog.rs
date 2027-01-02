//! Native controls for the offline comparison and its bilingual glossary.
use super::*;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSTextView};

const WIDTH: f64 = 616.0;
const COLUMN: f64 = 228.0;
const LEFT: f64 = 46.0;
const RIGHT: f64 = LEFT + COLUMN + 10.0;
const VIEWPORT: f64 = 248.0;

fn label(mtm: MainThreadMarker, text: &str, frame: Rect) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFrame(cg_rect(frame));
    label
}

fn column(mtm: MainThreadMarker, value: &str) -> (Retained<NSTextField>, f64) {
    let field = NSTextField::wrappingLabelWithString(&NSString::from_str(value), mtm);
    field.setLineBreakMode(NSLineBreakMode::ByCharWrapping);
    let bounds = cg_rect(Rect::new(0.0, 0.0, COLUMN, 2_000_000.0));
    let height = field.cell().map_or(20.0, |cell| cell.cellSizeForBounds(bounds).height.ceil());
    (field, height.max(20.0))
}

pub(super) fn show(mtm: MainThreadMarker, panel: &Panel, title: &str, summary: &str) -> Action {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(summary));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, VIEWPORT + 96.0)));
    let pending = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    let mut button = |parent: &NSView, frame: Rect, key, action, enabled| {
        let choice = pending.clone();
        let target = ActionTarget::new(mtm, move |_| {
            choice.set(Some(action));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        // SAFETY: targets live until the modal session returns.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(key)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        button.setFrame(cg_rect(frame));
        button.setEnabled(enabled);
        if let Action::Line(i) = action {
            let help = NSString::from_str(&trf(Msg::HistoryTranslateCopyRow, &[&(i + 1)]));
            button.setAccessibilityLabel(Some(&help));
            button.setToolTip(Some(&help));
        }
        parent.addSubview(&button);
        targets.push(target);
    };

    let rows = panel.translation.rows();
    let end = panel.end();
    let page = trf(Msg::HistoryTranslatePage, &[&(panel.first + 1), &end, &rows.len()]);
    form.addSubview(&label(mtm, &page, Rect::new(0.0, VIEWPORT + 66.0, 248.0, 22.0)));
    button(&form, Rect::new(260.0, VIEWPORT + 62.0, 184.0, 30.0), Msg::HistoryTranslateSwitch, Action::Switch, true);
    button(
        &form,
        Rect::new(450.0, VIEWPORT + 62.0, 162.0, 30.0),
        Msg::HistoryTranslateGlossary,
        Action::Glossary,
        true,
    );
    for (x, key) in [(LEFT, Msg::HistoryTranslateOriginal), (RIGHT, Msg::HistoryTranslateResult)] {
        let header = label(mtm, tr(key), Rect::new(x, VIEWPORT + 35.0, COLUMN, 22.0));
        header.setTextColor(Some(&NSColor::secondaryLabelColor()));
        form.addSubview(&header);
    }
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 34.0, WIDTH, VIEWPORT)));
    scroll.setHasVerticalScroller(true);
    let grid = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, VIEWPORT)));
    let mut y = 0.0;
    let mut focus = None;
    for (index, row) in rows.iter().enumerate().take(end).skip(panel.first) {
        let (source, left) = column(mtm, &row.original);
        let (translated, right) = column(mtm, &row.translated);
        // A wrapped cell grows the entire row. Both columns share its
        // origin and the same scrollbar, even when one side is empty.
        let height = left.max(right);
        source.setFrame(cg_rect(Rect::new(LEFT, y + 5.0, COLUMN, height)));
        translated.setFrame(cg_rect(Rect::new(RIGHT, y + 5.0, COLUMN, height)));
        grid.addSubview(&source);
        grid.addSubview(&translated);
        let number = label(mtm, &(index + 1).to_string(), Rect::new(0.0, y + 5.0, LEFT, 22.0));
        number.setTextColor(Some(&NSColor::secondaryLabelColor()));
        grid.addSubview(&number);
        let frame = Rect::new(RIGHT + COLUMN + 4.0, y, 78.0, 30.0);
        if panel.copied == Some(index) {
            focus = Some(cg_rect(frame));
        }
        button(
            &grid,
            frame,
            Msg::HistoryTranslateCopy,
            Action::Line(index),
            panel.translation.copy_line(index).is_some(),
        );
        y += height + 12.0;
    }
    grid.setFrame(cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, y.max(VIEWPORT))));
    scroll.setDocumentView(Some(&grid));
    form.addSubview(&scroll);
    button(&form, Rect::new(0.0, 0.0, 120.0, 30.0), Msg::HistoryTranslatePrevious, Action::Previous, panel.first > 0);
    button(&form, Rect::new(124.0, 0.0, 120.0, 30.0), Msg::HistoryTranslateNext, Action::Next, end < rows.len());
    alert.setAccessoryView(Some(&form));
    if let Some(rect) = focus {
        grid.scrollRectToVisible(rect);
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryTranslateClose)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryTranslateAll)));
    let result = alert.runModal();
    pending.get().unwrap_or(if result == NSAlertSecondButtonReturn { Action::All } else { Action::Close })
}

pub(super) fn edit(mtm: MainThreadMarker, draft: &str, details: &str, button: Msg) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryTranslateEdit)));
    alert.setInformativeText(&NSString::from_str(details));
    let frame = cg_rect(Rect::new(0.0, 0.0, 510.0, 215.0));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    text.setRichText(false);
    text.setEditable(true);
    text.setSelectable(true);
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    // SAFETY: only the text view's own container is changed on the main thread.
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    text.setString(&NSString::from_str(draft));
    scroll.setDocumentView(Some(&text));
    alert.setAccessoryView(Some(&scroll));
    alert.window().setInitialFirstResponder(Some(&text));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(button)));
    if alert.runModal() != NSAlertSecondButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    Some(text.string().to_string())
}
