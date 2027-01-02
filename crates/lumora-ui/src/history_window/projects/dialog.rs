//! Native controls for the staged workspace. Main-thread action targets live
//! through runModal and never borrow the shared history or its current rows.
use super::*;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSTextView};

const WIDTH: f64 = 624.;

pub(super) fn name(mtm: MainThreadMarker, initial: &str, hint: Msg) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::ProjectName)));
    alert.setInformativeText(&NSString::from_str(tr(hint)));
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::ProjectName))));
    field.setFrame(cg_rect(Rect::new(0., 0., 384., 28.)));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ProjectUseName)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

pub(super) fn confirm(mtm: MainThreadMarker, title: &str) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(tr(Msg::ProjectDeleteHelp)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ProjectConfirmDelete))).setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub(super) fn show(mtm: MainThreadMarker, page: &Page) -> Action {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::ProjectTitle)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::ProjectHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 402.)));
    let picker = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(0., 372., WIDTH - 152., 28.)),
        false,
    );
    let has_project = !page.names.is_empty();
    picker.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::ProjectPicker))));
    for title in &page.names {
        picker.addItemWithTitle(&NSString::from_str(title));
    }
    if let Some(title) = page.names.get(page.active) {
        picker.selectItemAtIndex(page.active as isize);
        picker.setToolTip(Some(&NSString::from_str(title)));
    } else {
        picker.addItemWithTitle(&NSString::from_str(tr(Msg::ProjectNone)));
    }
    picker.setEnabled(page.names.len() > 1);
    form.addSubview(&picker);
    let choice = Rc::new(Cell::new(None));
    let pending = choice.clone();
    let menu = picker.clone();
    let picker_target = ActionTarget::new(mtm, move |_| {
        pending.set(Some(Action::Choose(menu.indexOfSelectedItem() as usize)));
        NSApplication::sharedApplication(mtm).stopModal();
    });
    // SAFETY: the target stays alive through the modal loop.
    unsafe {
        picker.setTarget(Some(&picker_target));
        picker.setAction(Some(ActionTarget::action()));
    }
    let mut targets = vec![picker_target];
    let mut button = |key, action, x, y, width, enabled| {
        let pending = choice.clone();
        let target = ActionTarget::new(mtm, move |_| {
            pending.set(Some(action));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        // SAFETY: targets retains every button callback for this form.
        let control = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(key)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        control.setFrame(cg_rect(Rect::new(x, y, width, 30.)));
        control.setEnabled(enabled);
        form.addSubview(&control);
        targets.push(target);
    };
    button(Msg::ProjectNew, Action::New, WIDTH - 148., 371., 148., true);
    button(Msg::ProjectRename, Action::Rename, 0., 336., 146., has_project);
    let pin = if page.pinned { Msg::ProjectUnpin } else { Msg::ProjectPin };
    button(pin, Action::Pin, 148., 336., 124., has_project && !page.archived);
    let archive = if page.archived { Msg::ProjectRestore } else { Msg::ProjectArchive };
    button(archive, Action::Archive, 274., 336., 156., has_project);
    button(Msg::ProjectDelete, Action::Delete, WIDTH - 166., 336., 166., has_project);

    let summary = image_controls::label(mtm, &form, Rect::new(4., 304., WIDTH - 8., 22.), &page.summary);
    summary.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
    let frame = cg_rect(Rect::new(0., 70., WIDTH, 228.));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, 228.)));
    text.setEditable(false);
    text.setSelectable(true);
    text.setRichText(false);
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    // SAFETY: the text container belongs to this view on the main thread.
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    text.setAccessibilityLabel(Some(&NSString::from_str(&page.summary)));
    text.setString(&NSString::from_str(&page.members));
    scroll.setDocumentView(Some(&text));
    form.addSubview(&scroll);
    image_controls::label(mtm, &form, Rect::new(4., 39., WIDTH - 8., 22.), &page.selection);
    button(Msg::ProjectAdd, Action::Add, 0., 2., WIDTH / 2. - 4., page.can_add);
    button(Msg::ProjectRemove, Action::Remove, WIDTH / 2. + 4., 2., WIDTH / 2. - 4., page.can_remove);
    alert.setAccessoryView(Some(&form));
    if page.changed {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    } else {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose)));
    }
    let result = alert.runModal();
    if let Some(action) = choice.get() {
        action
    } else if page.changed && result == NSAlertFirstButtonReturn {
        Action::Save
    } else {
        Action::Cancel
    }
}
