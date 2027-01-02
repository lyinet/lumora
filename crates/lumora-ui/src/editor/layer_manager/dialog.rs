//! AppKit controls for one page of annotation layers.
use super::*;
use crate::util::{cg_rect, ActionTarget};
use lumora_core::geometry::Rect;
use objc2::{rc::Retained, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertSecondButtonReturn, NSApplication, NSButton, NSControlStateValueOff,
    NSControlStateValueOn, NSLineBreakMode, NSTextField, NSView,
};
use objc2_foundation::NSString;
use std::cell::Cell;
use std::rc::Rc;

fn alert(state: &State, detail: &str) -> Retained<NSAlert> {
    let alert = NSAlert::new(state.mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::LayersHeading)));
    alert.setInformativeText(&NSString::from_str(detail));
    alert
}

pub(super) fn notice(state: &State, msg: Msg) {
    let alert = alert(state, tr(msg));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersDone)));
    alert.runModal();
}

pub(super) fn confirm(state: &State, prompt: &str) -> bool {
    let alert = alert(state, prompt);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersRemove))).setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub(super) fn input(state: &State, draft: &str, help: &str, label: Msg) -> Option<String> {
    let alert = alert(state, help);
    let field = NSTextField::textFieldWithString(&NSString::from_str(draft), state.mtm);
    field.setFrame(cg_rect(Rect::new(0., 0., 364., 26.)));
    field.setUsesSingleLineMode(true);
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(label))));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    if alert.runModal() != NSAlertSecondButtonReturn || !alert.window().makeFirstResponder(None) {
        return None;
    }
    Some(field.stringValue().to_string())
}

pub(super) fn list(
    state: &State,
    rows: &[Row],
    first: usize,
    total: usize,
    range: &str,
    checked: &mut HashSet<AnnotationId>,
) -> Choice {
    const ROW: f64 = 36.;
    let mtm = state.mtm;
    let alert = alert(state, &format!("{}\n{}", tr(Msg::LayersHelp), tr(Msg::ArrangeHelp)));
    let grid = state.editor.borrow().grid();
    let height = (rows.len() + 4) as f64 * ROW;
    let view = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 638., height)));
    let pending = Rc::new(Cell::new(None));
    let mut targets = Vec::new();
    let mut controls = Vec::new();
    let mut button = |frame: Rect, key, action, enabled, title: &str| {
        let choice = pending.clone();
        let target = ActionTarget::new(mtm, move |_| {
            choice.set(Some(action));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        let caption = match key {
            Msg::LayersRaise => "↑",
            Msg::LayersLower => "↓",
            _ => tr(key),
        };
        // SAFETY: targets stay alive until this modal session ends.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(caption),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        button.setFrame(cg_rect(frame));
        button.setEnabled(enabled);
        let help = NSString::from_str(&format!("{} · {title}", tr(key)));
        button.setToolTip(Some(&help));
        button.setAccessibilityLabel(Some(&help));
        view.addSubview(&button);
        targets.push(target);
    };
    for (i, row) in rows.iter().enumerate() {
        let y = height - ROW * (i + 1) as f64;
        let title = row.title();
        // SAFETY: AppKit tracks this checkbox without a target or selector.
        let check = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::new(), None, None, mtm) };
        check.setFrame(cg_rect(Rect::new(0., y + 3., 24., 24.)));
        check.setEnabled(!row.locked);
        check.setState(if checked.contains(&row.id) { NSControlStateValueOn } else { NSControlStateValueOff });
        let help = if row.locked { Msg::LayersLocked } else { Msg::LayersCheck };
        let help = NSString::from_str(&format!("{} · {title}", tr(help)));
        check.setAccessibilityLabel(Some(&help));
        check.setToolTip(Some(&help));
        view.addSubview(&check);
        controls.push((row.id, check));

        let text = NSString::from_str(&title);
        let label = NSTextField::labelWithString(&text, mtm);
        label.setFrame(cg_rect(Rect::new(26., y + 4., 248., 22.)));
        label.setUsesSingleLineMode(true);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        label.setToolTip(Some(&text));
        view.addSubview(&label);

        let visible = if row.hidden { Msg::LayersShow } else { Msg::LayersHide };
        let lock = if row.locked { Msg::LayersUnlock } else { Msg::LayersLock };
        button(Rect::new(276., y, 78., 30.), visible, Choice::Visibility(i), true, &title);
        button(Rect::new(354., y, 84., 30.), lock, Choice::Lock(i), true, &title);
        button(Rect::new(438., y, 40., 30.), Msg::LayersRaise, Choice::Raise(i), !row.locked && first + i > 0, &title);
        button(
            Rect::new(478., y, 40., 30.),
            Msg::LayersLower,
            Choice::Lower(i),
            !row.locked && first + i + 1 < total,
            &title,
        );
        button(Rect::new(518., y, 120., 30.), Msg::LayersRename, Choice::Rename(i), !row.locked, &title);
    }
    use Arrangement::*;
    for (i, (key, op)) in [
        (Msg::ArrangeLeft, Left),
        (Msg::ArrangeCenterX, CenterX),
        (Msg::ArrangeRight, Right),
        (Msg::ArrangeSpaceX, SpaceX),
        (Msg::ArrangeTop, Top),
        (Msg::ArrangeCenterY, CenterY),
        (Msg::ArrangeBottom, Bottom),
        (Msg::ArrangeSpaceY, SpaceY),
    ]
    .into_iter()
    .enumerate()
    {
        let frame = Rect::new((i % 4) as f64 * 160., (3 - i / 4) as f64 * ROW, 158., 30.);
        button(frame, key, Choice::Arrange(op), true, tr(Msg::ArrangeHelp));
    }
    let toggle = if grid.enabled { Msg::GridOn } else { Msg::GridOff };
    let spacing = trf(Msg::GridValue, &[&grid.spacing()]);
    button(Rect::new(0., ROW, 180., 30.), toggle, Choice::ToggleGrid, true, &spacing);
    let value = NSTextField::labelWithString(&NSString::from_str(&spacing), mtm);
    value.setFrame(cg_rect(Rect::new(192., ROW + 4., 92., 22.)));
    view.addSubview(&value);
    button(Rect::new(288., ROW, 148., 30.), Msg::GridSpacing, Choice::Spacing, true, &spacing);
    button(Rect::new(438., ROW, 200., 30.), Msg::ArrangeSnap, Choice::Arrange(Snap), true, &spacing);
    let label = NSTextField::labelWithString(&NSString::from_str(range), mtm);
    label.setFrame(cg_rect(Rect::new(2., 4., 320., 22.)));
    view.addSubview(&label);
    button(Rect::new(394., 0., 120., 30.), Msg::LayersPrevious, Choice::Previous, first > 0, range);
    button(Rect::new(518., 0., 120., 30.), Msg::LayersNext, Choice::Next, first + rows.len() < total, range);
    alert.setAccessoryView(Some(&view));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersDone)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersDelete))).setKeyEquivalent(&NSString::new());
    let response = alert.runModal();
    for (id, check) in controls {
        if check.state() == NSControlStateValueOn {
            checked.insert(id);
        } else {
            checked.remove(&id);
        }
    }
    pending.get().unwrap_or(if response == NSAlertSecondButtonReturn { Choice::Delete } else { Choice::Done })
}
