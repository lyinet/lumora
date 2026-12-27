//! Smart redaction (v0.5). The editor emits
//! [`EditorAction::SmartRedact`](lumora_ui::events::EditorAction::SmartRedact);
//! here the app runs Vision OCR and face detection on a background queue,
//! maps detector hits onto the image with [`lumora_core::redact`], and —
//! only when the user turned on "AI check" and AI writing is enabled —
//! sends the recognised text lines (never the image) to the model for a
//! second opinion. The rectangles go back to the editor, which adds them
//! as one undoable group after confirmation. Nothing recognised is logged.

use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_ai::{AiSettings, KeyStore, Keychain};
use lumora_core::annotate::RedactMode;
use lumora_core::geometry::Rect;
use lumora_core::i18n::{tr, trf, Msg};
use lumora_core::ocr::TextBox;
use lumora_core::redact::{self, Finding, RedactSettings};
use lumora_ui::events::SmartRedactRequest;
use lumora_ui::toast::ToastKind;
use objc2_core_graphics::CGImage;

use crate::app::{on_main, App, Notice};

/// What a detection run found.
pub struct Detection {
    /// Redaction rectangles in points of the image.
    pub rects: Vec<Rect>,
    /// A failed check may only be accepted by a person reviewing the results.
    incomplete: Option<Msg>,
    /// Text Vision recognised here (pixels), for the OCR cache; `None` when
    /// cached boxes were passed in or no text detector was on.
    pub recognised: Option<Arc<Vec<TextBox>>>,
}

/// Only called for a requested manual check with visible text, off the
/// main thread because Keychain access may require user interaction.
fn ai_for_check(settings: &lumora_core::settings::Settings) -> Result<(AiSettings, Option<String>), ()> {
    let mut cfg = settings.ai.clone();
    cfg.validate();
    if !cfg.enabled {
        return Err(());
    }
    let key = Keychain.get(cfg.provider).map_err(|_| ())?;
    cfg.check_ready(key.as_deref()).map_err(|_| ())?;
    Ok((cfg, key))
}

/// Automatic capture always stays on-device. Never export a partial scan.
pub fn detect_auto(image: &CGImage, scale: f64, settings: &RedactSettings) -> Result<Detection, Msg> {
    let result = detect_sync(image, scale, settings, None, None)?;
    match result.incomplete {
        Some(reason) => Err(reason),
        None => Ok(result),
    }
}

struct ManualCheck<'a> {
    request: &'a SmartRedactRequest,
    settings: &'a lumora_core::settings::Settings,
}

impl ManualCheck<'_> {
    /// Only send fully visible runs, using their own line indices. Keep
    /// provider replies and errors out of the log and confirmation dialog.
    fn check_ai(&self, boxes: &[TextBox], local: &[Finding]) -> Result<(Vec<Finding>, bool), ()> {
        let cancel = &self.request.cancel;
        let visible = self.request.scope.for_ai(boxes, self.request.scale);
        let lines = redact::ocr_lines(&visible);
        if lines.is_empty() || cancel.load(Ordering::Relaxed) {
            return Ok((Vec::new(), false));
        }
        let (cfg, key) = ai_for_check(self.settings)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(());
        }
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        let req = redact::ai::build_request(&cfg, &texts).map_err(|_| ())?;
        let reply = lumora_ai::complete(&cfg, key.as_deref(), &req, cancel, |_| {}).map_err(|_| ())?;
        let flagged = redact::ai::checked_response(&reply, lines.len()).ok_or(())?;
        Ok((redact::findings_for_lines(&lines, &flagged, local), redact::ai::input_truncated(&texts)))
    }
}

/// A disabled detector is not a successful check. Preserve useful partial
/// findings for manual review, but never claim a failed scan found nothing.
fn detect_sync(
    image: &CGImage,
    scale: f64,
    settings: &RedactSettings,
    manual: Option<ManualCheck<'_>>,
    cached: Option<Arc<Vec<TextBox>>>,
) -> Result<Detection, Msg> {
    let (w, h) = lumora_capture::image::pixel_size(image);
    if w == 0 || h == 0 || !scale.is_finite() || scale <= 0.0 {
        return Err(Msg::ErrNothing);
    }
    let ai = manual.as_ref().filter(|_| settings.ai_check);
    let text_wanted = settings.detects_text() || ai.is_some();
    if !text_wanted && !settings.faces {
        return Err(Msg::RedactEnableChecks);
    }
    let mut recognised = None;
    let mut incomplete = None;
    let boxes = match (text_wanted, cached) {
        (false, _) => Arc::new(Vec::new()),
        (true, Some(boxes)) => boxes,
        (true, None) => match lumora_capture::ocr::recognize_boxes_sync(image) {
            Ok(boxes) => {
                let boxes = Arc::new(boxes);
                recognised = Some(boxes.clone());
                boxes
            }
            Err(_) => {
                incomplete = Some(Msg::RedactOcrFailed);
                Arc::new(Vec::new())
            }
        },
    };
    let mut findings = redact::find_in_text(&boxes, settings);
    if settings.faces {
        match lumora_capture::faces::detect_faces_sync(image) {
            Ok(faces) => findings.extend(redact::face_findings(&faces)),
            Err(_) if incomplete.is_some() => return Err(Msg::RedactChecksFailed),
            Err(_) => incomplete = Some(Msg::RedactFacesFailed),
        }
    }
    if let Some(check) = ai {
        let warning = match check.check_ai(&boxes, &findings) {
            Ok((extra, truncated)) => {
                findings.extend(extra);
                truncated.then_some(Msg::RedactAiLimited)
            }
            Err(()) => Some(Msg::RedactAiFailed),
        };
        if let Some(reason) = warning {
            incomplete = Some(if incomplete.is_some() { Msg::RedactChecksFailed } else { reason });
        }
    }
    let rects = match manual {
        Some(check) => check.request.scope.pending(&findings, scale),
        None => {
            let canvas = Rect::new(0.0, 0.0, w as f64 / scale, h as f64 / scale);
            redact::auto_redaction_rects(&findings, scale, canvas).ok_or(Msg::RedactRenderFailed)?
        }
    };
    if rects.is_empty() {
        if let Some(reason) = incomplete {
            return Err(reason);
        }
    }
    Ok(Detection { rects, incomplete, recognised })
}

impl App {
    pub fn on_smart_redact(self: &Rc<Self>, editor: u64, req: SmartRedactRequest) {
        let settings = self.settings.borrow().clone();
        let cached = self.cached_ocr(editor, &req.base);
        let weak = Rc::downgrade(self);
        let cancel = req.cancel.clone();
        // Include time spent waiting for Keychain and an optional AI provider.
        lumora_ui::util::schedule_timer(60.0, false, move || {
            // A modal review can re-enter the main loop after the result
            // has claimed the job. Never time out a pending confirmation.
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if let Some(app) = weak.upgrade() {
                let timed_out = app.editors.borrow().get(&editor).and_then(|e| e.take_redaction(&cancel));
                if timed_out.is_some() {
                    app.notify(Notice::Error(Msg::ToastRedactFailed), Some(tr(Msg::RecognitionTimedOut).into()));
                }
            }
            false
        });
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated)).exec_async(
            move || {
                if req.cancel.load(Ordering::Relaxed) {
                    return;
                }
                let manual = ManualCheck { request: &req, settings: &settings };
                let result = detect_sync(&req.base, req.scale, &settings.redact, Some(manual), cached);
                let mode = settings.redact.mode;
                on_main(move |app| app.smart_redact_done(editor, req, result, mode));
            },
        );
    }

    fn smart_redact_done(
        &self,
        editor: u64,
        req: SmartRedactRequest,
        result: Result<Detection, Msg>,
        mode: RedactMode,
    ) {
        // Release the RefCell borrow before AppKit enters its modal loop.
        let review = self.editors.borrow().get(&editor).and_then(|e| e.take_redaction(&req.cancel));
        let Some(review) = review else { return };
        let changed = || self.notify(Notice::Warning(Msg::RedactImageChanged), Some(tr(Msg::RedactRunAgain).into()));
        if !review.is_current() {
            return changed();
        }
        let d = match result {
            Ok(d) => d,
            Err(reason) => return self.notify(Notice::Error(Msg::ToastRedactFailed), Some(tr(reason).into())),
        };
        if let Some(boxes) = d.recognised {
            // Do not persist the unredacted source text in the history index.
            let key = crate::app::Editable::ocr_key(&req.base);
            self.store_ocr(editor, key, boxes, None);
        }
        let count = d.rects.len();
        if count == 0 {
            return self
                .notify(Notice::Warning(Msg::ToastRedactNothing), Some(tr(Msg::ToastRedactNothingDetail).into()));
        }
        let title =
            if count == 1 { tr(Msg::RedactConfirmOne).to_string() } else { trf(Msg::RedactConfirmMany, &[&count]) };
        let style = tr(match mode {
            RedactMode::Pixelate => Msg::OptionPixelate,
            RedactMode::Blur => Msg::OptionBlur,
        });
        let mut detail = trf(Msg::RedactConfirmDetail, &[&style]);
        if let Some(warning) = d.incomplete {
            detail = format!("{}\n\n{detail}", tr(warning));
        }
        if !lumora_ui::util::confirm_alert(self.mtm, &title, &detail, tr(Msg::RedactApply), tr(Msg::HistoryCancel)) {
            return;
        }
        let Some(n) = review.apply(&d.rects, mode) else { return changed() };
        let title = if n == 1 { tr(Msg::ToastRedactedOne).to_string() } else { trf(Msg::ToastRedacted, &[&n]) };
        let (kind, detail) = match d.incomplete {
            Some(reason) => (ToastKind::Warning, format!("{} {}", tr(reason), tr(Msg::ToastRedactUndo))),
            None => (ToastKind::Success, tr(Msg::ToastRedactUndo).to_string()),
        };
        self.notify_text(kind, &title, Some(&detail));
    }
}
