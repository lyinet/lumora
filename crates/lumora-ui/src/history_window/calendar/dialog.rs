use super::*;
use objc2_app_kit::NSAlert;

const COLUMN: f64 = 72.0;
const ROW: f64 = 46.0;
const WIDTH: f64 = COLUMN * 7.0;

pub(super) fn message(mtm: MainThreadMarker, key: Msg) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryCalendarTitle)));
    alert.setInformativeText(&NSString::from_str(tr(key)));
    alert.runModal();
}

pub(super) fn show(state: &Rc<State>, page: &Page, changed: bool) -> Option<Choice> {
    let mtm = state.mtm;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryCalendarTitle)));
    let help = if changed { Msg::HistoryCalendarChanged } else { Msg::HistoryCalendarHelp };
    alert.setInformativeText(&NSString::from_str(tr(help)));
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, 368.0)));
    let pending = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    let mut button = |title: &str, label: &str, choice, enabled, frame| {
        let pending = pending.clone();
        let target = ActionTarget::new(mtm, move |_| {
            pending.set(Some(choice));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        // SAFETY: targets are retained until the modal session returns.
        let b = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(title),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        b.setFrame(cg_rect(frame));
        b.setEnabled(enabled);
        b.setAccessibilityLabel(Some(&NSString::from_str(label)));
        b.setToolTip(Some(&NSString::from_str(label)));
        view.addSubview(&b);
        targets.push(target);
        b
    };
    let label = |text: &str, frame, size| {
        let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
        field.setFrame(cg_rect(frame));
        field.setAlignment(NSTextAlignment::Center);
        field.setFont(Some(&NSFont::systemFontOfSize_weight(size, weight::MEDIUM)));
        view.addSubview(&field);
        field
    };

    for (x, key, choice, enabled) in [
        (0.0, Msg::HistoryCalendarPrevious, Choice::Previous, page.month.previous().is_some()),
        (WIDTH - 148.0, Msg::HistoryCalendarNext, Choice::Next, page.month.next().is_some()),
    ] {
        button(tr(key), tr(key), choice, enabled, Rect::new(x, 336.0, 148.0, 30.0));
    }
    label(&page.month.days()[0].date.month_label(), Rect::new(148.0, 339.0, WIDTH - 296.0, 24.0), 17.0);
    for (i, weekday) in tr(Msg::HistoryCalendarWeekdays).split_whitespace().enumerate() {
        label(weekday, Rect::new(i as f64 * COLUMN, 310.0, COLUMN, 20.0), typography::CAPTION);
    }
    let accent = NSColor::controlAccentColor();
    for (i, day) in page.month.days().iter().enumerate() {
        let slot = page.month.leading() + i;
        let x = (slot % 7) as f64 * COLUMN;
        let y = 32.0 + (5 - slot / 7) as f64 * ROW;
        let frame = Rect::new(x + 2.0, y + 2.0, COLUMN - 4.0, ROW - 4.0);
        let tile = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(frame));
        tile.setWantsLayer(true);
        if let Some(layer) = tile.layer() {
            layer.setCornerRadius(6.0);
            let color = if day.count == 0 {
                NSColor::quaternaryLabelColor().colorWithAlphaComponent(0.055)
            } else {
                accent.colorWithAlphaComponent(0.07 + f64::from(day.heat()) * 0.075)
            };
            layer.setBackgroundColor(Some(&color.CGColor()));
            if page.filters.time_range == HistoryTimeRange::Day(day.date) {
                layer.setBorderWidth(2.0);
                layer.setBorderColor(Some(&accent.CGColor()));
            }
        }
        view.addSubview(&tile);
        let number = label(&(i + 1).to_string(), Rect::new(x, y + 22.0, COLUMN, 18.0), typography::BODY);
        number.setAccessibilityElement(false);
        let count = if day.available() { day.count.to_string() } else { "—".to_owned() };
        let matches = label(&count, Rect::new(x, y + 5.0, COLUMN, 16.0), typography::CAPTION);
        matches.setAccessibilityElement(false);
        if day.count == 0 {
            matches.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        // One full-cell hit target, with the date and exact count spoken together.
        let b = button("", &page.day_label(i), Choice::Day(i), day.available(), frame);
        b.setBordered(false);
    }
    label(&page.summary(), Rect::new(0.0, 5.0, WIDTH - 128.0, 18.0), typography::CAPTION);
    let current = tr(Msg::HistoryCalendarCurrent);
    button(current, current, Choice::Current, true, Rect::new(WIDTH - 128.0, 0.0, 128.0, 30.0));
    alert.setAccessoryView(Some(&view));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.runModal();
    pending.get()
}
