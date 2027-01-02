use super::*;
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn, NSBackgroundColorAttributeName, NSFontAttributeName,
    NSForegroundColorAttributeName, NSTextView,
};
use objc2_foundation::{NSMutableAttributedString, NSRange};

const WIDTH: f64 = 656.;

fn set_label(label: &NSTextField, value: &str) {
    let text = NSString::from_str(value);
    label.setStringValue(&text);
    label.setToolTip(Some(&text));
    label.setAccessibilityLabel(Some(&text));
}

fn set_diff(view: &NSTextView, page: &Page) {
    let text = NSString::from_str(&page.body);
    let styled = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &text);
    let all = NSRange::new(0, page.body.encode_utf16().count());
    let font = NSFont::systemFontOfSize(typography::BODY);
    let removed = NSColor::systemRedColor().colorWithAlphaComponent(0.22);
    let added = NSColor::systemGreenColor().colorWithAlphaComponent(0.22);
    // SAFETY: only standard AppKit keys and their expected attribute types
    // are used. Every range was measured on this exact text in UTF-16.
    unsafe {
        styled.addAttribute_value_range(NSFontAttributeName, &font, all);
        styled.addAttribute_value_range(NSForegroundColorAttributeName, &NSColor::labelColor(), all);
        for span in &page.highlights {
            let color = if span.change == Change::Added { &added } else { &removed };
            styled.addAttribute_value_range(
                NSBackgroundColorAttributeName,
                color,
                NSRange::new(span.start, span.length),
            );
        }
    }
    // SAFETY: this view owns its text system for the duration of the update.
    if let Some(storage) = unsafe { view.textStorage() } {
        storage.setAttributedString(&styled);
    } else {
        view.setString(&text);
    }
    let start = page.highlights.first().map_or(0, |span| span.start);
    view.scrollRangeToVisible(NSRange::new(start, 0));
}

fn menu(mtm: MainThreadMarker, form: &NSView, key: Msg, frame: Rect) -> Retained<NSPopUpButton> {
    let menu = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), cg_rect(frame), false);
    menu.setAccessibilityLabel(Some(&NSString::from_str(tr(key))));
    form.addSubview(&menu);
    menu
}

fn step(mtm: MainThreadMarker, form: &NSView, key: Msg, x: f64) -> Retained<NSButton> {
    // SAFETY: the modal session installs and retains the target below.
    let button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(tr(key)), None, None, mtm) };
    button.setFrame(cg_rect(Rect::new(x, 2., 148., 30.)));
    form.addSubview(&button);
    button
}

/// Keep a single scrollable, selectable diff live while changing pairs.
/// Only the two explicit Open buttons can hand a capture back to the app.
pub fn show(mtm: MainThreadMarker, series: Timeline) -> Option<HistoryItem> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::TimelineTitle)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::TimelineHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 384.)));
    let group = menu(mtm, &form, Msg::TimelineScope, Rect::new(0., 350., 168., 28.));
    let pairs = menu(mtm, &form, Msg::TimelinePairs, Rect::new(174., 350., WIDTH - 174., 28.));
    let mut scopes = Vec::new();
    for (scope, key) in [(Scope::Window, Msg::TimelineWindow), (Scope::Application, Msg::TimelineApp)] {
        if series.supports(scope) {
            group.addItemWithTitle(&NSString::from_str(tr(key)));
            scopes.push(scope);
        }
    }
    group.setEnabled(scopes.len() > 1);
    let earlier = image_controls::label(mtm, &form, Rect::new(0., 321., WIDTH, 21.), "");
    let later = image_controls::label(mtm, &form, Rect::new(0., 298., WIDTH, 21.), "");
    let summary = image_controls::label(mtm, &form, Rect::new(0., 271., WIDTH, 22.), "");
    summary.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
    let frame = cg_rect(Rect::new(0., 40., WIDTH, 226.));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 226.)));
    text.setEditable(false);
    text.setSelectable(true);
    text.setRichText(true);
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    // SAFETY: this is the text container belonging to this modal view.
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&text));
    form.addSubview(&scroll);
    let previous = step(mtm, &form, Msg::TimelinePrevious, 0.);
    let next = step(mtm, &form, Msg::TimelineNext, WIDTH - 148.);
    let counter = image_controls::label(mtm, &form, Rect::new(154., 5., WIDTH - 308., 22.), "");
    counter.setAlignment(NSTextAlignment::Center);
    alert.setAccessoryView(Some(&form));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose)));
    let open_first = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TimelineOpenEarlier)));
    let open_second = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TimelineOpenLater)));
    let formatter = NSDateFormatter::new();
    formatter.setDateStyle(NSDateFormatterStyle::MediumStyle);
    formatter.setTimeStyle(NSDateFormatterStyle::MediumStyle);
    let series = Rc::new(RefCell::new(series));
    let refresh = {
        let series = series.clone();
        let pairs = pairs.clone();
        let previous = previous.clone();
        let next = next.clone();
        Rc::new(move |action: Option<Navigation>| {
            let mut series = series.borrow_mut();
            if let Some(action) = action {
                navigate(&mut series, action);
            }
            let date = |t| formatter.stringFromDate(&NSDate::dateWithTimeIntervalSince1970(t as f64)).to_string();
            let count = series.pair_count();
            let position = series.position();
            if matches!(action, None | Some(Navigation::Group(_))) {
                pairs.removeAllItems();
                for label in pair_labels(&series, &date) {
                    pairs.addItemWithTitle(&NSString::from_str(&label));
                }
                pairs.setEnabled(count > 1);
            }
            pairs.selectItemAtIndex(position as isize);
            let page = page(&series, &date);
            set_label(&earlier, &page.earlier);
            set_label(&later, page.later.as_deref().unwrap_or_default());
            set_label(&summary, &page.summary);
            let number = if count == 0 { String::new() } else { trf(Msg::TimelinePair, &[&(position + 1), &count]) };
            set_label(&counter, &number);
            text.setAccessibilityLabel(Some(&NSString::from_str(&page.summary)));
            set_diff(&text, &page);
            previous.setEnabled(position != 0);
            next.setEnabled(position + 1 < count);
            open_first.setTitle(&NSString::from_str(tr(if count == 0 {
                Msg::HistoryReopen
            } else {
                Msg::TimelineOpenEarlier
            })));
            open_second.setEnabled(count != 0);
        })
    };
    refresh(None);
    let mut targets = Vec::new();
    for (button, action) in [(previous, Navigation::Previous), (next, Navigation::Next)] {
        let update = refresh.clone();
        let target = ActionTarget::new(mtm, move |_| update(Some(action)));
        // SAFETY: targets stays alive until runModal returns.
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(ActionTarget::action()));
        }
        targets.push(target);
    }
    let update = refresh.clone();
    let chooser = pairs.clone();
    let pair_target = ActionTarget::new(mtm, move |_| {
        update(Some(Navigation::Pair(chooser.indexOfSelectedItem() as usize)));
    });
    let chooser = group.clone();
    let scope_target = ActionTarget::new(mtm, move |_| {
        if let Some(&scope) = scopes.get(chooser.indexOfSelectedItem() as usize) {
            refresh(Some(Navigation::Group(scope)));
        }
    });
    // SAFETY: both targets live through the entire modal session.
    unsafe {
        group.setTarget(Some(&scope_target));
        group.setAction(Some(ActionTarget::action()));
        pairs.setTarget(Some(&pair_target));
        pairs.setAction(Some(ActionTarget::action()));
    }
    let response = alert.runModal();
    if response == NSAlertSecondButtonReturn {
        target(&series.borrow(), false)
    } else if response == NSAlertThirdButtonReturn {
        target(&series.borrow(), true)
    } else {
        None
    }
}
