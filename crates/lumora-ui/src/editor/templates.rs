//! Native dialogs for editing a snapshot of the personal template list.
//! The app publishes it to all windows only after the file has been saved.

use lumora_core::annotate::template::{AnnotationTemplate, TemplateLibrary, MAX_NAME_CHARS, MAX_TEMPLATES};
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, trf, Msg};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSPopUpButton, NSTextField};
use objc2_foundation::NSString;

use crate::util::cg_rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateAction {
    Save(AnnotationTemplate),
    Duplicate(usize),
    TogglePinned(usize),
    Replace(AnnotationTemplate),
    Rename,
    Remove,
}

/// Keep Cancel as the default for destructive operations. Only personal
/// templates can be selected, never one of the built-ins.
fn choose(mtm: MainThreadMarker, action: TemplateAction, saved: &TemplateLibrary) -> Option<usize> {
    let (prompt, confirm) = match action {
        TemplateAction::Rename => (Msg::TemplateRenamePrompt, Msg::TemplateConfirmRename),
        TemplateAction::Remove => (Msg::TemplateDeletePrompt, Msg::Delete),
        TemplateAction::Replace(_) => (Msg::TemplateReplacePrompt, Msg::TemplateConfirmReplace),
        TemplateAction::Save(_) | TemplateAction::Duplicate(_) | TemplateAction::TogglePinned(_) => return None,
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(prompt)));
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(0.0, 0.0, 300.0, 26.0)),
        false,
    );
    for entry in saved.entries() {
        popup.addItemWithTitle(&NSString::from_str(&entry.name));
    }
    alert.setAccessoryView(Some(&popup));
    alert.window().setInitialFirstResponder(Some(&popup));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let accept = alert.addButtonWithTitle(&NSString::from_str(tr(confirm)));
    if action != TemplateAction::Rename {
        accept.setHasDestructiveAction(true);
        accept.setKeyEquivalent(&NSString::new());
    }
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    usize::try_from(popup.indexOfSelectedItem()).ok().filter(|i| *i < saved.entries().len())
}

fn name(mtm: MainThreadMarker, initial: &str, mut apply: impl FnMut(&str) -> bool) -> Option<()> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::TemplateName)));
    alert.setInformativeText(&NSString::from_str(&trf(Msg::TemplateNameHint, &[&MAX_NAME_CHARS, &MAX_TEMPLATES])));
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrame(cg_rect(Rect::new(0.0, 0.0, 300.0, 24.0)));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::Save)));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    while alert.runModal() == NSAlertFirstButtonReturn {
        if apply(&field.stringValue().to_string()) {
            return Some(());
        }
        alert.setInformativeText(&NSString::from_str(&trf(Msg::TemplateNameInvalid, &[&MAX_NAME_CHARS])));
    }
    None
}

fn show_limit(mtm: MainThreadMarker) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::TemplateLimit, &[&MAX_TEMPLATES])));
    alert.setInformativeText(&NSString::from_str(tr(Msg::TemplateLimitHint)));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateLimitOK)));
    alert.runModal();
}

pub(super) fn edit(mtm: MainThreadMarker, action: TemplateAction, saved: &TemplateLibrary) -> Option<TemplateLibrary> {
    if saved.is_full() && matches!(action, TemplateAction::Save(_) | TemplateAction::Duplicate(_)) {
        show_limit(mtm);
        return None;
    }
    let mut updated = saved.clone();
    match action {
        TemplateAction::Save(template) => {
            name(mtm, "", |s| updated.add(s, template))?;
        }
        TemplateAction::Duplicate(index) => {
            updated.duplicate(index);
        }
        TemplateAction::TogglePinned(index) => {
            updated.toggle_pinned(index);
        }
        TemplateAction::Rename => {
            let index = choose(mtm, action, saved)?;
            name(mtm, &saved.entries()[index].name, |s| updated.rename(index, s))?;
        }
        TemplateAction::Replace(template) => {
            updated.replace(choose(mtm, action, saved)?, template);
        }
        TemplateAction::Remove => {
            updated.remove(choose(mtm, action, saved)?);
        }
    }
    (updated != *saved).then_some(updated)
}
