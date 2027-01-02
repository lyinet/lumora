//! Confirm a validated, frozen index. Only counts enter the dialog.
use super::*;
use lumora_core::history::backup::{Preview, Strategy};
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSAlertThirdButtonReturn};

fn preview_text(info: Preview) -> String {
    trf(
        Msg::HistoryRestorePreview,
        &[&info.current, &info.incoming, &info.conflicts, &(info.incoming - info.conflicts)],
    )
}

pub fn choose(mtm: MainThreadMarker, info: Preview) -> Option<Strategy> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(tr(Msg::HistoryRestore)));
    alert.setInformativeText(&NSString::from_str(&preview_text(info)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRestoreMerge)));
    alert.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRestoreReplace))).setHasDestructiveAction(true);
    match alert.runModal() {
        response if response == NSAlertSecondButtonReturn => Some(Strategy::Merge),
        response if response == NSAlertThirdButtonReturn => {
            let confirm = NSAlert::new(mtm);
            confirm.setAlertStyle(NSAlertStyle::Warning);
            confirm.setMessageText(&NSString::from_str(tr(Msg::HistoryRestoreConfirm)));
            confirm.setInformativeText(&NSString::from_str(&trf(
                Msg::HistoryRestoreReplaceDetail,
                &[&info.current, &info.incoming],
            )));
            confirm.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryCancel)));
            let replace = confirm.addButtonWithTitle(&NSString::from_str(tr(Msg::HistoryRestoreOverwrite)));
            replace.setHasDestructiveAction(true);
            replace.setKeyEquivalent(&NSString::new());
            (confirm.runModal() == NSAlertSecondButtonReturn).then_some(Strategy::Replace)
        }
        _ => None,
    }
}
