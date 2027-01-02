use super::{Choice, Edit};
use crate::util::{cg_rect, ActionTarget};
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, Msg};
use lumora_core::ocr_rules::{Draft, Rule};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn, NSApplication,
    NSAutoresizingMaskOptions, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSScrollView, NSTextField,
    NSTextView, NSView,
};
use objc2_foundation::NSString;
use std::cell::Cell;
use std::rc::Rc;

fn alert(mtm: MainThreadMarker, title: Msg, detail: &str) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(title)));
    alert.setInformativeText(&NSString::from_str(detail));
    alert
}

pub(super) fn error(mtm: MainThreadMarker, detail: &str) {
    alert(mtm, Msg::OcrRulesTitle, detail).runModal();
}

const WIDTH: f64 = 566.0;
const ROW: f64 = 32.0;

fn field(mtm: MainThreadMarker, key: Msg, value: &str, row: usize, x: f64, y: f64) -> Retained<NSTextField> {
    let field = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
    field.setUsesSingleLineMode(true);
    field.setFrame(cg_rect(Rect::new(x, y, 168.0, 24.0)));
    field.setAccessibilityLabel(Some(&NSString::from_str(&format!("{} {row}", tr(key)))));
    field
}

pub(super) fn table(mtm: MainThreadMarker, draft: &mut Draft, focus: usize, warning: Option<&str>) -> Edit {
    let mut detail = tr(Msg::OcrRulesInstructions).to_string();
    if let Some(note) = warning.or_else(|| draft.0.is_empty().then(|| tr(Msg::OcrRulesEmpty))) {
        detail.push('\n');
        detail.push_str(note);
    }
    let alert = alert(mtm, Msg::OcrRulesTitle, &detail);
    let height = ROW * draft.0.len() as f64;
    let viewport = height.min(ROW * 7.0);
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, viewport + 26.0)));
    for (x, w, key) in
        [(28.0, 40.0, Msg::OcrRulesOn), (68.0, 168.0, Msg::OcrRulesFind), (244.0, 168.0, Msg::OcrRulesReplace)]
    {
        let label = NSTextField::labelWithString(&NSString::from_str(tr(key)), mtm);
        label.setFrame(cg_rect(Rect::new(x, viewport + 2.0, w, 22.0)));
        view.addSubview(&label);
    }
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, viewport)));
    scroll.setHasVerticalScroller(true);
    let rows = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, height)));
    let pending = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    let mut controls = Vec::new();
    for (i, rule) in draft.0.iter().enumerate() {
        let number = i + 1;
        let y = height - ROW * number as f64 + 4.0;
        let label = NSTextField::labelWithString(&NSString::from_str(&number.to_string()), mtm);
        label.setFrame(cg_rect(Rect::new(2.0, y, 26.0, 22.0)));
        rows.addSubview(&label);
        // SAFETY: AppKit tracks this checkbox without a target or selector.
        let on = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::from_str(""), None, None, mtm) };
        on.setState(if rule.enabled { NSControlStateValueOn } else { NSControlStateValueOff });
        on.setFrame(cg_rect(Rect::new(30.0, y, 28.0, 24.0)));
        on.setAccessibilityLabel(Some(&NSString::from_str(&format!("{} {number}", tr(Msg::OcrRulesOn)))));
        rows.addSubview(&on);
        let find = field(mtm, Msg::OcrRulesFind, &rule.find, number, 68.0, y);
        let replace = field(mtm, Msg::OcrRulesReplace, &rule.replace, number, 244.0, y);
        rows.addSubview(&find);
        rows.addSubview(&replace);
        controls.push((on, find, replace));
        for (x, width, title, key, action, enabled) in [
            (414.0, 32.0, "↑", Msg::OcrRulesUp, Edit::Move(i, i.saturating_sub(1)), i > 0),
            (446.0, 32.0, "↓", Msg::OcrRulesDown, Edit::Move(i, i + 1), number < draft.0.len()),
            (478.0, 68.0, tr(Msg::Delete), Msg::Delete, Edit::Delete(i), true),
        ] {
            let pending = pending.clone();
            let target = ActionTarget::new(mtm, move |_| {
                pending.set(Some(action));
                NSApplication::sharedApplication(mtm).stopModal();
            });
            // SAFETY: targets stay alive until the modal session returns.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(title),
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            button.setFrame(cg_rect(Rect::new(x, y - 2.0, width, 28.0)));
            button.setEnabled(enabled);
            button.setToolTip(Some(&NSString::from_str(tr(key))));
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!("{} {number}", tr(key)))));
            rows.addSubview(&button);
            targets.push(target);
        }
    }
    if !controls.is_empty() {
        scroll.setDocumentView(Some(&rows));
        view.addSubview(&scroll);
        alert.setAccessoryView(Some(&view));
        if let Some((_, field, _)) = controls.get(focus) {
            rows.scrollRectToVisible(field.frame());
            alert.window().setInitialFirstResponder(Some(field));
        }
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::OcrRulesAdd)));
    let response = alert.runModal();
    for (rule, (on, find, replace)) in draft.0.iter_mut().zip(controls) {
        *rule = Rule {
            enabled: on.state() == NSControlStateValueOn,
            find: find.stringValue().to_string(),
            replace: replace.stringValue().to_string(),
        };
    }
    pending.get().unwrap_or(match response {
        value if value == NSAlertSecondButtonReturn => Edit::Save,
        value if value == NSAlertThirdButtonReturn => Edit::Add,
        _ => Edit::Cancel,
    })
}

pub(super) fn review(mtm: MainThreadMarker, summary: &str, diff: &str, apply: bool) -> Choice {
    let alert = alert(mtm, Msg::OcrRulesPreview, summary);
    if !diff.is_empty() {
        let frame = cg_rect(Rect::new(0.0, 0.0, 490.0, 240.0));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
        scroll.setHasVerticalScroller(true);
        let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
        text.setEditable(false);
        text.setSelectable(true);
        text.setRichText(false);
        text.setVerticallyResizable(true);
        text.setHorizontallyResizable(false);
        text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        // SAFETY: only the text view's own container is changed on the main thread.
        if let Some(container) = unsafe { text.textContainer() } {
            container.setWidthTracksTextView(true);
        }
        scroll.setDocumentView(Some(&text));
        text.setString(&NSString::from_str(diff));
        alert.setAccessoryView(Some(&scroll));
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::OcrRulesOriginal)));
    if apply {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::OcrRulesApply)));
    }
    match alert.runModal() {
        value if value == NSAlertSecondButtonReturn => Choice::Original,
        value if value == NSAlertThirdButtonReturn && apply => Choice::Corrected,
        _ => Choice::Cancel,
    }
}
