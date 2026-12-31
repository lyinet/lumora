//! Batch export from Capture History. The queue outlives the history window.
//! Only the main thread advances it, and only one batch does I/O at a time.
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_core::export::{ExportFailure, ExportQueue, ExportSource, ManifestOutcome};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_core::Rect;
use lumora_ui::util::cg_rect;
use objc2::MainThreadOnly;
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn, NSApplication, NSAutoresizingMaskOptions,
    NSModalResponseOK, NSOpenPanel, NSScrollView, NSTextView,
};
use objc2_foundation::NSString;

use crate::app::{on_main, App, Notice};
use crate::system;

fn summary(queue: &ExportQueue) -> String {
    trf(Msg::ExportSummary, &[&queue.saved(), &queue.failed().len(), &queue.cancelled()])
}

fn completion_notice(queue: &ExportQueue) -> Notice {
    if queue.manifests().iter().any(|m| matches!(m, ManifestOutcome::Failed(_))) {
        Notice::Warning(Msg::ExportManifestWarning)
    } else if !queue.failed().is_empty() {
        Notice::Warning(Msg::ExportFailed)
    } else if queue.cancelled() > 0 || queue.manifests().contains(&ManifestOutcome::Cancelled) {
        Notice::Warning(Msg::ExportCancelled)
    } else {
        Notice::Success(Msg::ExportDone)
    }
}

/// Paths disambiguate same-named captures. Only show them in this on-demand
/// dialog, never in the toast (which also goes to the application log).
fn export_report(queue: &ExportQueue) -> String {
    // A file name may contain line breaks. Keep each report entry distinct.
    let display = |path: &Path| path.to_string_lossy().replace(['\r', '\n'], " ");
    let mut lines = Vec::new();
    for (source, reason) in queue.failed() {
        let msg = match reason {
            ExportFailure::Source => Msg::ExportSourceFailed,
            ExportFailure::Destination => Msg::ExportDestinationFailed,
        };
        lines.push(trf(msg, &[&display(source.path())]));
    }
    for outcome in queue.manifests() {
        lines.push(match outcome {
            ManifestOutcome::Saved(path) => trf(Msg::ExportManifestSaved, &[&display(path)]),
            ManifestOutcome::Failed(folder) => trf(Msg::ExportManifestFailed, &[&display(folder)]),
            ManifestOutcome::Cancelled => tr(Msg::ExportManifestCancelled).to_owned(),
        });
    }
    lines.join("\n\n")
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
                    let notice = completion_notice(&queue);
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
        let detail = if running {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportCancel))).setHasDestructiveAction(true);
            trf(Msg::ExportRunning, &[&done, &total])
        } else if total == 0 {
            tr(Msg::ExportEmpty).to_owned()
        } else {
            summary(&queue)
        };
        let retry = !running && !queue.failed().is_empty();
        if retry {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportRetry)));
        }
        let last = queue.last_output().map(PathBuf::from).filter(|_| !running);
        if last.is_some() {
            alert.addButtonWithTitle(&NSString::from_str(tr(Msg::ExportReveal)));
        }
        let report = (!running).then(|| export_report(&queue));
        drop(queue);
        if let Some(report) = report.filter(|s| !s.is_empty()) {
            let frame = cg_rect(Rect::new(0.0, 0.0, 440.0, 180.0));
            let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(self.mtm), frame);
            scroll.setHasVerticalScroller(true);
            let text = NSTextView::initWithFrame(NSTextView::alloc(self.mtm), frame);
            text.setEditable(false);
            text.setSelectable(true);
            text.setRichText(false);
            text.setVerticallyResizable(true);
            text.setHorizontallyResizable(false);
            text.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
            if let Some(container) = unsafe { text.textContainer() } {
                container.setWidthTracksTextView(true);
            }
            scroll.setDocumentView(Some(&text));
            text.setString(&NSString::from_str(&report));
            alert.setAccessoryView(Some(&scroll));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use lumora_core::history::{FileMeta, HistoryItem, ItemKind};
    use std::fs;

    #[test]
    fn queue_report_distinguishes_same_named_failures_and_keeps_paths_out_of_summary() {
        let root = std::env::temp_dir().join(format!("lumora-queue-report-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let saved = root.join("saved.png");
        fs::write(&saved, b"synthetic").unwrap();
        let meta = FileMeta::of(&saved).unwrap();
        let source = |path| {
            let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
            item.ocr_text = Some("synthetic OCR".into());
            ExportSource::from_item(&item).unwrap()
        };
        let first = root.join("one/missing.png");
        let second = root.join("two/missing.png");
        let mut queue = ExportQueue::default();
        queue.enqueue(root.clone(), vec![source(first.clone()), source(second.clone()), source(saved.clone())]);
        queue.enqueue(root.join("absent"), vec![source(saved.clone())]);
        while let Some(batch) = queue.start_next() {
            queue.finish(batch.run(|| {}));
        }
        let report = export_report(&queue);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(queue.progress(), (4, 4));
        assert_eq!(completion_notice(&queue), Notice::Warning(Msg::ExportFailed));
        let expected = [
            trf(Msg::ExportSourceFailed, &[&first.display()]),
            trf(Msg::ExportSourceFailed, &[&second.display()]),
            trf(Msg::ExportDestinationFailed, &[&saved.display()]),
            trf(Msg::ExportManifestSaved, &[&root.join("Lumora Export.json").display()]),
        ];
        assert_eq!(report, expected.join("\n\n"));
        assert!(!report.contains("synthetic OCR"));
        assert_eq!(summary(&queue), trf(Msg::ExportSummary, &[&1, &3, &0]));
    }
}
