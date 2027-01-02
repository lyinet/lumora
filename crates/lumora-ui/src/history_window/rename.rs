//! Template entry and review dialogs for batch screenshot renames.

use super::*;
use lumora_core::history::{RenameEntry, RenamePlan, RenameUndo};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSTextField};

fn paths(entries: &[RenameEntry], undo: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in entries {
        for (old, new) in std::iter::once((&entry.old_path, &entry.new_path))
            .chain(entry.old_document.iter().zip(&entry.new_document))
        {
            let (from, to) = if undo { (new, old) } else { (old, new) };
            lines.push(format!("{}  →  {}", from.display(), to.display()));
        }
    }
    lines
}

fn preview_text(plan: &RenamePlan) -> (String, Vec<String>) {
    let mut summary = trf(Msg::HistoryRenamePreview, &[&plan.count(), &plan.skipped, &plan.conflicts()]);
    if plan.conflicts() > 0 {
        summary.push('\n');
        summary.push_str(tr(Msg::HistoryRenameConflict));
    }
    let mut lines: Vec<_> = plan
        .conflicts
        .iter()
        .map(|conflict| format!("⚠ {} · {}", tr(conflict.detail), conflict.path.display()))
        .collect();
    lines.extend(paths(&plan.entries, false));
    (summary, lines)
}

pub fn confirm_undo(mtm: MainThreadMarker, undo: &RenameUndo) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRenameUndo)));
    alert.setInformativeText(&NSString::from_str(&trf(Msg::HistoryRenameUndoReview, &[&undo.count()])));
    super::duplicates::list(mtm, &alert, &paths(undo.entries(), true));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRenameUndo)));
    alert.runModal() == NSAlertSecondButtonReturn
}

pub(super) fn edit(mtm: MainThreadMarker) -> Option<String> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRenameTemplateTitle)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryRenameTemplateHelp)));
    let label = NSTextField::labelWithString(&NSString::from_str(tr(Msg::HistoryRenameTemplateField)), mtm);
    label.setFrame(cg_rect(Rect::new(0.0, 34.0, 400.0, 20.0)));
    let field = NSTextField::textFieldWithString(&NSString::from_str(tr(Msg::HistoryRenameExample)), mtm);
    field.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryRenameTemplateField))));
    field.setFrame(cg_rect(Rect::new(0.0, 0.0, 400.0, 28.0)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 400.0, 58.0)));
    form.addSubview(&label);
    form.addSubview(&field);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&field));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRenameReview)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
}

pub(super) fn review(mtm: MainThreadMarker, plan: RenamePlan) -> Option<RenamePlan> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRenameReview)));
    let (text, lines) = preview_text(&plan);
    alert.setInformativeText(&NSString::from_str(&text));
    super::duplicates::list(mtm, &alert, &lines);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    if plan.conflicts() == 0 && plan.count() > 0 {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRenameApply)));
    }
    (alert.runModal() == NSAlertSecondButtonReturn && plan.conflicts() == 0 && plan.count() > 0).then_some(plan)
}

impl State {
    pub(super) fn rename_screenshots(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        self.refresh_overview();
        let selected: Vec<_> = self.search.borrow().checked_items().cloned().collect();
        if selected.is_empty() {
            self.emit(HistoryAction::RenameHint(Msg::HistoryRenameNone));
            return;
        }
        if selected.iter().all(|item| item.kind != lumora_core::history::ItemKind::Screenshot) {
            self.emit(HistoryAction::RenameHint(Msg::HistoryRenameNoScreenshots));
            return;
        }
        let Some(template) = edit(self.mtm) else { return };
        if !RenamePlan::valid_template(&template) {
            self.emit(HistoryAction::RenameHint(Msg::HistoryRenameInvalid));
            return;
        }
        let plan = RenamePlan::preview(selected.iter(), &template);
        if plan.count() == 0 {
            self.emit(HistoryAction::RenameHint(Msg::HistoryRenameNoChanges));
            return;
        }
        if let Some(plan) = review(self.mtm, plan) {
            self.emit(HistoryAction::RenameScreenshots(plan));
        }
    }
}
