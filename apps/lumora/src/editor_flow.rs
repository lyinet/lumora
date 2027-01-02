//! The annotation editor flow: open an editor for a capture, write its
//! exports back over the capture's file, and bring the Quick Access card
//! back (with the annotated image) when the editor closes.

use std::rc::Rc;

use lumora_core::annotate::template::{AnnotationTemplate, ImportCommit, TemplateLibrary, TEMPLATE_FILE};
use lumora_core::geometry::{Rect, Size};
use lumora_core::i18n::{tr, trf, Msg};
use lumora_ui::editor::EditorWindow;
use lumora_ui::events::{EditorAction, EditorImage};
use lumora_ui::quick_access::CardContent;
use lumora_ui::toast::ToastKind;
use lumora_ui::util::{choose_file_with_extensions, choose_save_path};

use crate::app::{on_main, App, Notice};

impl App {
    /// An explicit history choice only overrides the active tool in this editor.
    pub(crate) fn open_editor_with_template(self: &Rc<Self>, id: u64, template: Option<AnnotationTemplate>) {
        self.open_editor(id);
        if let Some(template) = template {
            let applied = self.editors.borrow().get(&id).is_some_and(|e| e.apply_history_template(template));
            if !applied {
                self.notify(Notice::Warning(Msg::HistoryAnnotateBusy), None);
            }
        }
    }

    /// Open (or focus) the editor for capture `id`.
    pub fn open_editor(self: &Rc<Self>, id: u64) {
        if let Some(e) = self.editors.borrow().get(&id) {
            e.focus();
            return;
        }
        self.hydrate_from_disk(id);
        // Re-editing starts from the original capture plus the saved
        // annotations (non-destructive); records without one (none today)
        // edit their current image.
        let info = self.captures.borrow().get(&id).and_then(|r| {
            if r.video {
                return None;
            }
            let name = r.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match &r.editable {
                Some(ed) => Some((ed.original.clone(), ed.scale, ed.document.clone(), ed.beautify.clone(), name)),
                None => Some((r.image.clone()?, r.scale, None, None, name)),
            }
        });
        let Some((image, scale, document, beautify, name)) = info else { return };
        let beautify = beautify.unwrap_or_else(|| self.settings.borrow().beautify.clone());
        let templates = self
            .settings_path
            .as_ref()
            .and_then(|path| TemplateLibrary::load(&path.with_file_name(TEMPLATE_FILE), tr(Msg::TemplateMine)).ok())
            .unwrap_or_default();
        let editor =
            EditorWindow::show(self.mtm, id, image, scale, &name, beautify, document, templates, self.sink.clone());
        editor.set_ai_enabled(self.settings.borrow().ai.enabled);
        self.editors.borrow_mut().insert(id, editor);
    }

    pub fn on_editor(self: &Rc<Self>, id: u64, action: EditorAction) {
        match action {
            EditorAction::StoreTemplates { previous, updated } => self.store_templates(previous, updated, Some(id)),
            EditorAction::StoreTemplateUsage { previous, updated } => self.store_templates(previous, updated, None),
            EditorAction::ExportTemplates { library } => self.export_templates(library),
            EditorAction::ImportTemplates { previous, origin } => self.import_templates(id, previous, origin),
            EditorAction::Copied(_) => self.notify(Notice::Success(Msg::ToastCopied), None),
            EditorAction::ExportReview(review) => self.export_review(review),
            EditorAction::AnnotationVersions { origin, revision } => self.annotation_versions(id, origin, revision),
            EditorAction::Save(img) => self.write_annotated(id, *img, true),
            EditorAction::AiWrite(req) => self.on_ai_write(id, *req),
            EditorAction::AiCancel(request) => self.on_ai_cancel(id, request),
            EditorAction::OpenAiSettings => self.open_ai_settings(),
            EditorAction::SmartRedact(req) => self.on_smart_redact(id, *req),
            EditorAction::Closed(img) => {
                self.cancel_ai(id);
                if let Some(img) = img {
                    self.write_annotated(id, *img, false);
                }
                // Queued event: the window has finished closing by now.
                let editor = self.editors.borrow_mut().remove(&id);
                drop(editor);
                self.show_card_again(id);
            }
        }
    }

    // Only explicit edits have a source window for save feedback. Usage and
    // sort changes never raise a sheet in the middle of drawing.
    fn store_templates(
        self: &Rc<Self>,
        previous: TemplateLibrary,
        updated: TemplateLibrary,
        source_window: Option<u64>,
    ) {
        let Some(path) = self.settings_path.as_ref().map(|p| p.with_file_name(TEMPLATE_FILE)) else {
            self.notify(Notice::Error(Msg::TemplateStoreFailed), None);
            return;
        };
        let Ok(current) = previous.reload_for_edit(&path, tr(Msg::TemplateMine)) else {
            self.notify(Notice::Error(Msg::TemplateStoreFailed), None);
            return;
        };
        // A menu command can reach the app after another editor has saved.
        let stale = current != previous;
        let stored = !stale && updated.store(&path).is_ok();
        let saved = if stored { &updated } else { &current };
        for editor in self.editors.borrow().values() {
            editor.set_annotation_templates(saved.clone());
        }
        if let (true, Some(id)) = (stale, source_window) {
            if let Some(editor) = self.editors.borrow().get(&id) {
                editor.show_stale_template_alert();
            }
        } else if stored {
            if source_window.is_some() {
                let message = if updated.entries().len() < previous.entries().len() {
                    Msg::TemplateRemoved
                } else if updated.default_index() != previous.default_index() {
                    match updated.default_index() {
                        Some(_) => Msg::TemplateDefaultSet,
                        None => Msg::TemplateDefaultCleared,
                    }
                } else {
                    Msg::TemplateSaved
                };
                self.notify(Notice::Success(message), None);
            }
        } else {
            self.notify(Notice::Error(Msg::TemplateStoreFailed), None);
        }
    }

    fn export_review(&self, review: lumora_core::annotate::review::Review) {
        let language = lumora_core::i18n::language();
        let dir = self.settings.borrow().save_folder(&self.home);
        let Some(path) = choose_save_path(self.mtm, &dir, Msg::ReviewFile.text(language), "md") else { return };
        crate::doc_flow::document_queue().exec_async(move || {
            let saved = review.export(&path, language).is_ok();
            on_main(move |app| {
                let notice = if saved { Notice::Success(Msg::ReviewExported) } else { Notice::Error(Msg::ReviewFailed) };
                app.notify(notice, None);
            });
        });
    }

    fn export_templates(self: &Rc<Self>, library: TemplateLibrary) {
        if library.entries().is_empty() {
            self.notify(Notice::Warning(Msg::TemplateExportEmpty), None);
            return;
        }
        let directory = self.settings_path.as_deref().and_then(|p| p.parent()).unwrap_or(self.home.as_path());
        let Some(path) = choose_save_path(self.mtm, directory, "lumora-annotation-templates.json", "json") else {
            return;
        };
        // A portable file has no usage history and cannot replace local settings.
        if self
            .settings_path
            .as_ref()
            .is_some_and(|p| Self::is_local_template_file(&path, &p.with_file_name(TEMPLATE_FILE)))
        {
            self.notify(Notice::Error(Msg::TemplateExportLocalFile), None);
            return;
        }
        match library.export_json(&path) {
            Ok(()) => {
                self.notify_text(ToastKind::Success, tr(Msg::TemplateExported), Some(&path.display().to_string()))
            }
            Err(e) => self.notify_text(ToastKind::Error, tr(Msg::TemplateExportFailed), Some(&e.to_string())),
        }
    }

    // A file panel can return a different spelling of the same path on macOS.
    fn is_local_template_file(selected: &std::path::Path, local: &std::path::Path) -> bool {
        selected == local || matches!((selected.canonicalize(), local.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }

    fn import_templates(self: &Rc<Self>, id: u64, previous: TemplateLibrary, origin: std::sync::Arc<()>) {
        if !self.editors.borrow().get(&id).is_some_and(|e| e.check_template_import(&origin, &previous)) {
            return;
        }
        // The panel runs a nested event loop. Do not hold the editors borrow across it.
        let Some(source) = choose_file_with_extensions(self.mtm, &["json"]) else { return };
        let Some(path) = self.settings_path.as_ref().map(|p| p.with_file_name(TEMPLATE_FILE)) else {
            self.notify(Notice::Error(Msg::TemplateImportFailed), None);
            return;
        };
        let preview = {
            let editors = self.editors.borrow();
            let Some(sender) = editors.get(&id) else { return };
            if !sender.check_template_import(&origin, &previous) {
                return;
            }
            if Self::is_local_template_file(&source, &path) {
                sender.show_template_import_failure();
                return;
            }
            match previous.preview_import(&source) {
                Ok(preview) if preview.is_empty() => {
                    self.notify(Notice::Warning(Msg::TemplateImportEmpty), None);
                    return;
                }
                Ok(preview) => preview,
                Err(_) => {
                    sender.show_template_import_failure();
                    return;
                }
            }
        };
        // The confirmation dialog can also dispatch edits or close the window.
        let Some(choice) = lumora_ui::editor::template_import::choose(self.mtm, &preview) else { return };
        let editors = self.editors.borrow();
        let Some(sender) = editors.get(&id) else { return };
        if !sender.check_template_import(&origin, &previous) {
            return;
        }
        match preview.commit(choice, &path, tr(Msg::TemplateMine)) {
            Ok(ImportCommit::Stale(current)) => {
                for editor in editors.values() {
                    editor.set_annotation_templates(current.clone());
                }
                sender.show_stale_template_alert();
            }
            Ok(ImportCommit::Applied { library, imported, skipped }) => {
                if imported != 0 {
                    for editor in editors.values() {
                        editor.set_annotation_templates(library.clone());
                    }
                }
                let title = trf(Msg::TemplateImported, &[&imported, &skipped]);
                self.notify_text(ToastKind::Success, &title, None);
            }
            Err(_) => sender.show_template_import_failure(),
        }
    }

    /// Replace the capture's image and rewrite its file (and its `.lumora`
    /// document) in the background.
    fn write_annotated(self: &Rc<Self>, id: u64, img: EditorImage, notify: bool) {
        let (file, job, source) = {
            let mut caps = self.captures.borrow_mut();
            let Some(rec) = caps.get_mut(&id) else { return };
            let (pw, ph) = lumora_capture::image::pixel_size(&img.image);
            rec.frame =
                Rect { origin: rec.frame.origin, size: Size::new(pw as f64 / img.scale, ph as f64 / img.scale) };
            rec.image = Some(img.image.clone());
            rec.scale = img.scale;
            if let Some(ed) = rec.editable.as_mut() {
                ed.document = Some(img.document);
                ed.beautify = Some(img.beautify.clone());
            }
            (rec.file.clone(), self.doc_job(rec), rec.source.clone())
        };
        let image = img.image;
        let scale = img.scale;
        // The record keeps the plain annotated image (card, pin); re-editing
        // starts from the original + document; only the file gets the
        // beautified version, in the editor's style.
        let style = img.beautify;
        crate::doc_flow::document_queue().exec_async(move || {
            if job.is_some_and(|job| !job.write_queued()) {
                return;
            }
            let image = lumora_capture::beautify_render::beautify_for_export(image, &style, scale);
            let result = lumora_capture::image::write_png(&image, &file, scale);
            let source = source.and_then(|s| s.for_image(&file));
            on_main(move |app| match result {
                Ok(()) => {
                    log::info!("saved annotated {}", file.display());
                    app.history_note_with_source(file.clone(), source);
                    if notify {
                        app.notify(Notice::Success(Msg::ToastSaved), None);
                    }
                }
                Err(e) => {
                    log::error!("{e}");
                    app.notify(Notice::Error(Msg::ToastSaveFailed), Some(crate::capture_flow::error_text(&e)));
                }
            });
        });
    }

    /// After editing, show the (annotated) capture's card again. The record
    /// moves to a fresh id so the old card's exit animation can't collide
    /// with the new card.
    fn show_card_again(self: &Rc<Self>, id: u64) {
        if !self.settings.borrow().general.show_quick_access {
            self.captures.borrow_mut().remove(&id);
            return;
        }
        let Some(rec) = self.captures.borrow_mut().remove(&id) else { return };
        let new_id = self.next_id();
        let content = CardContent {
            id: new_id,
            image: rec.image.clone(),
            point_size: Size::new(rec.frame.width(), rec.frame.height()),
            file: rec.file.clone(),
            video_duration: None,
            tutorial: false,
        };
        self.captures.borrow_mut().insert(new_id, rec);
        self.quick.push(content);
    }
}
