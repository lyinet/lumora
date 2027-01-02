//! Preview and per-file results for templates assigned from Capture History.
use super::*;
use lumora_core::annotate::template::TemplateLibrary;
use lumora_core::history::annotation::{Change, CheckedAnnotations, Outcome, Report, TemplatePlan};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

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
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryBatchReview)));
    if alert.runModal() != NSAlertSecondButtonReturn {
        return None;
    }
    options.get(usize::try_from(popup.indexOfSelectedItem()).ok()?).map(|(_, value)| *value)
}

pub enum Choice {
    Previous,
    Next,
    Confirm,
    Cancel,
}

fn outcome_label(status: Outcome, restoring: bool) -> Msg {
    match status {
        Outcome::Applied if restoring => Msg::HistoryBatchRestored,
        Outcome::Applied => Msg::HistoryBatchApplied,
        Outcome::Unchanged => Msg::HistoryBatchUnchanged,
        Outcome::Changed => Msg::HistoryBatchChanged,
        Outcome::Missing => Msg::HistoryBatchMissing,
        Outcome::Recording => Msg::HistoryBatchRecording,
        Outcome::Decode => Msg::HistoryBatchDecode,
        Outcome::UndoBlocked => Msg::HistoryBatchUndoBlocked,
        Outcome::SaveFailed => Msg::HistoryBatchSaveFailed,
    }
}

fn style_label(style: Option<AnnotationTemplate>) -> String {
    let Some(style) = style else { return tr(Msg::HistoryBatchNoStyle).to_owned() };
    let name = AnnotationTemplate::presets()
        .into_iter()
        .find_map(|(key, value)| (style == value).then_some(key))
        .unwrap_or_else(|| crate::editor::tool_tip(style.tool()));
    let size = trf(Msg::TemplateSizeOpacity, &[&style.size_points(), &style.opacity()]);
    format!("{} · {size} · {}", tr(name), style.color().hex())
}

fn change_lines(number: usize, change: &Change) -> [String; 3] {
    let path = change.path().to_string_lossy().replace(char::is_control, " ");
    let current = trf(Msg::HistoryBatchBefore, &[&style_label(change.before())]);
    let next = match change.skip() {
        Some(reason) => tr(outcome_label(reason, false)).to_owned(),
        None => trf(Msg::HistoryBatchAfter, &[&style_label(change.after())]),
    };
    [format!("{number}. {path}"), current, next]
}

pub fn review(
    mtm: MainThreadMarker,
    plan: &TemplatePlan,
    start: usize,
    images: &[Option<CFRetained<CGImage>>],
) -> Choice {
    const WIDTH: f64 = 570.;
    const ROW: f64 = 104.;
    let end = start + images.len();
    let total = plan.changes().len();
    let title = trf(Msg::HistoryBatchRange, &[&(start + 1), &end, &total]);
    let help = if plan.restoring() { Msg::HistoryBatchUndoHelp } else { Msg::HistoryBatchReviewHelp };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&title));
    alert.setInformativeText(&NSString::from_str(tr(help)));
    let height = ROW * images.len() as f64;
    let scroll =
        NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0., 0., WIDTH, height.min(3. * ROW))));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0., 0., WIDTH - 20., height)));
    scroll.setDocumentView(Some(&rows));
    for (i, (change, image)) in plan.changes()[start..end].iter().zip(images).enumerate() {
        let y = i as f64 * ROW;
        let lines = change_lines(start + i + 1, change);
        if let Some(image) = image {
            let (w, h) = lumora_capture::image::pixel_size(image);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
            let thumb = NSImageView::imageViewWithImage(&ns, mtm);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setFrame(cg_rect(Rect::new(0., y + 4., 136., ROW - 8.)));
            thumb.setAccessibilityLabel(Some(&NSString::from_str(&lines[0])));
            rows.addSubview(&thumb);
        }
        for (line, text) in lines.iter().enumerate() {
            let frame = Rect::new(146., y + 12. + line as f64 * 26., WIDTH - 170., 22.);
            let label = super::image_controls::label(mtm, &rows, frame, text);
            if line > 0 {
                label.setFont(Some(&NSFont::systemFontOfSize(typography::CAPTION)));
            }
        }
    }
    alert.setAccessoryView(Some(&scroll));
    let action = if end < total {
        Msg::LayersNext
    } else if plan.restoring() {
        Msg::HistoryBatchUndoConfirm
    } else {
        Msg::HistoryBatchApply
    };
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(action)));
    if start != 0 {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::LayersPrevious)));
    }
    let response = alert.runModal();
    if response == NSAlertSecondButtonReturn {
        if end < total {
            Choice::Next
        } else {
            Choice::Confirm
        }
    } else if start != 0 && response == NSAlertThirdButtonReturn {
        Choice::Previous
    } else {
        Choice::Cancel
    }
}

fn summary(report: &Report) -> (String, Vec<String>) {
    let applied = report.count(Outcome::Applied);
    let unchanged = report.count(Outcome::Unchanged);
    let failed = report.rows.len() - applied - unchanged;
    let title = if report.restoring {
        trf(Msg::HistoryBatchUndoSummary, &[&applied, &(report.rows.len() - applied)])
    } else {
        trf(Msg::HistoryBatchSummary, &[&applied, &unchanged, &failed])
    };
    let rows = report
        .rows
        .iter()
        .map(|(path, status)| {
            let label = outcome_label(*status, report.restoring);
            format!("{} · {}", tr(label), path.to_string_lossy().replace(char::is_control, " "))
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
