//! Modal review of one group at a time. No file operations in these dialogs.

use super::*;
use lumora_core::format::format_utc;
use lumora_core::history::duplicates::{Failure, Group, Plan, Report};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSPopUpButton, NSTextView,
};

const WIDTH: f64 = 480.0;
const ROW: f64 = 82.0;

pub enum Choice {
    Keep(usize),
    Skip,
    Cancel,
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
    let reason = if group.similar() { Msg::HistoryDuplicatesSimilar } else { Msg::HistoryDuplicatesExact };
    let protected = group.protected_count();
    let all_protected = protected == group.members().len();
    let rule = if all_protected {
        tr(Msg::HistoryDuplicatesAllProtected).to_owned()
    } else {
        trf(Msg::HistoryDuplicatesRule, &[&protected])
    };
    alert.setInformativeText(&NSString::from_str(&format!("{}\n{rule}", tr(reason))));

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
    let newest = group.newest_index();
    popup.addItemWithTitle(&NSString::from_str(&trf(Msg::HistoryDuplicatesNewest, &[&(newest + 1)])));
    for (i, member) in group.members().iter().enumerate() {
        let item = member.item();
        let y = i as f64 * ROW;
        if let Some(Some(image)) = thumbnails.get(i) {
            let (w, h) = lumora_capture::image::pixel_size(image);
            let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(w as f64, h as f64));
            let thumb = NSImageView::imageViewWithImage(&ns, mtm);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setFrame(cg_rect(Rect::new(0.0, y + 5.0, 102.0, ROW - 10.0)));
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
            field.setFrame(cg_rect(Rect::new(112.0, y + 10.0 + line as f64 * 21.0, WIDTH - 136.0, 20.0)));
            rows.addSubview(&field);
        }
    }
    popup.selectItemAtIndex(0);
    popup.setEnabled(!all_protected);
    panel.addSubview(&popup);
    alert.setAccessoryView(Some(&panel));
    if !all_protected {
        alert.window().setInitialFirstResponder(Some(&popup));
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryDuplicatesSkip)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryDuplicatesUse))).setEnabled(!all_protected);
    alert
        .addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)))
        .setKeyEquivalent(&NSString::from_str("\u{1b}"));
    let response = alert.runModal();
    if response == NSAlertSecondButtonReturn {
        match usize::try_from(popup.indexOfSelectedItem()) {
            Ok(0) => Choice::Keep(newest),
            Ok(i) if i <= group.members().len() => Choice::Keep(i - 1),
            _ => Choice::Cancel,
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

pub fn confirm(mtm: MainThreadMarker, plan: &Plan) -> bool {
    let count = plan.targets().count();
    let docs = plan.targets().filter(|item| item.document.is_some()).count();
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&trf(Msg::HistoryDuplicatesConfirm, &[&count])));
    alert.setInformativeText(&NSString::from_str(&trf(
        Msg::HistoryDuplicatesDetail,
        &[&plan.group_count(), &plan.protected_count(), &docs],
    )));
    let paths: Vec<_> = plan.targets().flat_map(HistoryItem::files).map(|path| path.display().to_string()).collect();
    list(mtm, &alert, &paths);
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    let accept = alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryMoveToTrash)));
    accept.setHasDestructiveAction(true);
    accept.setKeyEquivalent(&NSString::new());
    alert.runModal() == NSAlertSecondButtonReturn
}

pub fn message(mtm: MainThreadMarker, msg: Msg) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(msg)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
    alert.runModal();
}

pub fn result(mtm: MainThreadMarker, report: &Report, saved: bool) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&trf(
        Msg::HistoryDuplicatesResult,
        &[&report.moved, &report.failures.len()],
    )));
    if !saved {
        alert.setInformativeText(&NSString::from_str(tr(Msg::HistoryCleanupSaveFailed)));
    }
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
    alert.runModal();
}
