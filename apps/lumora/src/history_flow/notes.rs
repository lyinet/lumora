//! One export reservation spans the tag picker, source checks, confirmation,
//! destination picker and write. Never borrow history across a modal panel.
use super::{on_main, utility, App, Notice};
use lumora_core::history::{NotePreview, TaggedNotes};
use lumora_core::i18n::{language, tr, trf, Msg};
use lumora_ui::history_window::notes;

impl App {
    pub(super) fn history_export_notes(&self) {
        let (snapshot, revision, request) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.pending_preferences != 0 || h.refresh_running || h.cleanup_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryArchiveBusy), None);
                return;
            }
            let Some(request) = h.begin_ocr_export() else {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryPackageBusy), None);
                return;
            };
            (h.snapshot.clone(), h.snapshot_revision, request)
        };
        let tags = TaggedNotes::tags(&snapshot);
        if tags.is_empty() {
            self.history.borrow_mut().finish_ocr_export(request);
            self.notify(Notice::Warning(Msg::HistoryNotesNoTags), None);
            return;
        }
        let Some(selected) = notes::choose(self.mtm, &tags) else {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        };
        if !self.notes_current(request, revision) {
            return;
        }
        let selection = match TaggedNotes::select(&snapshot, selected) {
            Ok(selection) => selection,
            Err(msg) => {
                self.history.borrow_mut().finish_ocr_export(request);
                self.notify(Notice::Warning(msg), None);
                return;
            }
        };
        utility().exec_async(move || {
            let preview = selection.preview();
            on_main(move |app| app.review_notes(request, revision, preview));
        });
    }

    fn notes_current(&self, request: u64, revision: u64) -> bool {
        let mut h = self.history.borrow_mut();
        if h.window.is_some()
            && h.ocr_export_request == request
            && h.pending_ocr_export == Some(request)
            && h.snapshot_revision == revision
            && h.pending_preferences == 0
            && !h.cleanup_running
            && !h.refresh_running
        {
            return true;
        }
        let active = h.finish_ocr_export(request);
        drop(h);
        if active {
            self.notify(Notice::Warning(Msg::HistoryNotesChanged), None);
        }
        false
    }

    fn review_notes(&self, request: u64, revision: u64, preview: NotePreview) {
        if !self.notes_current(request, revision) {
            return;
        }
        let lang = language();
        if !notes::confirm(self.mtm, &preview) || preview.saved() == 0 {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        }
        if !self.notes_current(request, revision) {
            return;
        }
        let Some(folder) =
            lumora_ui::util::choose_export_directory(self.mtm, tr(Msg::HistoryNotesChoose), tr(Msg::ExportPrompt))
        else {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        };
        if !self.notes_current(request, revision) {
            return;
        }
        utility().exec_async(move || {
            let result = preview.write(&folder, lang);
            let counts = (preview.saved(), preview.groups().len(), preview.skipped());
            on_main(move |app| {
                if !app.history.borrow_mut().finish_ocr_export(request) {
                    return;
                }
                match result {
                    Ok(folder) => {
                        let detail = trf(Msg::HistoryNotesSummary, &[&folder, &counts.0, &counts.1, &counts.2]);
                        app.notify(Notice::Success(Msg::HistoryNotesSaved), Some(detail));
                    }
                    Err(msg) => app.notify(Notice::Error(msg), None),
                }
            });
        });
    }
}
