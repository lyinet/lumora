//! Preview and per-file results for templates assigned from Capture History.
use super::*;
use lumora_core::annotate::template::TemplateLibrary;
use lumora_core::history::annotation::{CheckedAnnotations, Outcome, Report};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};

fn choices(library: &TemplateLibrary, assigned: usize) -> Vec<(String, Option<AnnotationTemplate>)> {
    let mut choices: Vec<_> =
        AnnotationTemplate::presets().into_iter().map(|(label, style)| (tr(label).to_owned(), Some(style))).collect();
    for index in library.menu_indices() {
        let entry = &library.entries()[index];
        choices.push((format!("{} · {}", tr(Msg::HistoryPersonalStyle), entry.name), Some(entry.template)));
    }
    if assigned != 0 {
        choices.push((tr(Msg::HistoryBatchClear).to_owned(), None));
    }
    choices
}

fn preview(targets: &CheckedAnnotations) -> String {
    trf(
        Msg::HistoryBatchPreview,
        &[&targets.len(), &targets.eligible(), &(targets.len() - targets.eligible()), &targets.assigned()],
    )
}

/// Outer None cancels the entire operation. Inner None clears an assignment.
pub fn choose(
    mtm: MainThreadMarker,
    targets: &CheckedAnnotations,
    initial: Option<AnnotationTemplate>,
    library: &TemplateLibrary,
) -> Option<Option<AnnotationTemplate>> {
    let alert = NSAlert::new(mtm);
    let title = NSString::from_str(tr(Msg::HistoryBatchTemplates));
    alert.setMessageText(&title);
    alert.setInformativeText(&NSString::from_str(&preview(targets)));
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(0.0, 0.0, 400.0, 28.0)),
        false,
    );
    popup.setAccessibilityLabel(Some(&title));
    let options = choices(library, targets.assigned());
    for (label, _) in &options {
        popup.addItemWithTitle(&NSString::from_str(label));
    }
    let slot = initial.and_then(|style| options.iter().position(|(_, value)| *value == Some(style))).unwrap_or(0);
    popup.selectItemAtIndex(slot as isize);
    alert.setAccessoryView(Some(&popup));
    alert.window().setInitialFirstResponder(Some(&popup));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryBatchApply)));
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    options.get(usize::try_from(popup.indexOfSelectedItem()).ok()?).map(|(_, value)| *value)
}

fn summary(report: &Report) -> (String, Vec<String>) {
    let applied = report.count(Outcome::Applied);
    let unchanged = report.count(Outcome::Unchanged);
    let failed = report.rows.len() - applied - unchanged;
    let title = trf(Msg::HistoryBatchSummary, &[&applied, &unchanged, &failed]);
    let rows = report
        .rows
        .iter()
        .map(|(path, status)| {
            let label = match status {
                Outcome::Applied => Msg::HistoryBatchApplied,
                Outcome::Unchanged => Msg::HistoryBatchUnchanged,
                Outcome::Changed => Msg::HistoryBatchChanged,
                Outcome::Missing => Msg::HistoryBatchMissing,
                Outcome::Recording => Msg::HistoryBatchRecording,
                Outcome::SaveFailed => Msg::HistoryBatchSaveFailed,
            };
            format!("{} · {}", tr(label), path.to_string_lossy().replace(['\r', '\n'], " "))
        })
        .collect();
    (title, rows)
}

pub fn result(mtm: MainThreadMarker, report: &Report) {
    let (title, rows) = summary(report);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&title));
    super::duplicates::list(mtm, &alert, &rows);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.runModal();
}
