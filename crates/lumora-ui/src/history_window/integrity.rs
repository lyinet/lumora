//! Report and confirmation dialog for the history integrity scan.

use super::*;
use lumora_core::history::{IntegrityKind, IntegrityPlan, IntegrityReport, RepairAction};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};

fn label(kind: IntegrityKind) -> Msg {
    match kind {
        IntegrityKind::MissingFile => Msg::HistoryIntegrityMissing,
        IntegrityKind::OrphanIndex => Msg::HistoryIntegrityOrphanIndex,
        IntegrityKind::OrphanFile => Msg::HistoryIntegrityOrphanFile,
        IntegrityKind::CorruptMetadata => Msg::HistoryIntegrityCorruptMetadata,
    }
}

fn summary(report: &IntegrityReport) -> String {
    trf(
        Msg::HistoryIntegritySummary,
        &[
            &report.indexed_items,
            &report.scanned_files,
            &report.count(IntegrityKind::MissingFile),
            &report.count(IntegrityKind::OrphanIndex),
            &report.count(IntegrityKind::OrphanFile),
            &report.count(IntegrityKind::CorruptMetadata),
        ],
    )
}

fn content(report: &IntegrityReport) -> (String, Vec<String>) {
    let mut details = summary(report);
    if report.issues.is_empty() {
        details.push_str("\n\n");
        details.push_str(tr(Msg::HistoryIntegrityNoIssues));
    } else {
        details.push_str("\n\n");
        details.push_str(&trf(Msg::HistoryIntegritySafe, &[&report.safe_count()]));
        details.push('\n');
        details.push_str(&trf(Msg::HistoryIntegrityDangerous, &[&report.dangerous_count()]));
        details.push_str("\n\n");
        details.push_str(tr(Msg::HistoryIntegrityRepairDetail));
    }
    let rows: Vec<_> = report
        .issues
        .iter()
        .map(|issue| {
            let action = match issue.repair.as_ref() {
                Some(RepairAction::RemoveOrphanIndex { .. }) => Msg::HistoryIntegrityRemove,
                Some(RepairAction::ClearMissingDocument { .. }) => Msg::HistoryIntegrityUnlink,
                Some(RepairAction::RefreshMetadata { .. }) => Msg::HistoryIntegrityRefresh,
                None => Msg::HistoryIntegrityReadOnly,
            };
            format!("{} · {} · {}", tr(label(issue.kind)), tr(action), issue.path.display())
        })
        .collect();
    (details, rows)
}

pub fn review(mtm: MainThreadMarker, report: IntegrityReport) -> Option<IntegrityPlan> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryIntegrityTitle)));
    let (details, rows) = content(&report);
    alert.setInformativeText(&NSString::from_str(&details));
    super::duplicates::list(mtm, &alert, &rows);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    if let Some(plan) = report.safe_plan() {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryIntegrityRepair)));
        if alert.runModal() == NSAlertSecondButtonReturn {
            let confirm = NSAlert::new(mtm);
            confirm.setMessageText(&NSString::from_str(tr(Msg::HistoryIntegrityRepair)));
            confirm
                .setInformativeText(&NSString::from_str(&trf(Msg::HistoryIntegrityConfirm, &[&plan.action_count()])));
            let changes: Vec<_> = rows
                .into_iter()
                .zip(&report.issues)
                .filter_map(|(line, issue)| issue.repair.is_some().then_some(line))
                .collect();
            super::duplicates::list(mtm, &confirm, &changes);
            confirm.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
            confirm.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryIntegrityRepair)));
            return (confirm.runModal() == NSAlertSecondButtonReturn).then_some(plan);
        }
    } else {
        alert.runModal();
    }
    None
}
