//! Preview a complete portable library before publishing a single change.
use lumora_core::annotate::template::{ImportChoice, ImportPreview, MAX_TEMPLATES};
use lumora_core::i18n::{tr, trf, Msg};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};
use objc2_foundation::NSString;

fn preview_text(preview: &ImportPreview) -> String {
    let mut lines = Vec::new();
    for (name, conflict, renamed) in preview.rows() {
        let mut row = if conflict { trf(Msg::TemplateConflict, &[&name]) } else { name.to_string() };
        if let Some(new) = renamed.filter(|new| *new != name) {
            row.push_str(&format!(" → {new}"));
        }
        lines.push(row);
    }
    if !preview.available(ImportChoice::Skip) {
        lines.push(trf(Msg::TemplateNoSpace, &[&MAX_TEMPLATES]));
    } else if !preview.available(ImportChoice::Rename) {
        lines.push(trf(Msg::TemplateSkipOnly, &[&MAX_TEMPLATES]));
    }
    lines.join("\n")
}

pub fn choose(mtm: MainThreadMarker, preview: &ImportPreview) -> Option<ImportChoice> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::TemplateReview)));
    alert.setInformativeText(&NSString::from_str(&preview_text(preview)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let conflicts = preview.rows().any(|(_, conflict, _)| conflict);
    let can_skip = preview.available(ImportChoice::Skip);
    let can_rename = conflicts && preview.available(ImportChoice::Rename);
    if can_skip {
        let label = if conflicts { Msg::TemplateSkip } else { Msg::TemplateConfirm };
        alert.addButtonWithTitle(&NSString::from_str(tr(label)));
    }
    if can_rename {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::TemplateNumber)));
    }
    match alert.runModal() {
        response if can_skip && response == NSAlertSecondButtonReturn => Some(ImportChoice::Skip),
        response if can_rename && response == NSAlertThirdButtonReturn => Some(ImportChoice::Rename),
        _ => None,
    }
}
