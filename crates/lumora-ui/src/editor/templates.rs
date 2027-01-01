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
    SetDefault,
    ClearDefault,
}

fn choice_indices(action: TemplateAction, saved: &TemplateLibrary, groups: &TemplateMenuGroups) -> Option<Vec<usize>> {
    let mut indices: Vec<_> = groups.indices_by_tool(saved).collect();
    // Grouping skips missing slots. Cancel the whole choice before a surviving
    // template can take the position of a stale one.
    if indices.len() != groups.indices().count() {
        return None;
    }
    if action == TemplateAction::SetDefault {
        indices.retain(|&i| Some(i) != saved.default_index());
    }
    (!indices.is_empty()).then_some(indices)
}

/// Keep Cancel as the default for destructive operations. Only personal
/// templates can be selected, never one of the built-ins.
fn choose(
    mtm: MainThreadMarker,
    action: TemplateAction,
    saved: &TemplateLibrary,
    groups: &TemplateMenuGroups,
) -> Option<usize> {
    let indices = choice_indices(action, saved, groups)?;
    let (prompt, confirm) = match action {
        TemplateAction::Rename => (Msg::TemplateRenamePrompt, Msg::TemplateConfirmRename),
        TemplateAction::Remove => (Msg::TemplateDeletePrompt, Msg::Delete),
        TemplateAction::Replace(_) => (Msg::TemplateReplacePrompt, Msg::TemplateConfirmReplace),
        TemplateAction::SetDefault => (Msg::TemplateDefaultPrompt, Msg::TemplateConfirmDefault),
        TemplateAction::Save(_)
        | TemplateAction::Duplicate(_)
        | TemplateAction::TogglePinned(_)
        | TemplateAction::ClearDefault => return None,
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(prompt)));
    if action == TemplateAction::SetDefault {
        // The previous default might be outside the current search results.
        if let Some(entry) = saved.default_template() {
            alert.setInformativeText(&NSString::from_str(&trf(Msg::TemplateCurrentDefault, &[&entry.name])));
        }
    }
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
    if matches!(action, TemplateAction::Replace(_) | TemplateAction::Remove) {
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
        TemplateAction::SetDefault => {
            updated.set_default_index(Some(choose(mtm, action, saved, groups)?));
        }
        TemplateAction::ClearDefault => {
            updated.set_default_index(None);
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
    fn default_choices_keep_filtered_tool_order_and_exclude_the_current_default() {
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("QA arrow", AnnotationTemplate::red_arrow()));
        assert!(saved.add("Hidden", AnnotationTemplate::yellow_highlighter()));
        assert!(saved.add("QA arrow 2", AnnotationTemplate::red_arrow()));
        assert!(saved.toggle_pinned(3));
        assert!(saved.set_default_index(Some(1)));
        let shown = saved.menu_groups("QA");
        let action = TemplateAction::SetDefault;
        assert_eq!(choice_indices(action, &saved, &shown), Some(vec![3, 0]));
        assert_eq!(choice_indices(TemplateAction::Rename, &saved, &shown), Some(vec![3, 1, 0]));
        assert_eq!(choice_indices(action, &saved, &saved.menu_groups("box")), Some(vec![0]));
        assert!(saved.set_default_index(Some(0)));
        assert_eq!(choice_indices(action, &saved, &saved.menu_groups("box")), None);
        assert!(saved.remove(3));
        assert_eq!(choice_indices(action, &saved, &shown), None);
    }

    #[test]
    fn last_use_dialog_choices_follow_visible_tool_order_and_keep_the_original_slots() {
        use lumora_core::annotate::template::{TemplateUsageFilter, TemplateUsageRange};
        use std::time::{Duration, UNIX_EPOCH};

        let mut saved = TemplateLibrary::default();
        assert!(saved.add("QA old", AnnotationTemplate::red_arrow()));
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("QA unused", AnnotationTemplate::red_arrow()));
        assert!(saved.add("QA arrow", AnnotationTemplate::red_arrow()));
        assert!(saved.mark_used_at(0, 1));
        assert!(saved.mark_used_at(1, 86_400_000));
        assert!(saved.mark_used_at(3, 86_400_001));
        assert!(saved.toggle_pinned(1));
        assert!(saved.set_default_index(Some(3)));
        let today =
            TemplateUsageFilter::new(TemplateUsageRange::Today, UNIX_EPOCH + Duration::from_secs(86_401), |t| {
                lumora_core::history::HistoryDay { start: t - t % 86_400, weekday: 6, day_of_month: 2 }
            });
        let mut shown = saved.menu_groups(" qa ");
        assert_eq!(today.apply(&saved, &mut shown), [4, 2, 3, 0]);
        let choices = choice_indices(TemplateAction::Remove, &saved, &shown).unwrap();
        assert_eq!(choices, [3, 1]);
        assert_eq!(choice_indices(TemplateAction::SetDefault, &saved, &shown), Some(vec![1]));
        assert!(saved.remove(choices[1]));
        assert_eq!(saved.default_template().unwrap().name, "QA arrow");
        assert_eq!(saved.entries()[1].name, "QA unused");
        assert_eq!(choice_indices(TemplateAction::Remove, &saved, &shown), None);
    }

    #[test]
    fn edit_choices_reject_a_partially_stale_tool_group_list() {
        let mut saved = TemplateLibrary::default();
        assert!(saved.add("QA box", AnnotationTemplate::blue_box()));
        assert!(saved.add("QA arrow", AnnotationTemplate::red_arrow()));
        let shown = saved.menu_groups("QA");
        assert_eq!(choice_indices(TemplateAction::Remove, &saved, &shown), Some(vec![1, 0]));
        assert!(saved.remove(1));
        assert_eq!(choice_indices(TemplateAction::Remove, &saved, &shown), None);
        assert_eq!(choice_indices(TemplateAction::Remove, &saved, &saved.menu_groups("QA")), Some(vec![0]));
        assert_eq!(choice_indices(TemplateAction::Remove, &saved, &saved.menu_groups("missing")), None);
    }
}
