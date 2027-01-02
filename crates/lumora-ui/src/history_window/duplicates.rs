//! Modal review of one group at a time. No file operations in these dialogs.

use super::*;
use lumora_core::format::format_utc;
use lumora_core::history::duplicates::{CleanupBatch, Failure, Group, Plan, Report};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSPopUpButton, NSTextView,
};

const WIDTH: f64 = 480.0;
const ROW: f64 = 82.0;

pub enum Choice {
    Keep(usize),
    Checked(usize, Vec<bool>),
    Skip,
    Cancel,
}

fn suggestions(group: &Group) -> Vec<(usize, String)> {
    let mut options = Vec::new();
    let mut add = |key, index: usize| options.push((index, trf(key, &[&(index + 1)])));
    if group.visual_score().is_some() && group.members().iter().any(|m| m.item().favorite) {
        add(Msg::HistoryNearFavorite, group.favorite_first_index());
    }
    if let Some(evidence) = group.cleanup_evidence() {
        add(Msg::CleanupSharpest, evidence.sharpest);
    }
    add(Msg::HistoryDuplicatesNewest, group.newest_index());
    if group.visual_score().is_some() && group.cleanup_evidence().is_none() {
        add(Msg::HistoryNearLargest, group.largest_index());
    }
    options
}

fn guidance(group: &Group) -> String {
    let protected = group.protected_count();
    let visual = group.visual_score();
    let reason = match visual {
        Some(score) if group.cleanup_evidence().is_some() => {
            let evidence = group.cleanup_evidence().unwrap();
            if evidence.identical {
                tr(Msg::HistoryDuplicatesExact).to_owned()
            } else if let Some(ocr) = evidence.ocr {
                trf(Msg::CleanupScores, &[&score, &ocr])
            } else {
                trf(Msg::CleanupVisual, &[&score])
            }
        }
        Some(score) => trf(Msg::HistoryNearScore, &[&score]),
        None if group.similar() => tr(Msg::HistoryDuplicatesSimilar).to_owned(),
        None => tr(Msg::HistoryDuplicatesExact).to_owned(),
    };
    let rule = if protected == group.members().len() {
        tr(Msg::HistoryDuplicatesAllProtected).to_owned()
    } else if group.cleanup_evidence().is_some() {
        trf(Msg::CleanupRule, &[&protected])
    } else {
        let key = if visual.is_some() { Msg::HistoryNearRule } else { Msg::HistoryDuplicatesRule };
        trf(key, &[&protected])
    };
    format!("{reason}\n{rule}")
}

pub fn review(
    mtm: MainThreadMarker,
    group: &Group,
    number: usize,
    total: usize,
    thumbnails: &[Option<CFRetained<CGImage>>],
) -> Choice {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryDuplicatesGroup, &[&number, &total])));
    let visual = group.visual_score().is_some();
    let all_protected = group.protected_count() == group.members().len();
    alert.setInformativeText(&NSString::from_str(&guidance(group)));

    let height = ROW * group.members().len() as f64;
    let viewport = height.min(3.0 * ROW);
    let panel = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, viewport + 40.0)));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 40.0, WIDTH, viewport)));
    scroll.setHasVerticalScroller(true);
    let rows = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, height)));
    scroll.setDocumentView(Some(&rows));
    panel.addSubview(&scroll);

    let keep = NSString::from_str(tr(Msg::HistoryDuplicatesKeep));
    let label = NSTextField::labelWithString(&keep, mtm);
    label.setFrame(cg_rect(Rect::new(0.0, 6.0, 54.0, 20.0)));
    panel.addSubview(&label);
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        cg_rect(Rect::new(56.0, 2.0, WIDTH - 56.0, 28.0)),
        false,
    );
    popup.setAccessibilityLabel(Some(&keep));
    let mut keepers = Vec::new();
    for (index, label) in suggestions(group) {
        popup.addItemWithTitle(&NSString::from_str(&label));
        keepers.push(index);
    }
    let mut checks = Vec::new();
    let offset = if visual { 26.0 } else { 0.0 };
    for (i, member) in group.members().iter().enumerate() {
        let item = member.item();
        let y = i as f64 * ROW;
        if visual {
            let hint = trf(Msg::HistoryNearCheck, &[&(i + 1), &item.display_title()]);
            // SAFETY: a standard untargeted checkbox, initially off.
            let check = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::new(), None, None, mtm) };
            check.setState(NSControlStateValueOff);
            check.setFrame(cg_rect(Rect::new(0.0, y + 28.0, 24.0, 24.0)));
            check.setAccessibilityLabel(Some(&NSString::from_str(&hint)));
            check.setToolTip(Some(&NSString::from_str(&hint)));
            rows.addSubview(&check);
            checks.push((check, member.protected()));
        }
        if let Some(Some(image)) = thumbnails.get(i) {
            let (w, h) = lumora_capture::image::pixel_size(image);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
            let thumb = NSImageView::imageViewWithImage(&ns, mtm);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setFrame(cg_rect(Rect::new(offset, y + 5.0, 102.0, ROW - 10.0)));
            rows.addSubview(&thumb);
        }
        // Numbering also disambiguates identical names in different directories.
        let mut title = format!("{}. ", i + 1);
        for (active, msg) in [
            (member.protected(), Msg::HistoryDuplicatesProtected),
            (item.document.is_some(), Msg::HistoryDuplicatesEditable),
        ] {
            if active {
                title.push_str(tr(msg));
                title.push_str(" · ");
            }
        }
        title.push_str(&item.display_title());
        popup.addItemWithTitle(&NSString::from_str(&title));
        keepers.push(i);
        let meta = metadata(item, format_utc(item.created_at));
        let path = if item.details.note.is_empty() {
            item.path.display().to_string()
        } else {
            format!("{} · {}", item.details.note, item.path.display())
        };
        for (line, text) in [title, meta, path].into_iter().enumerate() {
            let text = NSString::from_str(&text);
            let field = NSTextField::labelWithString(&text, mtm);
            field.setToolTip(Some(&text));
            field.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
            if line > 0 {
                field.setFont(Some(&NSFont::systemFontOfSize(typography::CAPTION)));
                field.setTextColor(Some(&NSColor::secondaryLabelColor()));
            }
            field.setFrame(cg_rect(Rect::new(
                offset + 112.0,
                y + 10.0 + line as f64 * 21.0,
                WIDTH - 136.0 - offset,
                20.0,
            )));
            rows.addSubview(&field);
        }
    }
    popup.selectItemAtIndex(0);
    popup.setEnabled(!all_protected);
    let selected = {
        let popup = popup.clone();
        Rc::new(move || keepers.get(popup.indexOfSelectedItem() as usize).copied())
    };
    let sync = {
        let selected = selected.clone();
        let checks = checks.clone();
        move || {
            let keeper = selected();
            for (i, (check, protected)) in checks.iter().enumerate() {
                let enabled = !protected && keeper != Some(i);
                check.setEnabled(enabled);
                if !enabled {
                    check.setState(NSControlStateValueOff);
                }
            }
        }
    };
    sync();
    let target = ActionTarget::new(mtm, move |_| sync());
    // SAFETY: the popup target lives until the modal loop returns.
    unsafe {
        popup.setTarget(Some(&target));
        popup.setAction(Some(ActionTarget::action()));
    }
    panel.addSubview(&popup);
    alert.setAccessoryView(Some(&panel));
    if !all_protected {
        alert.window().setInitialFirstResponder(Some(&popup));
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryDuplicatesSkip)));
    let use_key = if visual { Msg::HistoryNearUse } else { Msg::HistoryDuplicatesUse };
    alert.addButtonWithTitle(&NSString::from_str(tr(use_key))).setEnabled(!all_protected);
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let response = alert.runModal();
    if response == NSAlertSecondButtonReturn {
        match selected() {
            Some(i) if visual => {
                Choice::Checked(i, checks.iter().map(|(b, _)| b.state() == NSControlStateValueOn).collect())
            }
            Some(i) => Choice::Keep(i),
            None => Choice::Cancel,
        }
    } else if response == NSAlertFirstButtonReturn {
        Choice::Skip
    } else {
        Choice::Cancel
    }
}

// Long batches must not truncate target paths or hide later errors.
pub(super) fn list(mtm: MainThreadMarker, alert: &NSAlert, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let frame = cg_rect(Rect::new(0.0, 0.0, WIDTH, 170.0));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    let text = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    text.setEditable(false);
    text.setSelectable(true);
    text.setRichText(false);
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    // SAFETY: only change the text view's own container on the main thread.
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    scroll.setDocumentView(Some(&text));
    text.setString(&NSString::from_str(&lines.join("\n")));
    alert.setAccessoryView(Some(&scroll));
}

pub fn confirm(mtm: MainThreadMarker, plan: &Plan, cleanup: bool) -> bool {
    let count = plan.targets().count();
    let docs = plan.targets().filter(|item| item.document.is_some()).count();
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryDuplicatesConfirm, &[&count])));
    let mut details = trf(Msg::HistoryDuplicatesDetail, &[&plan.group_count(), &plan.protected_count(), &docs]);
    if cleanup {
        details.push('\n');
        details.push_str(tr(Msg::CleanupUndoHint));
    }
    alert.setInformativeText(&NSString::from_str(&details));
    let paths: Vec<_> = plan.targets().flat_map(HistoryItem::files).map(|path| path.display().to_string()).collect();
    list(mtm, &alert, &paths);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let accept = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryMoveToTrash)));
    accept.setHasDestructiveAction(true);
    accept.setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub fn confirm_undo(mtm: MainThreadMarker, batch: &CleanupBatch) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::CleanupUndoTitle, &[&batch.count()])));
    alert.setInformativeText(&NSString::from_str(tr(Msg::CleanupUndoDetail)));
    let paths: Vec<_> = batch.items().flat_map(HistoryItem::files).map(|path| path.display().to_string()).collect();
    list(mtm, &alert, &paths);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::CleanupRestore))).setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub fn cleanup_result(mtm: MainThreadMarker, count: usize) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::CleanupMoved, &[&count])));
    alert.setInformativeText(&NSString::from_str(tr(Msg::CleanupUndoHint)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.addButtonWithTitle(&NSString::from_str(&trf(Msg::HistoryNearUndo, &[&count])));
    alert.runModal() == NSAlertSecondButtonReturn
}

pub fn message(mtm: MainThreadMarker, msg: Msg) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(msg)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.runModal();
}

pub fn result(mtm: MainThreadMarker, report: &Report, saved: bool, undo: usize) -> bool {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(
        Msg::HistoryDuplicatesResult,
        &[&report.moved, &report.failures.len()],
    )));
    let mut details = Vec::new();
    if undo != 0 {
        details.push(tr(Msg::HistoryNearRecovery));
    }
    if !saved {
        details.push(tr(Msg::HistoryCleanupSaveFailed));
    }
    alert.setInformativeText(&NSString::from_str(&details.join("\n")));
    let lines: Vec<_> = report
        .failures
        .iter()
        .map(|failure| {
            let (msg, path) = match failure {
                Failure::Changed(p) => (Msg::HistoryDuplicatesChanged, p),
                Failure::Trash(p) => (Msg::HistoryDuplicatesFailed, p),
                Failure::Document(p) => (Msg::HistoryDuplicatesPartial, p),
            };
            trf(msg, &[&path.display()])
        })
        .collect();
    list(mtm, &alert, &lines);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    if undo != 0 {
        alert.addButtonWithTitle(&NSString::from_str(&trf(Msg::HistoryNearUndo, &[&undo])));
    }
    alert.runModal() == NSAlertSecondButtonReturn && undo != 0
}

pub fn restored(mtm: MainThreadMarker, count: usize, total: usize, saved: bool) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryNearRestored, &[&count, &total])));
    if !saved {
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryCleanupSaveFailed)));
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.runModal();
}
