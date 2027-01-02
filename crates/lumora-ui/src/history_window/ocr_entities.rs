//! Review literal OCR candidates. Only explicit Copy or Append returns a plan.
use super::*;
use lumora_core::history::ocr_entities::{Confirmed, EntityPlan};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

#[derive(Clone, Copy)]
pub enum Destination {
    Clipboard,
    Notes,
}

pub fn review(mtm: MainThreadMarker, plan: EntityPlan) -> Result<Option<(Destination, Confirmed)>, Msg> {
    let summary = trf(Msg::HistoryEntitiesSummary, &[&plan.checked_count(), &plan.rows().len()]);
    let labels: Vec<_> = plan
        .rows()
        .map(|(n, item, kind, value)| {
            let name = item.file_name_lossy().replace(char::is_control, " ");
            let source = trf(Msg::HistoryEntitiesRow, &[&n, &name]);
            let text = format!("{source} · {} · {value}", tr(kind.label()));
            (text, item.path.to_string_lossy().into_owned())
        })
        .collect();
    let (response, included) = choose(mtm, &summary, &labels);
    let destination = if response == NSAlertSecondButtonReturn {
        Destination::Clipboard
    } else if response == NSAlertThirdButtonReturn {
        Destination::Notes
    } else {
        return Ok(None);
    };
    Ok(Some((destination, plan.confirm(&included)?)))
}

fn choose(mtm: MainThreadMarker, summary: &str, labels: &[(String, String)]) -> (isize, Vec<bool>) {
    const WIDTH: f64 = 540.0;
    const ROW: f64 = 28.0;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryEntitiesTitle)));
    alert.setInformativeText(&NSString::from_str(summary));
    let height = labels.len() as f64 * ROW;
    let frame = cg_rect(Rect::new(0.0, 0.0, WIDTH, height.min(9.0 * ROW) + 20.0));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    // Fit the longest literal, so even a long URL can be inspected in full.
    let mut width = WIDTH - 20.0;
    let mut checks = Vec::with_capacity(labels.len());
    for (i, (label, path)) in labels.iter().enumerate() {
        let title = NSString::from_str(label);
        // SAFETY: standard AppKit checkbox with no action or borrowed target.
        let check = unsafe { NSButton::checkboxWithTitle_target_action(&title, None, None, mtm) };
        check.setState(NSControlStateValueOn);
        check.setAccessibilityLabel(Some(&title));
        check.setToolTip(Some(&NSString::from_str(&format!("{label}\n{path}"))));
        check.sizeToFit();
        let size = check.frame().size;
        width = width.max(size.width + 12.0);
        check.setFrame(cg_rect(Rect::new(4.0, i as f64 * ROW + 3.0, size.width + 4.0, ROW - 6.0)));
        checks.push(check);
    }
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, width, height)));
    for check in &checks {
        rows.addSubview(check);
    }
    scroll.setDocumentView(Some(&rows));
    alert.setAccessoryView(Some(&scroll));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    for key in [Msg::HistoryEntitiesCopy, Msg::HistoryEntitiesNotes] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key))).setKeyEquivalent(&NSString::new());
    }
    let response = alert.runModal();
    (response, checks.iter().map(|check| check.state() == NSControlStateValueOn).collect())
}
