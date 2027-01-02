//! One scrollable, grouped preview. A row copy returns to the same result.
use super::*;
use lumora_core::history::ocr_entities::Workbench;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn};

#[derive(Clone, Copy)]
pub enum Action {
    Close,
    Copy(usize),
    CopyAll,
    Save,
}

pub fn review(mtm: MainThreadMarker, panel: &Workbench, copied: Option<usize>) -> Action {
    let name = panel.source().file_name_lossy().replace(char::is_control, " ");
    let title = trf(Msg::WorkbenchTitle, &[&name]);
    let mut help = trf(Msg::WorkbenchHelp, &[&panel.rows().len()]);
    if let Some(index) = copied {
        help.push('\n');
        help.push_str(&trf(Msg::WorkbenchCopied, &[&(index + 1)]));
    }
    let mut previous = None;
    let rows: Vec<_> = panel
        .rows()
        .iter()
        .map(|(kind, value)| {
            let heading = (previous != Some(*kind)).then(|| tr(kind.label()));
            previous = Some(*kind);
            (heading, value.as_str())
        })
        .collect();
    show(mtm, &title, &help, &rows, copied)
}

fn show(
    mtm: MainThreadMarker,
    title: &str,
    help: &str,
    rows: &[(Option<&str>, &str)],
    copied: Option<usize>,
) -> Action {
    const WIDTH: f64 = 580.0;
    const TEXT: f64 = WIDTH - 116.0;
    const HEIGHT: f64 = 300.0;
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(help));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, WIDTH, HEIGHT)));
    scroll.setHasVerticalScroller(true);
    let grid = FlippedView::new(mtm, cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, HEIGHT)));
    let choice = Rc::new(Cell::new(None));
    let mut targets = Vec::with_capacity(rows.len());
    let mut focus = None;
    let mut y = 0.0;
    for (i, &(heading, text)) in rows.iter().enumerate() {
        if let Some(heading) = heading {
            let label = NSTextField::labelWithString(&NSString::from_str(heading), mtm);
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label.setFrame(cg_rect(Rect::new(0.0, y + 6.0, TEXT, 22.0)));
            grid.addSubview(&label);
            y += 30.0;
        }
        let value = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
        value.setLineBreakMode(NSLineBreakMode::ByCharWrapping);
        let bounds = cg_rect(Rect::new(0.0, 0.0, TEXT, 2_000_000.0));
        let height = value.cell().map_or(20.0, |cell| cell.cellSizeForBounds(bounds).height.ceil()).max(20.0);
        value.setFrame(cg_rect(Rect::new(6.0, y + 5.0, TEXT, height)));
        grid.addSubview(&value);
        let pending = choice.clone();
        let target = ActionTarget::new(mtm, move |_| {
            pending.set(Some(i));
            NSApplication::sharedApplication(mtm).stopModal();
        });
        // SAFETY: targets are retained through runModal, on the main thread.
        let button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryTranslateCopy)),
                Some(&target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        let frame = cg_rect(Rect::new(TEXT + 12.0, y, 82.0, 30.0));
        button.setFrame(frame);
        let description = NSString::from_str(&trf(Msg::WorkbenchCopyItem, &[&(i + 1)]));
        button.setAccessibilityLabel(Some(&description));
        button.setToolTip(Some(&description));
        grid.addSubview(&button);
        targets.push(target);
        if copied == Some(i) {
            focus = Some(frame);
        }
        y += height + 12.0;
    }
    grid.setFrame(cg_rect(Rect::new(0.0, 0.0, WIDTH - 20.0, y.max(HEIGHT))));
    scroll.setDocumentView(Some(&grid));
    alert.setAccessoryView(Some(&scroll));
    if let Some(frame) = focus {
        grid.scrollRectToVisible(frame);
    }
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryTranslateClose)));
    for key in [Msg::WorkbenchCopyAll, Msg::WorkbenchSave] {
        alert.addButtonWithTitle(&NSString::from_str(tr(key))).setKeyEquivalent(&NSString::new());
    }
    let response = alert.runModal();
    if let Some(index) = choice.get() {
        Action::Copy(index)
    } else if response == NSAlertSecondButtonReturn {
        Action::CopyAll
    } else if response == NSAlertThirdButtonReturn {
        Action::Save
    } else {
        Action::Close
    }
}
