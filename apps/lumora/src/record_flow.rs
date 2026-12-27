//! Screen recording flow:
//! overlay (Record mode) → border → countdown → stop control + recorder →
//! menu-bar timer → stop → finalise → Quick Access card.
//!
//! While recording, every mouse-down is (a) drawn as a ripple on the
//! click overlay (which, unlike the rest of our chrome, is allowed into the
//! video) and (b) logged; the log is written next to the movie as
//! `<stem>.events.json` once the file is finalised.
//!
//! With the keystroke HUD on (Settings → Recording, off by default), a
//! listen-only event tap feeds shortcuts and special keys to a pill that is
//! also allowed into the video. Plain typing is never shown and nothing is
//! stored; the tap exists only while recording. Key characters follow the
//! keyboard layout (read at the start of each recording and again whenever
//! the input source changes), with the US table as fallback.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use lumora_capture::content::ShareableContent;
use lumora_capture::keys::{self, KeyEvent, KeyTap};
use lumora_capture::mic::{self, MicPermission};
use lumora_capture::recorder::checkpoint::{self, Checkpoint};
use lumora_capture::recorder::{RecordOptions, Recorder, RecorderEvent};
use lumora_capture::CaptureError;
use lumora_core::click_log::{self, AppContext, DisplayGeometry, EventLog, Modifiers, RawClick, RecordingGeometry};
use lumora_core::filename::{render, CaptureKind};
use lumora_core::geometry::Rect;
use lumora_core::geometry::{flip_point_y, Point};
use lumora_core::keystroke::{HudPosition, KeyMods, KeystrokeFeed};
use lumora_core::recording::draft::Draft;
use lumora_core::recording::{Event, Phase};
use lumora_core::selection::Target;
use lumora_core::settings::Recording;
use lumora_ui::click_overlay::{ClickInfo, ClickMonitor, ClickOverlay};
use lumora_ui::countdown::Countdown;
use lumora_ui::key_layout::LayoutTranslator;
use lumora_ui::keystroke_hud::KeystrokeHud;
use lumora_ui::recording_hud::{RecordingBorder, StopControl};
use lumora_ui::util;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};

use lumora_core::i18n::{tr, trf, Msg};

use crate::app::{on_main, App, Mode, Notice, RecordTarget};
use crate::system;

/// Click visualisation and logging for one recording.
pub struct ClickSession {
    _monitor: ClickMonitor,
    overlay: Option<Rc<ClickOverlay>>,
    log: ClickLogData,
    /// Keystroke HUD + its event tap (when enabled and permitted).
    keys: Option<KeystrokeSession>,
}

/// Keystroke HUD for one recording; dropping it removes the tap and panel.
struct KeystrokeSession {
    _tap: KeyTap,
    hud: Rc<KeystrokeHud>,
}

impl KeystrokeSession {
    /// `None` when the event tap can't be created (no Input Monitoring).
    fn start(mtm: objc2::MainThreadMarker, area: Rect, position: HudPosition) -> Option<KeystrokeSession> {
        let hud = KeystrokeHud::show(mtm, area, position);
        let feed = RefCell::new(KeystrokeFeed::new());
        // Layouts are read now (each session) and after input-source changes.
        let layout = LayoutTranslator::new();
        let (current, ascii) = layout.source_ids();
        log::info!("keystroke HUD layouts: {current:?} (⌘/⌃: {ascii:?})");
        let layout = RefCell::new(layout);
        let h = hud.clone();
        let tap = KeyTap::start(move |e: KeyEvent| {
            let Ok(mut feed) = feed.try_borrow_mut() else { return };
            let label = match e {
                KeyEvent::KeyDown { keycode, flags, .. } => {
                    let Ok(mut layout) = layout.try_borrow_mut() else { return };
                    feed.key_down_with(keycode, KeyMods::from_cg_flags(flags), util::now(), &mut *layout)
                }
                KeyEvent::FlagsChanged { flags } => feed.flags_changed(KeyMods::from_cg_flags(flags), util::now()),
            };
            if let Some(label) = label {
                h.display(&label);
            }
        })?;
        Some(KeystrokeSession { _tap: tap, hud })
    }
}

impl std::fmt::Debug for ClickSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClickSession")
    }
}

/// What survives the end of recording to write the sidecar.
#[derive(Clone)]
pub struct ClickLogData {
    raw: Rc<RefCell<Vec<RawClick>>>,
    /// Host-clock time of the first video frame.
    start_host: Rc<Cell<Option<f64>>>,
    /// Host-clock time stop was pressed (`CACurrentMediaTime` and
    /// `NSEvent.timestamp` share the host clock with SC sample times).
    stop_host: Rc<Cell<Option<f64>>>,
    geometry: Rc<RefCell<Option<RecordingGeometry>>>,
}

impl ClickSession {
    fn start(mtm: objc2::MainThreadMarker, show_ripples: bool) -> ClickSession {
        let overlay = show_ripples.then(|| Rc::new(ClickOverlay::show(mtm)));
        let log = ClickLogData {
            raw: Rc::default(),
            start_host: Rc::new(Cell::new(None)),
            stop_host: Rc::new(Cell::new(None)),
            geometry: Rc::new(RefCell::new(None)),
        };
        let (ov, raw) = (overlay.clone(), log.raw.clone());
        let monitor = ClickMonitor::start(mtm, move |c: ClickInfo| {
            if let Some(o) = &ov {
                o.ripple(c.point, c.button);
            }
            let point = flip_point_y(c.point, util::primary_height(mtm));
            raw.borrow_mut().push(RawClick {
                host_time: c.timestamp,
                point,
                button: c.button,
                click_count: c.click_count,
                modifiers: Modifiers::from_ns_bits(c.modifier_bits),
                app: app_context_at(point),
            });
        });
        ClickSession { _monitor: monitor, overlay, log, keys: None }
    }

    fn allow_windows(&self) -> Vec<u32> {
        let mut v = self.overlay.as_ref().map(|o| o.window_numbers()).unwrap_or_default();
        if let Some(k) = &self.keys {
            v.extend(k.hud.window_numbers());
        }
        v
    }
}

/// App + window under the click (window server info, no Accessibility),
/// falling back to the frontmost app.
fn app_context_at(point: Point) -> AppContext {
    let hit = lumora_capture::content::window_at(point);
    let app = match &hit {
        Some(h) => NSRunningApplication::runningApplicationWithProcessIdentifier(h.pid),
        None => NSWorkspace::sharedWorkspace().frontmostApplication(),
    };
    AppContext {
        bundle_id: app.as_ref().and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()),
        name: app
            .as_ref()
            .and_then(|a| a.localizedName())
            .map(|s| s.to_string())
            .or_else(|| hit.as_ref().and_then(|h| h.owner_name.clone())),
        window_title: hit.and_then(|h| h.title),
    }
}

/// Write `<stem>.events.json` next to the movie (best effort).
fn write_event_log(movie: &Path, data: &ClickLogData, fallback_duration: f64) {
    let (Some(start), Some(geometry)) = (data.start_host.get(), data.geometry.borrow().clone()) else { return };
    let duration = data.stop_host.get().map_or(fallback_duration, |stop| (stop - start).max(0.0));
    let log = EventLog::build(movie, &geometry, start, duration, &data.raw.borrow());
    let path = click_log::sidecar_path(movie);
    use std::io::Write;
    match std::fs::File::create_new(&path).and_then(|mut f| f.write_all(log.to_json().as_bytes())) {
        Ok(()) => log::info!("wrote {} ({} clicks)", path.display(), log.clicks.len()),
        Err(e) => log::warn!("could not write {}: {e}", path.display()),
    }
}

impl App {
    /// Restoring media never restarts screen or microphone capture. Even
    /// a same-process resume goes through the ordinary target picker.
    pub fn choose_checkpoint(self: &Rc<Self>, resume: bool) {
        use objc2_foundation::{NSString, NSURL};
        if !matches!(*self.mode.borrow(), Mode::Idle) {
            return self.notify(Notice::Warning(Msg::ToastBusy), Some(tr(Msg::ToastBusyDetail).into()));
        }
        let dir = {
            let s = self.settings.borrow();
            if s.general.save_to_disk {
                s.save_folder(&self.home)
            } else {
                system::temp_dir()
            }
        };
        let request = self.next_id();
        self.set_mode(Mode::ProcessingRecording(request));
        objc2_app_kit::NSApplication::sharedApplication(self.mtm).activate();
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setCanCreateDirectories(false);
        panel.setMessage(Some(&NSString::from_str(tr(Msg::ChooseRecordingDraft))));
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(&dir.to_string_lossy()))));
        let ok = panel.runModal() == objc2_app_kit::NSModalResponseOK;
        if !matches!(*self.mode.borrow(), Mode::ProcessingRecording(r) if r == request) {
            return;
        }
        self.set_mode(Mode::Idle);
        if !ok {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())) else { return };
        let pending = path.join("pending.mp4");
        if self.finishing_movies.borrow().contains(&pending.canonicalize().unwrap_or(pending)) {
            return self.notify(Notice::Warning(Msg::RecordingStillFinishing), None);
        }
        self.process_recording(
            move || checkpoint::open(path),
            move |app, checkpoint| {
                if checkpoint.skipped_tail {
                    app.notify(Notice::Warning(Msg::RecordingTailSkipped), None);
                }
                if resume {
                    if !checkpoint.skipped_tail {
                        let (w, h) = checkpoint.size;
                        app.notify(
                            Notice::Success(Msg::RecordingResumeTarget),
                            Some(trf(Msg::RecordingSizeMismatch, &[&w, &h])),
                        );
                    }
                    app.begin_selection(lumora_ui::events::OverlayMode::Record, false);
                    if matches!(*app.mode.borrow(), Mode::Preparing) {
                        app.checkpoint.replace(Some(checkpoint));
                    }
                } else {
                    app.save_checkpoint(checkpoint.draft, checkpoint.elapsed, None);
                }
            },
        );
    }

    pub fn pause_recording(self: &Rc<Self>) {
        if matches!(self.session.borrow().phase(), Phase::Recording { .. }) {
            self.finish_recording(None, true);
        }
    }

    pub fn toggle_recording(self: &Rc<Self>) {
        let state = match &*self.mode.borrow() {
            Mode::Recording { .. } => 1,
            Mode::Countdown { .. } => 2,
            Mode::Idle => 0,
            _ => 3,
        };
        match state {
            0 => self.begin_selection(lumora_ui::events::OverlayMode::Record, false),
            1 => self.stop_recording(),
            2 => self.cancel_recording_setup(),
            _ => {
                log::info!("record toggle refused: busy ({})", self.mode.borrow().name());
                self.notify(
                    crate::app::Notice::Warning(lumora_core::i18n::Msg::ToastBusy),
                    Some(lumora_core::i18n::tr(lumora_core::i18n::Msg::ToastBusyDetail).into()),
                );
            }
        }
    }

    /// Resolve the overlay's choice without flattening a window into an area.
    pub fn on_record_target(self: &Rc<Self>, content: &ShareableContent, target: Target) {
        // TODO(multi-display-recording): one SCStream records one display, so
        // an area spanning displays is clipped to the display it mostly
        // covers (screenshots stitch; recordings would need two streams).
        let resolved = match target {
            Target::Area(r) => content
                .display_for_rect(r)
                .and_then(|d| r.intersection(&d.frame).map(|a| (d, Some(a.integral(d.scale)), None))),
            Target::Window(ref w) => content
                .display_for_rect(w.frame)
                // Keep the window as a window target. Passing its frame as a
                // display source rectangle would record whatever is behind
                // the window when another app overlaps it.
                .map(|d| (d, None, Some(w.id))),
            Target::Display(frame) => {
                content.displays().into_iter().find(|d| d.frame == frame).map(|d| (d, None, None))
            }
        };
        let Some((display, area, window_id)) = resolved else {
            return self.fail(CaptureError::TargetGone("display"));
        };
        let global_frame = match target {
            Target::Window(w) => w.frame,
            _ => area.unwrap_or(display.frame),
        };
        let appkit_frame = util::flip(global_frame, self.mtm);
        self.prepare_recording(RecordTarget { display_id: display.id, window_id, area, appkit_frame });
    }

    fn prepare_recording(self: &Rc<Self>, target: RecordTarget) {
        let border = (target.area.is_some() || target.window_id.is_some())
            .then(|| RecordingBorder::show(self.mtm, target.appkit_frame));
        let secs = self.settings.borrow().recording.countdown;
        let begin = self.session.borrow_mut().apply(Event::Begin { countdown: secs });
        if let Err(e) = begin {
            log::error!("recording could not begin from a stale session: {e}");
            return self.report_recording_failure(CaptureError::RecordingStalled);
        }
        if secs > 0 {
            let countdown = Countdown::start(self.mtm, secs, target.appkit_frame, self.sink.clone());
            self.set_mode(Mode::Countdown { _countdown: countdown, target, border });
        } else {
            self.start_recorder(target, border);
        }
    }

    pub fn on_countdown_finished(self: &Rc<Self>) {
        if !matches!(*self.mode.borrow(), Mode::Countdown { .. }) {
            return;
        }
        let Mode::Countdown { target, border, .. } = self.mode.replace(Mode::Preparing) else { return };
        {
            let mut session = self.session.borrow_mut();
            while matches!(session.phase(), Phase::Countdown { .. }) {
                let _ = session.apply(Event::Tick);
            }
        }
        self.start_recorder(target, border);
    }

    pub fn cancel_recording_setup(self: &Rc<Self>) {
        if !matches!(*self.mode.borrow(), Mode::Countdown { .. }) {
            return;
        }
        let _ = self.session.borrow_mut().apply(Event::Cancel);
        self.set_mode(Mode::Idle);
    }

    fn start_recorder(self: &Rc<Self>, target: RecordTarget, border: Option<RecordingBorder>) {
        let generation = self.session.borrow().generation();
        let visible =
            util::screen_under_mouse(self.mtm).map(|s| util::rect(s.visibleFrame())).unwrap_or(target.appkit_frame);
        let stop = StopControl::show(self.mtm, visible, target.appkit_frame, self.sink.clone());
        let weak = Rc::downgrade(self);
        let offset = self.checkpoint.borrow().as_ref().map_or(0.0, |c| c.elapsed);
        stop.set_elapsed(offset);
        let timer = util::schedule_timer(0.25, true, move || {
            let Some(app) = weak.upgrade() else { return false };
            if !app.session.borrow().is_current(generation) {
                return false;
            }
            let elapsed = offset + app.session.borrow().elapsed(util::now());
            let mode = app.mode.borrow();
            let Mode::Recording { stop, .. } = &*mode else { return false };
            stop.set_elapsed(elapsed);
            app.status.set_recording(Some(elapsed));
            true
        });
        self.status.set_recording(Some(offset));
        let recording = self.settings.borrow().recording.clone();
        let mut clicks = Box::new(ClickSession::start(self.mtm, recording.show_clicks));
        if recording.keystroke_hud {
            clicks.keys = self.start_keystrokes(target.appkit_frame, recording.keystroke_hud_position);
        }
        self.set_mode(Mode::Recording { recorder: None, target, _border: border, stop, timer, clicks });
        // Time spent answering the system prompt is not a stalled stream.
        // Fetch fresh content after permission is resolved and our chrome is visible.
        match recording.microphone.then(mic::permission) {
            Some(MicPermission::NotDetermined) => mic::request_permission(move |granted| {
                on_main(move |app| app.fetch_recording_content(generation, recording, granted))
            }),
            permission => {
                self.fetch_recording_content(generation, recording, permission == Some(MicPermission::Granted))
            }
        }
    }

    fn awaiting_recorder(&self, generation: u64) -> bool {
        self.session.borrow().is_current(generation)
            && matches!(*self.mode.borrow(), Mode::Recording { recorder: None, .. })
    }

    fn fetch_recording_content(self: &Rc<Self>, generation: u64, mut recording: Recording, mic_granted: bool) {
        if !self.awaiting_recorder(generation) {
            return;
        }
        if recording.microphone && !mic_granted {
            recording.microphone = false;
            self.notify(
                Notice::Warning(Msg::ToastMicUnavailable),
                Some(crate::capture_flow::error_text(&CaptureError::MicrophoneDenied)),
            );
        }
        self.arm_recording_start_watchdog(generation);
        ShareableContent::fetch(move |res| {
            on_main(move |app| app.on_content_for_recording(generation, recording, res))
        });
    }

    /// Reset a recording that never produced its first frame. This covers a
    /// content query that never returns and a stream that starts but never
    /// delivers a complete screen sample.
    fn arm_recording_start_watchdog(self: &Rc<Self>, generation: u64) {
        let weak = Rc::downgrade(self);
        util::schedule_timer(15.0, false, move || {
            let Some(app) = weak.upgrade() else { return false };
            let stalled = app.session.borrow().is_current(generation)
                && matches!(*app.mode.borrow(), Mode::Recording { .. })
                && app.session.borrow().phase() == Phase::Starting;
            if stalled {
                log::error!("recording did not receive its first screen frame within 15 s");
                app.finish_recording(Some(CaptureError::RecordingStalled), false);
            }
            false
        });
    }

    /// Do not leave the app in `Finishing` if a stopped stream never calls
    /// back. The generation check also makes a late completion harmless after
    /// the user starts another recording.
    fn arm_recording_finish_watchdog(self: &Rc<Self>, generation: u64) {
        let weak = Rc::downgrade(self);
        util::schedule_timer(30.0, false, move || {
            let Some(app) = weak.upgrade() else { return false };
            if app.session.borrow().is_current(generation) && matches!(*app.mode.borrow(), Mode::Finishing { .. }) {
                log::error!("recording finalisation did not complete within 30 s");
                app.report_recording_failure(CaptureError::RecordingFinalizeStalled);
            }
            false
        });
    }

    /// Keystroke HUD: needs Input Monitoring. Without it, ask (the system
    /// prompt appears once) and record without keystrokes — never block.
    fn start_keystrokes(self: &Rc<Self>, area: Rect, position: HudPosition) -> Option<KeystrokeSession> {
        let session = if keys::has_input_monitoring() {
            KeystrokeSession::start(self.mtm, area, position)
        } else {
            keys::request_input_monitoring();
            None
        };
        if session.is_none() {
            log::warn!("keystroke HUD unavailable (Input Monitoring not granted)");
            self.notify(Notice::Warning(Msg::ToastKeystrokesUnavailable), Some(tr(Msg::KeystrokesAccessDetail).into()));
        }
        session
    }

    fn on_content_for_recording(
        self: &Rc<Self>,
        generation: u64,
        recording: Recording,
        res: Result<ShareableContent, CaptureError>,
    ) {
        if !self.awaiting_recorder(generation) {
            return;
        }
        let content = match res {
            Ok(c) => c,
            Err(e) => return self.report_recording_failure(e),
        };
        let (target, allow_windows) = match &*self.mode.borrow() {
            Mode::Recording { target, recorder: None, clicks, .. } => (*target, clicks.allow_windows()),
            _ => return, // stopped/cancelled meanwhile
        };
        let s = self.settings.borrow().clone();
        let displays: Vec<DisplayGeometry> = content
            .displays()
            .into_iter()
            .map(|d| DisplayGeometry { id: d.id, frame: d.frame, scale: d.scale })
            .collect();
        let profile = checkpoint::profile(&recording);
        let resumed = self.checkpoint.borrow_mut().take();
        let expected = resumed.as_ref().map(|c| c.size);
        let checkpoint = if let Some(c) = resumed {
            if c.draft.profile() != profile {
                return self
                    .report_recording_failure(CaptureError::Framework(tr(Msg::RecordingProfileMismatch).into()));
            }
            c
        } else {
            let stem = render(&s.general.filename_template, &system::now_parts(), CaptureKind::Recording);
            let dir = if s.general.save_to_disk { s.save_folder(&self.home) } else { system::temp_dir() };
            let draft = match std::fs::create_dir_all(&dir).and_then(|_| Draft::create(&dir, &stem, profile)) {
                Ok(d) => d,
                Err(e) => {
                    return self.report_recording_failure(CaptureError::Write {
                        path: dir.display().to_string(),
                        reason: e.to_string(),
                    })
                }
            };
            Checkpoint { draft, elapsed: 0.0, size: (0, 0), skipped_tail: false }
        };
        let output = checkpoint.draft.pending();
        self.checkpoint.replace(Some(checkpoint));
        let opts = RecordOptions {
            display_id: target.display_id,
            window_id: target.window_id,
            area: target.area,
            settings: recording,
            output,
            allow_windows,
        };
        match Recorder::start_segment(&content, opts, expected, move |event| {
            on_main(move |app| app.on_recorder_event(generation, event))
        }) {
            Ok(r) => {
                if let Mode::Recording { recorder, clicks, .. } = &mut *self.mode.borrow_mut() {
                    let (video_width, video_height) = r.video_size();
                    *clicks.log.geometry.borrow_mut() = Some(RecordingGeometry {
                        displays,
                        display_id: target.display_id,
                        capture_frame: r.capture_frame(),
                        video_width,
                        video_height,
                    });
                    *recorder = Some(r);
                }
            }
            Err(e) => self.report_recording_failure(e),
        }
    }

    fn on_recorder_event(self: &Rc<Self>, generation: u64, event: RecorderEvent) {
        if !self.session.borrow().is_current(generation) || !matches!(*self.mode.borrow(), Mode::Recording { .. }) {
            return;
        }
        match event {
            RecorderEvent::Started { host_time } => {
                self.status.allow_pause();
                let _ = self.session.borrow_mut().apply(Event::Started { now: util::now() });
                if let Mode::Recording { clicks, .. } = &*self.mode.borrow() {
                    clicks.log.start_host.set(Some(host_time));
                }
            }
            RecorderEvent::MicUnavailable(e) => {
                self.notify(Notice::Warning(Msg::ToastMicUnavailable), Some(crate::capture_flow::error_text(&e)));
            }
            RecorderEvent::Failed(e) => {
                log::error!("recording stopped: {e}");
                self.finish_recording(Some(e), false);
            }
        }
    }

    pub fn stop_recording(self: &Rc<Self>) {
        self.finish_recording(None, false);
    }

    fn finish_recording(self: &Rc<Self>, failure: Option<CaptureError>, pause: bool) {
        // The log and any failure belong only to this finalisation. Replacing
        // the mode (including on timeout) drops them together.
        let click_log = match &*self.mode.borrow() {
            Mode::Recording { clicks, .. } => clicks.log.clone(),
            _ => return,
        };
        let now = util::now();
        click_log.stop_host.set(Some(now));
        let finishing = Mode::Finishing { click_log, failure, pause };
        let Mode::Recording { recorder, target, timer, clicks, .. } = self.mode.replace(finishing) else {
            return;
        };
        drop(clicks);
        timer.invalidate();
        self.status.set_recording(None);
        let generation = self.session.borrow().generation();
        let duration = {
            let mut session = self.session.borrow_mut();
            if let Err(e) = session.apply(Event::Stop { now }) {
                log::warn!("recording stop arrived from an unexpected phase: {e}");
            }
            session.elapsed(now)
        };
        match recorder {
            Some(r) => {
                self.arm_recording_finish_watchdog(generation);
                // The finish watchdog restores the rest of the app after a
                // timeout. Keep this specific draft busy until AVFoundation
                // has really stopped writing, even for a stale callback.
                let path = r.path().canonicalize().unwrap_or_else(|_| r.path().to_owned());
                self.finishing_movies.borrow_mut().insert(path.clone());
                r.stop(move |res| {
                    on_main(move |app| {
                        app.finishing_movies.borrow_mut().remove(&path);
                        app.on_recording_finished(generation, res, target, duration);
                    })
                })
            }
            None => self.on_recording_finished(generation, Err(CaptureError::Cancelled), target, duration),
        }
    }

    fn on_recording_finished(
        self: &Rc<Self>,
        generation: u64,
        res: Result<std::path::PathBuf, CaptureError>,
        target: RecordTarget,
        duration: f64,
    ) {
        if !self.session.borrow().is_current(generation) || !matches!(*self.mode.borrow(), Mode::Finishing { .. }) {
            log::warn!("ignoring stale recording finalisation callback");
            return;
        }
        let _ = self.session.borrow_mut().apply(Event::Finished);
        let Mode::Finishing { click_log, failure, pause } = self.mode.replace(Mode::Idle) else { return };
        let checkpoint = self.checkpoint.borrow_mut().take();
        let path = match res {
            Ok(p) => p,
            Err(e) => {
                if let Some(c) = checkpoint {
                    if c.draft.pending().exists() {
                        return self.notify(Notice::Warning(Msg::RecordingDraftKept), None);
                    }
                    if c.draft.paths().len() == 0 {
                        c.draft.clean();
                    }
                }
                if e != CaptureError::Cancelled || failure.is_some() {
                    self.report_recording_failure(failure.unwrap_or(e));
                }
                return;
            }
        };
        let Some(mut c) = checkpoint else { return };
        if path != c.draft.pending() {
            return self.notify(Notice::Error(Msg::RecordingDraftKept), None);
        }
        let Ok(segment) = c.draft.seal() else {
            return self.notify(Notice::Error(Msg::RecordingDraftKept), None);
        };
        write_event_log(&segment, &click_log, duration);
        if pause || failure.is_some() {
            let name = c.draft.dir().file_name().unwrap_or_default().to_string_lossy();
            let notice =
                if pause { Notice::Success(Msg::RecordingPaused) } else { Notice::Warning(Msg::RecordingDraftKept) };
            self.notify(notice, Some(trf(Msg::RecordingPausedDetail, &[&name])));
            return;
        }
        let frame = target.area.unwrap_or_else(|| util::flip(target.appkit_frame, self.mtm));
        self.save_checkpoint(c.draft, c.elapsed + duration, Some(frame));
    }

    fn save_checkpoint(self: &Rc<Self>, draft: Draft, elapsed: f64, frame: Option<Rect>) {
        self.process_recording(
            move || checkpoint::save(draft, elapsed),
            move |app, (path, duration)| {
                let temp = path.parent() == Some(system::temp_dir().as_path());
                if frame.is_none() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    app.notify(Notice::Success(Msg::RecordingRecovered), Some(name));
                }
                app.history_note(path.clone());
                if app.settings.borrow().general.copy_to_clipboard {
                    lumora_capture::clipboard::copy_file(&path);
                }
                app.show_recording_card(path, temp, frame, duration);
            },
        );
    }

    fn report_recording_failure(self: &Rc<Self>, error: CaptureError) {
        if let Some(c) = self.checkpoint.borrow_mut().take() {
            if c.draft.paths().len() == 0 && !c.draft.pending().exists() {
                c.draft.clean();
            }
        }
        self.status.set_recording(None);
        let _ = self.session.borrow_mut().apply(Event::Cancel);
        self.fail_with(Msg::ToastRecordingFailed, error);
    }
}
