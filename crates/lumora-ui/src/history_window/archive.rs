//! Rules are edited locally. A separate review decides whether to save,
//! save and archive, or cancel both actions.
use super::*;
use lumora_core::history::{ArchiveError, ArchivePlan, ArchiveRules};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

pub fn edit(mtm: MainThreadMarker, rules: &ArchiveRules) -> Option<ArchiveRules> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryArchiveRules)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryArchiveRulesHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 380., 114.)));
    let input = |key, value: &str, y| {
        let title = NSString::from_str(tr(key));
        let label = NSTextField::labelWithString(&title, mtm);
        label.setFrame(cg_rect(Rect::new(0., y + 29., 380., 18.)));
        form.addSubview(&label);
        let field = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
        field.setAccessibilityLabel(Some(&title));
        field.setFrame(cg_rect(Rect::new(0., y, 380., 26.)));
        form.addSubview(&field);
        field
    };
    let days = input(Msg::HistoryArchiveDays, &rules.days().map(|n| n.to_string()).unwrap_or_default(), 62.);
    let tag = input(Msg::HistoryArchiveTag, rules.tag().unwrap_or_default(), 2.);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&days));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryArchiveNext)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    while alert.runModal() == NSAlertFirstButtonReturn {
        let msg = match ArchiveRules::parse(&days.stringValue().to_string(), &tag.stringValue().to_string()) {
            Ok(rules) => return Some(rules),
            Err(ArchiveError::InvalidDays) => Msg::HistoryArchiveInvalidDays,
            Err(_) => Msg::HistoryArchiveInvalidTag,
        };
        alert.setInformativeText(&NSString::from_str(tr(msg)));
    }
    None
}

fn preview_text(rules: &ArchiveRules, plan: &ArchivePlan) -> String {
    if rules.disabled() {
        return tr(Msg::HistoryArchiveOff).to_owned();
    }
    let mut lines = Vec::new();
    if let Some(days) = rules.days() {
        lines.push(format!("{} · {days}", tr(Msg::HistoryArchiveDays)));
    }
    if let Some(tag) = rules.tag() {
        lines.push(format!("{} · {tag}", tr(Msg::HistoryArchiveTag)));
    }
    lines.push(if plan.count() == 0 {
        trf(Msg::HistoryArchiveNone, &[&plan.protected()])
    } else {
        trf(Msg::HistoryArchivePreview, &[&plan.count(), &plan.protected()])
    });
    lines.join("\n")
}

pub fn review(mtm: MainThreadMarker, rules: &ArchiveRules, plan: ArchivePlan, automatic: bool) -> Option<ArchivePlan> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryArchiveReview)));
    alert.setInformativeText(&NSString::from_str(&preview_text(rules, &plan)));
    let button = |msg| {
        alert.addButtonWithTitle(&NSString::from_str(tr(msg)));
    };
    button(Msg::HistoryCancel);
    if plan.count() > 0 {
        button(if automatic { Msg::HistoryArchiveApply } else { Msg::HistoryArchiveSaveAndApply });
    }
    if !automatic {
        button(Msg::HistoryArchiveSaveOnly);
    }
    let response = alert.runModal();
    if response == NSAlertSecondButtonReturn && plan.count() > 0 {
        Some(plan)
    } else if !automatic && (response == NSAlertThirdButtonReturn || response == NSAlertSecondButtonReturn) {
        Some(ArchivePlan::save_only(rules.clone()))
    } else {
        None
    }
}
