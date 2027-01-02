//! Native controls for choosing a version and inspecting both images.
use super::super::{flatten_document, State};
use super::Choice;
use crate::util::cg_rect;
use lumora_core::annotate::Document;
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, Msg};
use objc2::{AnyThread, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAlertThirdButtonReturn, NSImage, NSImageScaling, NSImageView,
    NSPopUpButton, NSTextField, NSView,
};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGImage;
use objc2_foundation::NSString;

pub(super) fn pick(state: &State, rows: &[String], selected: usize) -> Option<usize> {
    let mtm = state.mtm;
    let alert = NSAlert::new(mtm);
    let title = NSString::from_str(tr(Msg::VersionsTitle));
    alert.setMessageText(&title);
    alert.setInformativeText(&NSString::from_str(tr(Msg::VersionsHelp)));
    let list =
        NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), cg_rect(Rect::new(0., 0., 510., 30.)), false);
    for row in rows {
        list.addItemWithTitle(&NSString::from_str(row));
    }
    list.selectItemAtIndex(selected as isize);
    list.setAccessibilityLabel(Some(&title));
    alert.setAccessoryView(Some(&list));
    alert.window().setInitialFirstResponder(Some(&list));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::VersionsCompare)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    if alert.runModal() != NSAlertFirstButtonReturn {
        return None;
    }
    usize::try_from(list.indexOfSelectedItem()).ok().filter(|&i| i < rows.len())
}

pub(super) fn compare(state: &State, label: &str, saved: &Document, matches: bool) -> Result<Choice, Msg> {
    let mtm = state.mtm;
    let rendered = flatten_document(&state.base, state.scale, saved).ok_or(Msg::VersionsFailed)?;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(label));
    let help = if matches { Msg::VersionsMatch } else { Msg::VersionsWarning };
    alert.setInformativeText(&NSString::from_str(tr(help)));
    let pair = NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0., 0., 652., 268.)));
    let side = |x: f64, title: Msg, image: &CGImage| {
        let caption = NSString::from_str(tr(title));
        let text = NSTextField::labelWithString(&caption, mtm);
        text.setFrame(cg_rect(Rect::new(x, 244., 320., 22.)));
        let size = CGSize::new(CGImage::width(Some(image)) as f64, CGImage::height(Some(image)) as f64);
        let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, size);
        let view = NSImageView::imageViewWithImage(&ns, mtm);
        view.setFrame(cg_rect(Rect::new(x, 0., 320., 240.)));
        view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        view.setAccessibilityLabel(Some(&caption));
        pair.addSubview(&text);
        pair.addSubview(&view);
    };
    side(0., Msg::VersionsOriginal, &state.base);
    side(332., Msg::VersionsAnnotated, &rendered);
    alert.setAccessoryView(Some(&pair));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::VersionsBack)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    if !matches {
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::VersionsRestore))).setKeyEquivalent(&NSString::new());
    }
    let choice = alert.runModal();
    Ok(if choice == NSAlertFirstButtonReturn {
        Choice::Back
    } else if !matches && choice == NSAlertThirdButtonReturn {
        Choice::Restore
    } else {
        Choice::Cancel
    })
}
