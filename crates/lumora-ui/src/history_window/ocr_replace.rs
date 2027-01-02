//! Modal OCR editing and review. Confirming is never the default button.
use super::*;
use lumora_core::history::ocr_replace::{ReplaceError, ReplacePlan};
use lumora_core::history::CheckedOcr;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn};

fn edit(mtm: MainThreadMarker) -> Option<(String, String)> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryOcrReplace)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryOcrReplaceHelp)));
    let form = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 420.0, 80.0)));
    let input = |key, y| {
        let text = NSString::from_str(tr(key));
        let label = NSTextField::labelWithString(&text, mtm);
        label.setFrame(cg_rect(Rect::new(0.0, y + 4.0, 94.0, 22.0)));
        let field = NSTextField::textFieldWithString(&NSString::new(), mtm);
        field.setFrame(cg_rect(Rect::new(96.0, y, 324.0, 28.0)));
        field.setAccessibilityLabel(Some(&text));
        form.addSubview(&label);
        form.addSubview(&field);
        field
    };
    let find = input(Msg::OcrRulesFind, 44.0);
    let replace = input(Msg::OcrRulesReplace, 4.0);
    alert.setAccessoryView(Some(&form));
    alert.window().setInitialFirstResponder(Some(&find));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryOcrReplaceReview)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    (alert.runModal() == NSAlertFirstButtonReturn)
        .then(|| (find.stringValue().to_string(), replace.stringValue().to_string()))
}

pub fn preview(mtm: MainThreadMarker, checked: CheckedOcr) -> Result<Option<ReplacePlan>, ReplaceError> {
    let Some((find, replace)) = edit(mtm) else { return Ok(None) };
    ReplacePlan::preview(checked, &find, &replace).map(Some)
}

pub(super) fn lines(plan: &ReplacePlan) -> Vec<String> {
    let mut lines = Vec::new();
    for (i, row) in plan.rows().iter().enumerate() {
        let item = &row.source;
        lines.push(trf(Msg::HistoryOcrReplaceRow, &[&(i + 1), &item.path.display(), &row.hits]));
        let before = item.ocr_text.as_deref().unwrap_or_default();
        if let Some(after) = &row.result {
            for (label, text) in [(Msg::HistoryOcrReplaceBefore, before), (Msg::HistoryOcrReplaceAfter, after.as_str())]
            {
                lines.push(tr(label).to_owned());
                lines.push(if text.is_empty() { tr(Msg::HistoryOcrReplaceBlank).to_owned() } else { text.to_owned() });
            }
        } else if item.kind == ItemKind::Recording || before.trim().is_empty() {
            lines.push(tr(Msg::HistoryOcrReplaceSkipped).to_owned());
        } else {
            lines.push(tr(Msg::HistoryOcrReplaceUnchanged).to_owned());
        }
        lines.push(String::new());
    }
    lines
}

pub fn confirm(mtm: MainThreadMarker, plan: &ReplacePlan, undo: bool) -> bool {
    let alert = NSAlert::new(mtm);
    let title = if undo { Msg::HistoryOcrReplaceUndo } else { Msg::HistoryOcrReplaceReview };
    alert.setMessageText(&NSString::from_str(tr(title)));
    let changed = plan.changed();
    let summary = if undo {
        trf(Msg::HistoryOcrReplaceUndoReview, &[&changed])
    } else if changed == 0 {
        tr(Msg::HistoryOcrReplaceNoMatches).to_owned()
    } else {
        trf(Msg::HistoryOcrReplaceSummary, &[&plan.rows().len(), &changed, &plan.hits()])
    };
    alert.setInformativeText(&NSString::from_str(&summary));
    super::duplicates::list(mtm, &alert, &lines(plan));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    if changed != 0 {
        let action = if undo { Msg::HistoryOcrReplaceUndo } else { Msg::HistoryOcrReplaceApply };
        alert.addButtonWithTitle(&NSString::from_str(tr(action)));
    }
    alert.runModal() == NSAlertSecondButtonReturn && changed != 0
}
