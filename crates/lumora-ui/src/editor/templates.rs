//! Native dialogs for searching and editing the personal template list.
//! The app publishes it to all windows only after the file has been saved.

use lumora_core::annotate::template::{
    AnnotationTemplate, TemplateLibrary, TemplateMenuGroups, MAX_NAME_CHARS, MAX_TEMPLATES,
};
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, trf, Msg};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn,
    NSPopUpButton, NSTextField, NSWindow,
};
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

fn choice_indices(saved: &TemplateLibrary, groups: &TemplateMenuGroups) -> Option<Vec<usize>> {
    let indices: Vec<_> = groups.indices_by_tool(saved).collect();
    // Grouping skips missing slots. Cancel the whole choice before a surviving
    // template can take the position of a stale one.
    (!indices.is_empty() && indices.len() == groups.indices().count()).then_some(indices)
}

/// Keep Cancel as the default for destructive operations. Only personal
/// templates can be selected, never one of the built-ins.
fn choose(
    mtm: MainThreadMarker,
    action: TemplateAction,
    saved: &TemplateLibrary,
    groups: &TemplateMenuGroups,
) -> Option<usize> {
    let indices = choice_indices(saved, groups)?;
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
    for &index in &indices {
        popup.addItemWithTitle(&NSString::from_str(&saved.entries().get(index)?.name));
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
    let position = usize::try_from(popup.indexOfSelectedItem()).ok()?;
    indices.get(position).copied()
}

/// Give keyboard users a first responder outside AppKit's menu tracking loop.
pub(super) fn search(mtm: MainThreadMarker, initial: &str) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::TemplatePersonal)));
    let label = NSString::from_str(tr(Msg::TemplateSearch));
    alert.setInformativeText(&label);
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrame(cg_rect(Rect::new(0.0, 0.0, 300.0, 24.0)));
    field.setPlaceholderString(Some(&label));
    field.setAccessibilityLabel(Some(&label));
    field.setAccessibilityHelp(Some(&NSString::from_str(tr(Msg::TemplateSearchHelp))));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateShowResults)));
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let clear = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateClearSearch)));
    clear.setAccessibilityHelp(Some(&NSString::from_str(tr(Msg::TemplateClearSearchHelp))));
    let response = alert.runModal();
    if response == NSAlertFirstButtonReturn {
        Some(field.stringValue().to_string())
    } else if response == NSAlertThirdButtonReturn {
        Some(String::new())
    } else {
        None
    }
}

fn name(
    mtm: MainThreadMarker,
    saved: &TemplateLibrary,
    rename_index: Option<usize>,
    mut apply: impl FnMut(&str) -> bool,
) -> Option<()> {
    let (initial, title, hint, confirm) = if let Some(index) = rename_index {
        let old = &saved.entries().get(index)?.name;
        (
            old.as_str(),
            trf(Msg::TemplateRenameTitle, &[old]),
            trf(Msg::TemplateRenameHint, &[&MAX_NAME_CHARS]),
            Msg::TemplateConfirmRename,
        )
    } else {
        (
            "",
            tr(Msg::TemplateName).to_owned(),
            trf(Msg::TemplateNameHint, &[&MAX_NAME_CHARS, &MAX_TEMPLATES]),
            Msg::Save,
        )
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&title));
    alert.setInformativeText(&NSString::from_str(&hint));
    let field = NSTextField::textFieldWithString(&NSString::from_str(initial), mtm);
    field.setFrame(cg_rect(Rect::new(0.0, 0.0, 300.0, 24.0)));
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::TemplateName))));
    field.setAccessibilityHelp(Some(&NSString::from_str(&hint)));
    alert.setAccessoryView(Some(&field));
    alert.window().setInitialFirstResponder(Some(&field));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(confirm)));
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    while alert.runModal() == NSAlertFirstButtonReturn {
        let input = field.stringValue().to_string();
        if apply(&input) {
            return Some(());
        }
        let error = match saved.conflicting_name(&input, rename_index) {
            Some(existing) => trf(Msg::TemplateNameTaken, &[&existing]),
            None => trf(Msg::TemplateNameInvalid, &[&MAX_NAME_CHARS]),
        };
        alert.setInformativeText(&NSString::from_str(&error));
        field.setAccessibilityHelp(Some(&NSString::from_str(&error)));
    }
    None
}

/// A delayed menu action belongs to the editor that opened it, even if
/// another window has since become key.
pub(super) fn show_stale(mtm: MainThreadMarker, window: &NSWindow) {
    show_notice(mtm, window, Msg::TemplateMenuStale, Msg::TemplateMenuStaleHint);
}

pub(super) fn show_notice(mtm: MainThreadMarker, window: &NSWindow, title: Msg, hint: Msg) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(title)));
    alert.setInformativeText(&NSString::from_str(tr(hint)));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateLimitOK)));
    alert.beginSheetModalForWindow_completionHandler(window, None);
}

fn show_limit(mtm: MainThreadMarker) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::TemplateLimit, &[&MAX_TEMPLATES])));
    alert.setInformativeText(&NSString::from_str(tr(Msg::TemplateLimitHint)));
    let _ = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateLimitOK)));
    alert.runModal();
}

pub(super) fn edit(
    mtm: MainThreadMarker,
    action: TemplateAction,
    saved: &TemplateLibrary,
    groups: &TemplateMenuGroups,
) -> Option<TemplateLibrary> {
    if saved.is_full() && matches!(action, TemplateAction::Save(_) | TemplateAction::Duplicate(_)) {
        show_limit(mtm);
        return None;
    }
    let mut updated = saved.clone();
    match action {
        TemplateAction::Save(template) => {
            name(mtm, saved, None, |s| updated.add(s, template))?;
        }
        TemplateAction::Duplicate(index) => {
            updated.duplicate(index);
        }
        TemplateAction::TogglePinned(index) => {
            updated.toggle_pinned(index);
        }
        TemplateAction::Rename => {
            let index = groups.only_index().or_else(|| choose(mtm, action, saved, groups))?;
            name(mtm, saved, Some(index), |s| updated.rename(index, s))?;
        }
        TemplateAction::Replace(template) => {
            updated.replace(choose(mtm, action, saved, groups)?, template);
        }
        TemplateAction::Remove => {
            updated.remove(choose(mtm, action, saved, groups)?);
        }
    }
    (updated != *saved).then_some(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_choices_reject_a_partially_stale_tool_group_list() {
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("QA arrow", AnnotationTemplate::red_arrow()));
        let shown = saved.menu_groups("QA");
        assert_eq!(choice_indices(&saved, &shown), Some(vec![1, 0]));
        assert!(saved.remove(1));
        assert_eq!(choice_indices(&saved, &shown), None);
        assert_eq!(choice_indices(&saved, &saved.menu_groups("QA")), Some(vec![0]));
        assert_eq!(choice_indices(&saved, &saved.menu_groups("missing")), None);
    }
}
