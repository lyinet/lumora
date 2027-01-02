//! Select literal tags independently of the active grid, then review one
//! frozen set of counts before the destination picker opens.
use super::*;
use lumora_core::history::NotePreview;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};

pub fn choose(mtm: MainThreadMarker, tags: &[String]) -> Option<Vec<String>> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryExportNotes)));
    alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryNotesSelect)));
    let height = 28.0 * tags.len() as f64;
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, 420.0, height.min(280.0))));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, 400.0, height)));
    let mut boxes = Vec::new();
    for (i, tag) in tags.iter().enumerate() {
        let title = NSString::from_str(tag);
        // SAFETY: AppKit tracks each checkbox without a target or selector.
        let button = unsafe { NSButton::checkboxWithTitle_target_action(&title, None, None, mtm) };
        button.setFrame(cg_rect(Rect::new(4.0, i as f64 * 28.0, 392.0, 26.0)));
        button.setToolTip(Some(&title));
        button.setAccessibilityLabel(Some(&title));
        rows.addSubview(&button);
        boxes.push(button);
    }
    scroll.setDocumentView(Some(&rows));
    alert.setAccessoryView(Some(&scroll));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryNotesReview)));
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    Some(
        tags.iter()
            .zip(&boxes)
            .filter(|(_, b)| b.state() == NSControlStateValueOn)
            .map(|(tag, _)| tag.clone())
            .collect(),
    )
}

fn preview_text(preview: &NotePreview) -> (String, Vec<String>) {
    let mut summary = trf(Msg::HistoryNotesCounts, &[&preview.matched(), &preview.saved(), &preview.skipped()]);
    if preview.saved() == 0 {
        summary.push('\n');
        summary.push_str(tr(Msg::HistoryNotesNoText));
    }
    let lines = preview
        .groups()
        .map(|(tag, count, skipped)| format!("{tag}  ·  {}", trf(Msg::HistoryNotesGroup, &[&count, &skipped])))
        .collect();
    (summary, lines)
}

pub fn confirm(mtm: MainThreadMarker, preview: &NotePreview) -> bool {
    let (summary, lines) = preview_text(preview);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryNotesTitle)));
    alert.setInformativeText(&NSString::from_str(&summary));
    duplicates::list(mtm, &alert, &lines);
    if preview.saved() == 0 {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryStatsClose)));
        alert.runModal();
        return false;
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryNotesConfirm)));
    alert.runModal() == NSAlertSecondButtonReturn
}
