//! Batch export from Capture History. The queue outlives the history window.
//! Only the main thread advances it, and only one batch does I/O at a time.
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_core::export::{ExportFailure, ExportQueue, ExportSource};
use lumora_core::i18n::{tr, trf, Msg};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn, NSApplication, NSModalResponseOK, NSOpenPanel,
};
use objc2_foundation::NSString;

use crate::app::{on_main, App, Notice};
use crate::system;

fn summary(queue: &ExportQueue) -> String {
    trf(Msg::ExportSummary, &[&queue.saved(), &queue.failed().len(), &queue.cancelled()])
}

impl App {
    pub fn choose_export_folder(self: &Rc<Self>, skipped: usize, sources: Vec<ExportSource>) {
        if sources.is_empty() {
            self.notify(Notice::Warning(Msg::ExportNone), None);
            return;
        }
        NSApplication::sharedApplication(self.mtm).activate();
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setCanCreateDirectories(true);
        panel.setPrompt(Some(&NSString::from_str(tr(Msg::ExportPrompt))));
        panel.setMessage(Some(&NSString::from_str(&trf(Msg::ExportChoose, &[&sources.len(), &skipped]))));
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(folder) = panel.URL().and_then(|url| url.path()) else { return };
        self.exports.borrow_mut().enqueue(PathBuf::from(folder.to_string()), sources);
        self.notify(Notice::Success(Msg::ExportAdded), None);
        self.drive_exports();
    }

    pub fn update_export_progress(&self) {
        let queue = self.exports.borrow();
        if queue.is_idle() {
            self.status.set_export_title(tr(Msg::ExportQueue));
        } else {
            let (done, total) = queue.progress();
            self.status.set_export_title(&trf(Msg::ExportProgress, &[&done, &total]));
        }
    }

    fn drive_exports(self: &Rc<Self>) {
        self.update_export_progress();
        let Some(batch) = self.exports.borrow_mut().start_next() else { return };
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::Utility)).exec_async(
            move || {
                let mut last = Instant::now();
                let result = batch.run(|| {
                    // Thousands of small captures must not flood the main queue.
                    if last.elapsed() >= Duration::from_millis(150) {
                        last = Instant::now();
                        on_main(|app| app.update_export_progress());
                    }
                });
                on_main(move |app| {
                    let mut queue = app.exports.borrow_mut();
                    queue.finish(result);
                    if !queue.is_idle() {
                        drop(queue);
                        app.drive_exports();
                        return;
                    }
                    let notice = if !queue.failed().is_empty() {
                        Notice::Warning(Msg::ExportFailed)
                    } else if queue.cancelled() > 0 {
                        Notice::Warning(Msg::ExportDone)
                    } else {
                        Notice::Success(Msg::ExportDone)
                    };
                    let detail = summary(&queue);
                    drop(queue);
                    app.update_export_progress();
                    app.notify(notice, Some(detail));
                });
            },
        );
    }

    /// The menu title is live. The dialog shows a snapshot. Drop all borrows
    /// before entering the nested AppKit run loop so completions can arrive.
    pub fn manage_exports(self: &Rc<Self>) {
        NSApplication::sharedApplication(self.mtm).activate();
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str(tr(Msg::ExportQueue)));
        alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ResetPermissionClose)));
        let queue = self.exports.borrow();
        let running = !queue.is_idle();
        let (done, total) = queue.progress();
        let mut detail = if running {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportCancel))).setHasDestructiveAction(true);
            trf(Msg::ExportRunning, &[&done, &total])
        } else if total == 0 {
            tr(Msg::ExportEmpty).to_owned()
        } else {
            summary(&queue)
        };
        let retry = !running && !queue.failed().is_empty();
        if retry {
            let (source, reason) = &queue.failed()[0];
            let name = source.path().file_name().unwrap_or_default().to_string_lossy();
            let msg = match reason {
                ExportFailure::Source => Msg::ExportSourceFailed,
                ExportFailure::Destination => Msg::ExportDestinationFailed,
            };
            detail.push_str("\n\n");
            detail.push_str(&trf(msg, &[&name]));
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportRetry)));
        }
        let last = queue.last_output().map(PathBuf::from).filter(|_| !running);
        if last.is_some() {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportReveal)));
        }
        drop(queue);
        alert.setInformativeText(&NSString::from_str(&detail));
        let response = alert.runModal();
        if response == NSAlertSecondButtonReturn && running {
            self.exports.borrow_mut().cancel_remaining();
            self.update_export_progress();
        } else if response == NSAlertSecondButtonReturn && retry {
            let sources = self.exports.borrow().failed().iter().map(|(source, _)| source.clone()).collect();
            self.choose_export_folder(0, sources);
        } else if response == NSAlertSecondButtonReturn || response == NSAlertThirdButtonReturn {
            if let Some(path) = last {
                system::reveal_in_finder(&path);
            }
        }
    }
}
