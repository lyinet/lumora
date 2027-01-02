//! Screenshot flows: area / window (via the overlay) and fullscreen.
//!
//! Area capture freezes every display first (one `SCScreenshotManager` grab
//! per display, in parallel), shows the overlay over those frozen frames,
//! and crops the final image from the frozen frame — so what you select is
//! exactly what you get, even for video or animations. Window capture uses
//! a desktop-independent window filter instead, which captures the window
//! cleanly (with its shadow) even if it is partially covered.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_capture::content::ShareableContent;
use lumora_capture::image::StitchPart;
use lumora_capture::screenshot::{self, Shot, ShotOptions, ShotTarget};
use lumora_capture::CaptureError;
use lumora_core::annotate::{Document, Shape, Style};
use lumora_core::filename::screenshot_path_on_disk;
use lumora_core::geometry::{Rect, Size};
use lumora_core::history::CaptureSource;
use lumora_core::selection::Target;
use lumora_core::snap::WindowList;
use lumora_core::stitch::{self, Source};
use lumora_ui::events::{FrozenDisplay, OverlayMode};
use lumora_ui::overlay::{OverlayConfig, OverlayController};
use lumora_ui::quick_access::CardContent;
use lumora_ui::toast::ToastKind;
use lumora_ui::{shutter, util};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;

use lumora_core::i18n::{tr, trf, Msg};

use crate::app::{on_main, App, CaptureRecord, Editable, Mode, Notice};
use crate::redact_flow::Detection;
use crate::system;

/// Write already-encoded PNG bytes to `path` (creating its folder).
fn write_png_file(png: &[u8], path: &std::path::Path) -> Result<(), CaptureError> {
    let err = |reason: String| CaptureError::Write { path: path.display().to_string(), reason };
    lumora_core::lumora_doc::write_atomic(path, png).map_err(|e| err(e.to_string()))
}

fn background() -> dispatch2::DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated))
}

impl App {
    pub(crate) fn shot_options(&self) -> ShotOptions {
        let s = self.settings.borrow();
        ShotOptions { show_cursor: false, retina: s.capture.retina, window_shadow: s.capture.window_shadow }
    }

    /// Start an overlay session (capture or record).
    pub fn begin_selection(self: &Rc<Self>, mode: OverlayMode, window_only: bool) {
        if !self.ready_for_capture(&format!("selection {mode:?}{}", if window_only { " (window)" } else { "" })) {
            return;
        }
        let generation = self.begin_preparing("selection");
        ShareableContent::fetch(move |res| {
            App::on_prepared(generation, move |app| app.on_content_for_selection(generation, res, mode, window_only))
        });
    }

    fn on_content_for_selection(
        self: &Rc<Self>,
        generation: u64,
        res: Result<ShareableContent, CaptureError>,
        mode: OverlayMode,
        window_only: bool,
    ) {
        let content = match res {
            Ok(c) => Arc::new(c),
            Err(e) => {
                log::error!("SCShareableContent failed: {e}");
                return self.fail(e);
            }
        };
        log::debug!(
            "shareable content: {} display(s), {} window(s)",
            content.displays().len(),
            content.windows().len()
        );
        if matches!(mode, OverlayMode::Record | OverlayMode::Scroll) {
            return self.open_overlay(mode, window_only, content, Vec::new());
        }
        // Freeze every display in parallel; open the overlay when all land.
        let displays = content.displays();
        if displays.is_empty() {
            return self.fail(CaptureError::TargetGone("display"));
        }
        type Slot = (Vec<Option<(u32, Shot)>>, usize, Option<CaptureError>);
        let pending: Arc<Mutex<Slot>> =
            Arc::new(Mutex::new(((0..displays.len()).map(|_| None).collect(), displays.len(), None)));
        let opts = ShotOptions { window_shadow: false, ..self.shot_options() };
        for (i, d) in displays.iter().enumerate() {
            let pending = pending.clone();
            let content_for_done = content.clone();
            let id = d.id;
            screenshot::capture(&content, ShotTarget::Display(id), opts, move |res| {
                let Ok(mut slot) = pending.lock() else { return };
                match res {
                    Ok(shot) => slot.0[i] = Some((id, shot)),
                    Err(e) => slot.2 = Some(e),
                }
                slot.1 -= 1;
                if slot.1 == 0 {
                    let shots: Vec<(u32, Shot)> = slot.0.drain(..).flatten().collect();
                    let err = slot.2.take();
                    if let Some(e) = &err {
                        log::warn!("freezing a display failed: {e} ({} display(s) captured)", shots.len());
                    }
                    App::on_prepared(generation, move |app| match (shots.is_empty(), err) {
                        (true, Some(e)) => app.fail(e),
                        _ => app.open_overlay(mode, window_only, content_for_done, shots),
                    });
                }
            });
        }
    }

    fn open_overlay(
        self: &Rc<Self>,
        mode: OverlayMode,
        window_only: bool,
        content: Arc<ShareableContent>,
        shots: Vec<(u32, Shot)>,
    ) {
        if !matches!(*self.mode.borrow(), Mode::Preparing) {
            log::warn!("overlay not shown: capture was reset meanwhile ({})", self.mode.borrow().name());
            return;
        }
        log::debug!("showing overlay {mode:?} over {} frozen display(s)", shots.len());
        let frozen: Rc<Vec<FrozenDisplay>> = Rc::new(
            shots
                .into_iter()
                .map(|(id, s)| FrozenDisplay { id, frame: s.frame, scale: s.scale, image: s.image })
                .collect(),
        );
        let s = self.settings.borrow();
        let config = OverlayConfig {
            mode,
            show_magnifier: s.capture.show_magnifier,
            show_crosshair: s.capture.show_crosshair,
            // Recording always keeps window picking available because the
            // record overlay also uses a plain desktop click for fullscreen.
            window_picking: window_only || s.capture.window_picking || mode == OverlayMode::Record,
            window_only,
        };
        drop(s);
        let windows = WindowList::new(content.windows());
        let overlay = OverlayController::show(self.mtm, config, frozen.clone(), windows, self.sink.clone());
        self.set_mode(Mode::Selecting { overlay, content, frozen });
    }

    pub fn on_overlay_confirmed(self: &Rc<Self>, mode: OverlayMode, target: Target) {
        if !matches!(*self.mode.borrow(), Mode::Selecting { .. }) {
            log::warn!("overlay confirmed while {}; ignored", self.mode.borrow().name());
            return;
        }
        let Mode::Selecting { overlay, content, frozen } = self.mode.replace(Mode::Preparing) else { return };
        drop(overlay);
        log::debug!("overlay confirmed: {mode:?}");
        if mode == OverlayMode::Record {
            return self.on_record_target(&content, target);
        }
        if mode == OverlayMode::Scroll {
            return self.begin_scrolling(&content, target);
        }
        if mode == OverlayMode::Text {
            self.set_mode(Mode::Idle);
            return match frozen_image(&frozen, &target) {
                Ok((image, _, _)) => self.recognize(image),
                Err(e) => self.fail_with(Msg::ToastTextFailed, e),
            };
        }
        match target {
            Target::Area(_) | Target::Display(_) => {
                self.set_mode(Mode::Idle);
                match frozen_image(&frozen, &target) {
                    Ok((img, scale, frame)) => self.finish_capture(img, scale, frame, None),
                    Err(e) => self.fail(e),
                }
            }
            Target::Window(w) => {
                let generation = self.arm_prepare_watchdog("window capture");
                let source = CaptureSource::from_window(w.app_name, w.title);
                screenshot::capture(&content, ShotTarget::Window(w.id), self.shot_options(), move |res| {
                    App::on_prepared(generation, move |app| {
                        app.set_mode(Mode::Idle);
                        match res {
                            Ok(shot) => app.finish_capture(shot.image, shot.scale, shot.frame, source),
                            Err(e) => app.fail(e),
                        }
                    })
                });
            }
        }
    }

    /// OCR an image and put the text on the clipboard, with a toast and
    /// the Capture Text panel (Summarize, Translate, As Table, …).
    pub fn recognize(self: &Rc<Self>, image: CFRetained<CGImage>) {
        let request = self.begin_recognition(Msg::RecognizingText, Msg::ToastTextFailed);
        lumora_capture::ocr::recognize_text_boxes(image, move |res| {
            let res = res.map(|boxes| (lumora_core::ocr::assemble(&boxes), boxes));
            on_main(move |app| {
                if !app.end_recognition(request) {
                    return;
                }
                match res {
                    Ok((text, boxes)) if !text.trim().is_empty() => app.copy_recognition(&text, boxes),
                    Ok(_) => {
                        app.notify(Notice::Warning(Msg::ToastNoText), Some(tr(Msg::ToastNoTextDetail).to_string()))
                    }
                    Err(_) => {
                        app.notify(Notice::Error(Msg::ToastTextFailed), Some(tr(Msg::TextRecognitionRetry).into()))
                    }
                }
            })
        });
    }

    fn copy_recognition(self: &Rc<Self>, text: &str, boxes: Vec<lumora_core::ocr::TextBox>) {
        let Some(chosen) = lumora_ui::ocr_rules::choose(self.mtm, self.settings_path.as_deref(), text) else {
            return;
        };
        let status = if lumora_capture::clipboard::copy_text(&chosen) {
            // notify_text logs only the title, never the OCR preview.
            let preview = lumora_core::ocr::preview(&chosen, 60);
            self.notify_text(ToastKind::Success, tr(Msg::ToastTextCopied), Some(&preview));
            if chosen == text {
                Msg::AiCopied
            } else {
                Msg::OcrRulesCopied
            }
        } else {
            self.notify(Notice::Warning(Msg::TextCopyFailed), Some(tr(Msg::TextCopyRetry).into()));
            Msg::TextCopyFailed
        };
        // Vision boxes and the panel's AI input always describe the original.
        self.show_text_result(text, boxes, status);
    }

    pub fn capture_fullscreen(self: &Rc<Self>) {
        if !self.ready_for_capture("fullscreen capture") {
            return;
        }
        let generation = self.begin_preparing("fullscreen capture");
        let display_id = util::screen_under_mouse(self.mtm).map(|s| util::screen_id(&s)).unwrap_or(0);
        let opts = self.shot_options();
        ShareableContent::fetch(move |res| match res {
            Ok(content) => {
                let id =
                    if display_id == 0 { content.displays().first().map(|d| d.id).unwrap_or(0) } else { display_id };
                screenshot::capture(&content, ShotTarget::Display(id), opts, move |res| {
                    App::on_prepared(generation, move |app| {
                        app.set_mode(Mode::Idle);
                        match res {
                            Ok(shot) => app.finish_capture(shot.image, shot.scale, shot.frame, None),
                            Err(e) => app.fail(e),
                        }
                    })
                });
            }
            Err(e) => App::on_prepared(generation, move |app| app.fail(e)),
        });
    }

    /// Common tail of every screenshot. With "redact before copy / save"
    /// on, local smart-redaction detectors run first (off the main thread;
    /// never the AI check) and their redactions are applied as editable
    /// annotations.
    pub fn finish_capture(
        self: &Rc<Self>,
        image: CFRetained<CGImage>,
        scale: f64,
        frame: Rect,
        source: Option<CaptureSource>,
    ) {
        let redact = {
            let settings = self.settings.borrow();
            settings.redact.auto_redact.then(|| settings.redact.clone())
        };
        let Some(redact) = redact else {
            return self.finish_capture_with(image, scale, frame, source, None);
        };
        let request = self.begin_recognition(Msg::ToolSmartRedactBusy, Msg::AutoRedactStopped);
        background().exec_async(move || {
            let result = crate::redact_flow::detect_auto(&image, scale, &redact);
            on_main(move |app| {
                if !app.end_recognition(request) {
                    return;
                }
                match result {
                    Ok(d) => app.finish_capture_with(image, scale, frame, source, Some((d, redact.mode))),
                    Err(reason) => app.notify(Notice::Error(Msg::AutoRedactStopped), Some(tr(reason).into())),
                }
            });
        });
    }

    /// Name, shutter, Quick Access card, background PNG encode, then
    /// clipboard. Redactions (points) are flattened into what is shown,
    /// saved and copied, and kept as annotations for re-editing.
    fn finish_capture_with(
        self: &Rc<Self>,
        original: CFRetained<CGImage>,
        scale: f64,
        frame: Rect,
        source: Option<CaptureSource>,
        detection: Option<(Detection, lumora_core::annotate::RedactMode)>,
    ) {
        let id = self.next_id();
        let mut document = None;
        let mut image = original.clone();
        let mut ocr = None;
        if let Some((d, mode)) = detection {
            ocr = d.recognised;
            if !d.rects.is_empty() {
                let (pw, ph) = lumora_capture::image::pixel_size(&original);
                let mut doc = Document::new(Size::new(pw as f64 / scale, ph as f64 / scale));
                let shapes = d.rects.iter().map(|&rect| Shape::Redact { rect, mode }).collect();
                let n = doc.add_many(shapes, Style::default()).len();
                let Some(flat) = lumora_ui::editor::flatten_document(&original, scale, &doc) else {
                    self.notify(Notice::Error(Msg::AutoRedactStopped), Some(tr(Msg::RedactRenderFailed).into()));
                    return;
                };
                image = flat;
                document = Some(doc);
                if n == 1 {
                    self.notify(Notice::Success(Msg::ToastAutoRedactedOne), None);
                } else {
                    self.notify_text(ToastKind::Success, &trf(Msg::ToastAutoRedacted, &[&n]), None);
                }
            } else {
                self.notify(Notice::Warning(Msg::ToastRedactNothing), Some(tr(Msg::RedactCheckBeforeSharing).into()));
            }
        }
        // Snapshot just the export options. Avoid cloning unrelated settings
        // (including custom redaction rules) before presenting the card.
        let s = self.settings.borrow();
        let now = system::now_parts();
        let temp = !s.general.save_to_disk;
        let dir = if temp { system::temp_dir() } else { s.save_folder(&self.home) };
        let play_sounds = s.general.play_sounds;
        let edit_now = s.general.open_editor_after_capture;
        let show_card = s.general.show_quick_access && !edit_now;
        let copy = s.general.copy_to_clipboard;
        let style = s.beautify.clone();
        let file = screenshot_path_on_disk(&dir, &s.general.filename_template, &now);
        drop(s);

        if play_sounds {
            system::play_shutter();
        }
        let point_size = Size::new(frame.width(), frame.height());
        let appkit_frame = util::flip(frame, self.mtm);
        if show_card {
            self.quick.push_capture(
                CardContent {
                    id,
                    image: Some(image.clone()),
                    point_size,
                    file: file.clone(),
                    video_duration: None,
                    tutorial: false,
                },
                |to| shutter::play(self.mtm, &image, appkit_frame, Some(to), || {}),
            );
        } else {
            shutter::play(self.mtm, &image, appkit_frame, None, || {});
        }
        // No auto-redaction: the saved image is the original capture.
        let unredacted = document.is_none();
        let rec = CaptureRecord {
            source: source.clone(),
            image: Some(image.clone()),
            scale,
            frame,
            file: file.clone(),
            temp,
            video: false,
            editable: Some({
                let mut ed = Editable { document, ..Editable::new(original, scale) };
                // Auto-redaction already read the text: Smart Redact and AI
                // writing reuse it.
                if let Some(boxes) = ocr {
                    ed.ocr.store(Editable::ocr_key(&ed.original), boxes);
                }
                ed
            }),
        };
        // The editable document keeps the original capture (not the
        // beautified export) plus the beautify style, when enabled.
        let job = self.doc_job(&rec);
        self.captures.borrow_mut().insert(id, rec);
        // The record, card and editor keep the plain capture; the saved file
        // and the clipboard get the beautified one (when enabled).
        // Plain capture and a `.lumora` to write: both files hold the same
        // PNG, so encode it once (below) and hand the bytes to the doc job.
        let shared_job = match job {
            Some(job) if !style.enabled && unredacted => Some(job),
            Some(job) => {
                self.spawn_doc_write(job);
                None
            }
            None => None,
        };
        if edit_now {
            self.open_editor(id);
        }
        // Encode once off the main thread; the same PNG bytes feed the
        // clipboard (as PNG data, not an `NSImage` serialised to TIFF on
        // main), the file and the `.lumora` document.
        background().exec_async(move || {
            let image = lumora_capture::beautify_render::beautify_for_export(image, &style, scale);
            let png = match lumora_capture::image::png_bytes(&image, scale) {
                Ok(png) => std::sync::Arc::new(png),
                Err(e) => {
                    let e = match e {
                        CaptureError::ImageTooLarge => e,
                        _ => CaptureError::Write { path: file.display().to_string(), reason: e.to_string() },
                    };
                    on_main(move |app| {
                        log::error!("{e}");
                        if copy {
                            // Still give the user the image.
                            lumora_capture::clipboard::copy_image(&image, scale, None);
                        }
                        app.notify(Notice::Error(Msg::ToastSaveFailed), Some(error_text(&e)));
                    });
                    return;
                }
            };
            // Copied before the write lands; the file URL resolves a moment
            // later. `0` = not copied.
            let copied = std::sync::Arc::new(std::sync::atomic::AtomicIsize::new(0));
            if copy {
                let (bytes, f, slot) = (png.clone(), file.clone(), copied.clone());
                on_main(move |_| {
                    let n = lumora_capture::clipboard::copy_png(&bytes, Some(&f));
                    slot.store(n, std::sync::atomic::Ordering::SeqCst);
                });
            }
            let result = write_png_file(&png, &file);
            let history_file = lumora_core::history::SourceFile::of(&file);
            let source = source.zip(history_file).map(|(source, file)| source.for_image_file(file));
            if result.is_ok() {
                if let Some(job) = shared_job {
                    let png = png.clone();
                    on_main(move |app| app.spawn_doc_write(job.with_png(png)));
                }
            }
            on_main(move |app| match result {
                Ok(()) => {
                    log::info!("saved {}", file.display());
                    if let Some(ed) = app.captures.borrow_mut().get_mut(&id).and_then(|r| r.editable.as_mut()) {
                        ed.history_file = history_file;
                    }
                    app.history_note_with_source(file, source);
                }
                Err(e) => {
                    log::error!("{e}");
                    // Drop the dangling file URL, unless the user has copied
                    // something else since.
                    let ours = copied.load(std::sync::atomic::Ordering::SeqCst);
                    if copy && ours != 0 && ours == lumora_capture::clipboard::change_count() {
                        lumora_capture::clipboard::copy_png(&png, None);
                    }
                    app.notify(Notice::Error(Msg::ToastSaveFailed), Some(error_text(&e)));
                }
            });
        });
    }

    /// Reset to idle and surface a capture error.
    pub fn fail(self: &Rc<Self>, e: CaptureError) {
        self.fail_with(Msg::ToastCaptureFailed, e);
    }

    /// Reset to idle and surface an error under `title` (a toast; the
    /// onboarding panel for a missing permission).
    pub fn fail_with(self: &Rc<Self>, title: Msg, e: CaptureError) {
        log::error!("{}: {e}", tr(title));
        self.set_mode(Mode::Idle);
        if e == CaptureError::PermissionDenied {
            if lumora_capture::permission::has_screen_recording() {
                // Allowed on paper, refused in practice: stale grant.
                self.notify(Notice::Error(title), Some(error_text(&e)));
                self.show_reset_permission_help();
            } else {
                self.notify(
                    Notice::Warning(Msg::ToastPermissionMissing),
                    Some(tr(Msg::ToastPermissionMissingDetail).into()),
                );
                self.present_onboarding(false);
            }
        } else {
            self.notify(Notice::Error(title), Some(error_text(&e)));
        }
    }
}

/// A localised one-line description of a capture error.
pub fn error_text(e: &CaptureError) -> String {
    match e {
        CaptureError::PermissionDenied => tr(Msg::ErrPermission).to_string(),
        CaptureError::MicrophoneDenied => tr(Msg::ErrMicPermission).to_string(),
        CaptureError::TargetGone(what) => {
            let what = if *what == "window" { tr(Msg::TargetWindow) } else { tr(Msg::TargetDisplay) };
            trf(Msg::ErrTargetGone, &[&what])
        }
        CaptureError::Framework(s) => s.clone(),
        CaptureError::Write { path, .. } => {
            let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned());
            trf(Msg::ErrWrite, &[&name.unwrap_or_else(|| path.clone())])
        }
        CaptureError::Empty => tr(Msg::ErrNothing).to_string(),
        CaptureError::ImageTooLarge => tr(Msg::ErrImageTooLarge).to_string(),
        CaptureError::SpeechDenied => tr(Msg::ErrSpeechPermission).to_string(),
        CaptureError::SpeechOnDeviceUnavailable(locale) => {
            trf(Msg::ErrSpeechUnavailableStrict, &[&speech_language_name(locale)])
        }
        CaptureError::SpeechLocaleUnsupported(locale) => {
            trf(Msg::ErrSpeechLocaleUnsupported, &[&speech_language_name(locale)])
        }
        CaptureError::SpeechNotReady => tr(Msg::ErrSpeechNotReady).to_string(),
        CaptureError::SpeechUnavailable(why) => trf(Msg::ErrSpeechUnavailable, &[why]),
        CaptureError::Speech(why) => trf(Msg::ErrSpeech, &[why]),
        CaptureError::NoAudio => tr(Msg::ErrNoAudio).to_string(),
        CaptureError::Cancelled => tr(Msg::ErrCancelled).to_string(),
        CaptureError::RecordingAudioUnavailable => tr(Msg::ErrRecordingAudioUnavailable).to_string(),
        CaptureError::RecordingStalled => tr(Msg::ErrRecordingStalled).to_string(),
        CaptureError::RecordingFinalizeStalled => tr(Msg::ErrRecordingFinalizeStalled).to_string(),
    }
}

/// A speech locale as the user reads it ("Chinese (Mandarin)" / "English"),
/// or the identifier itself for anything else.
fn speech_language_name(locale: &str) -> String {
    match locale.split(['-', '_']).next().unwrap_or("") {
        "zh" => tr(Msg::TranscribeLanguageZh).to_string(),
        "en" => tr(Msg::TranscribeLanguageEn).to_string(),
        _ => locale.to_string(),
    }
}

/// The pixels for an overlay target, cut from the frozen display frames:
/// `(image, scale, frame in global points)`.
fn frozen_image(frozen: &[FrozenDisplay], target: &Target) -> Result<(CFRetained<CGImage>, f64, Rect), CaptureError> {
    let r = match target {
        Target::Display(frame) => {
            let fd = frozen.iter().find(|f| f.frame == *frame).ok_or(CaptureError::TargetGone("display"))?;
            return Ok((fd.image.clone(), fd.scale, fd.frame));
        }
        Target::Area(r) => *r,
        Target::Window(w) => w.frame,
    };
    // Selections may span displays: plan per-display pieces at the highest
    // scale involved, and only composite when more than one is needed.
    let sources: Vec<Source> = frozen.iter().map(|f| Source { frame: f.frame, scale: f.scale }).collect();
    let plan = stitch::plan(r, &sources).ok_or(CaptureError::Empty)?;
    if plan.is_single() {
        let fd = &frozen[plan.pieces[0].source];
        let img = lumora_capture::image::crop(&fd.image, fd.frame, plan.area)?;
        return Ok((img, fd.scale, plan.area.integral(fd.scale)));
    }
    let parts: Vec<StitchPart<'_>> = plan
        .pieces
        .iter()
        .map(|p| {
            let fd = &frozen[p.source];
            StitchPart { image: &fd.image, frame: fd.frame, area: p.area, dest: p.dest }
        })
        .collect();
    let img = lumora_capture::image::stitch(plan.width, plan.height, &parts)?;
    Ok((img, plan.scale, plan.area))
}
