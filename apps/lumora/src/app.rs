//! Central application state and the command/event dispatcher.
//!
//! Threading model:
//! * Everything in [`App`] lives on the main thread (`Rc`/`RefCell`, AppKit).
//! * ScreenCaptureKit and the recorder call back on their own queues; those
//!   callbacks only carry `Send` data and hop to the main queue with
//!   [`on_main`], which looks the app up through a main-thread-local.
//! * UI components emit [`UiEvent`]s into a queue that is drained on the
//!   *next* main-queue turn, so a component is never torn down from inside
//!   its own callback.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use dispatch2::DispatchQueue;
use lumora_capture::content::ShareableContent;
use lumora_capture::permission;
use lumora_core::geometry::Rect;
use lumora_core::hotkey::Hotkey;
use lumora_core::i18n::{tr, Msg};
use lumora_core::onboarding::{Launch, Step};
use lumora_core::recording::RecordingSession;
use lumora_core::settings::Settings;
use lumora_ui::countdown::Countdown;
use lumora_ui::editor::EditorWindow;
use lumora_ui::events::{CardAction, EventSink, FrozenDisplay, HistoryAction, OnboardingAction, UiEvent};
use lumora_ui::onboarding::Onboarding;
use lumora_ui::overlay::OverlayController;
use lumora_ui::pin::PinWindow;
use lumora_ui::quick_access::{open_file, QuickAccess};
use lumora_ui::recording_hud::{RecordingBorder, StopControl};
use lumora_ui::settings_window::SettingsWindow;
use lumora_ui::toast::{ToastCenter, ToastKind};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;
use objc2_foundation::NSTimer;

use crate::command::Command;
use crate::delegate::AppDelegate;
use crate::hotkeys::HotkeyManager;
use crate::status::StatusBar;
use crate::system;

thread_local! {
    /// The running app, reachable from Carbon callbacks and main-queue hops.
    static APP: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

/// Run `f` with the app on the main thread, if it is still alive.
pub fn with_app(f: impl FnOnce(&Rc<App>)) {
    if let Some(app) = APP.with(|a| a.borrow().upgrade()) {
        f(&app);
    }
}

/// Hop to the main queue and run `f` with the app.
pub fn on_main(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    DispatchQueue::main().exec_async(move || with_app(f));
}

/// Dispatch a command asynchronously (from hotkeys, menu items, …).
pub fn post_command(cmd: Command) {
    on_main(move |app| app.dispatch(cmd));
}

/// A recording target resolved from the overlay.
#[derive(Debug, Clone, Copy)]
pub struct RecordTarget {
    pub display_id: u32,
    /// A desktop-independent window target. `None` means display/area mode.
    pub window_id: Option<u32>,
    /// Quartz global points; `None` = whole display or desktop-independent
    /// window capture.
    pub area: Option<Rect>,
    /// What is recorded, in AppKit global points (for chrome placement).
    pub appkit_frame: Rect,
}

/// What the app is doing right now. Exactly one capture/record flow at a time.
pub enum Mode {
    Idle,
    /// Fetching shareable content / freezing displays.
    Preparing,
    /// Assembling a long image, independent of the selection watchdog.
    ExportingScroll,
    /// Capture Text or the local check before a screenshot leaves the app.
    Recognizing {
        request: u64,
        progress: Msg,
    },
    Selecting {
        overlay: OverlayController,
        content: Arc<ShareableContent>,
        frozen: Rc<Vec<FrozenDisplay>>,
    },
    Countdown {
        _countdown: Countdown,
        target: RecordTarget,
        border: Option<RecordingBorder>,
    },
    Recording {
        recorder: Option<lumora_capture::recorder::Recorder>,
        target: RecordTarget,
        _border: Option<RecordingBorder>,
        stop: StopControl,
        timer: Retained<NSTimer>,
        /// Click ripples + click-event log for this recording.
        clicks: Box<crate::record_flow::ClickSession>,
    },
    /// The writer is finalising the file.
    Finishing {
        pause: bool,
        click_log: crate::record_flow::ClickLogData,
        failure: Option<lumora_capture::CaptureError>,
    },
    /// Opening or exporting a recording draft, without a live stream.
    ProcessingRecording(u64),
    /// Scrolling capture: frames are being taken and stitched.
    Scrolling(Box<crate::scroll_flow::ScrollSession>),
}

impl Mode {
    /// For logs.
    pub fn name(&self) -> &'static str {
        match self {
            Mode::Idle => "idle",
            Mode::Preparing => "preparing",
            Mode::ExportingScroll => "exporting scroll",
            Mode::Recognizing { .. } => "recognizing",
            Mode::Selecting { .. } => "selecting",
            Mode::Countdown { .. } => "countdown",
            Mode::Recording { .. } => "recording",
            Mode::Finishing { .. } => "finishing",
            Mode::ProcessingRecording(_) => "processing recording",
            Mode::Scrolling(_) => "scrolling",
        }
    }
}

/// How long ScreenCaptureKit may take to answer before a capture is given
/// up (it normally answers in well under a second).
const PREPARE_TIMEOUT_SECS: f64 = 5.0;
const RECOGNITION_TIMEOUT_SECS: f64 = 30.0;

/// A user-visible outcome for [`App::notify`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Success(Msg),
    Warning(Msg),
    Error(Msg),
}

/// A capture shown in Quick Access.
pub struct CaptureRecord {
    /// Retained for screenshots saved from Quick Access after a temporary capture.
    pub source: Option<lumora_core::history::CaptureSource>,
    pub image: Option<CFRetained<CGImage>>,
    pub scale: f64,
    /// Quartz global points.
    pub frame: Rect,
    pub file: PathBuf,
    /// Whether `file` lives in the temp dir (Save moves it).
    pub temp: bool,
    pub video: bool,
    /// What re-editing starts from (screenshots only).
    pub editable: Option<Editable>,
}

/// The non-destructive state behind a screenshot: the original capture
/// plus the annotations last saved on it. Re-editing starts from here, and
/// the `.lumora` document next to the file is written from it.
pub struct Editable {
    /// The original capture (un-annotated, un-beautified).
    pub original: CFRetained<CGImage>,
    /// Pixels per point of `original`.
    pub scale: f64,
    /// `original` PNG-encoded, once known (kept byte-exact for documents
    /// opened from disk).
    pub png: Option<Arc<Vec<u8>>>,
    /// Annotations last saved; `None` = none drawn yet.
    pub document: Option<lumora_core::annotate::Document>,
    /// Beautify style last saved with it; `None` = follow Settings.
    pub beautify: Option<lumora_core::beautify::BeautifyStyle>,
    /// Unix seconds when the capture was taken.
    pub created_at: u64,
    /// Opened from a `.lumora` file: keep that file updated regardless of
    /// the "save editable document" setting.
    pub from_file: bool,
    /// PNG that supplied this original, or the first export of a new capture.
    /// An editor callback must never identify its image by path alone.
    pub history_file: Option<lumora_core::history::SourceFile>,
    /// Vision text recognised on `original`, shared by auto-redaction,
    /// Smart Redact and editor AI writing (see [`lumora_core::ocr::OcrCache`]).
    pub ocr: lumora_core::ocr::OcrCache,
}

impl Editable {
    pub fn new(original: CFRetained<CGImage>, scale: f64) -> Self {
        Editable {
            original,
            scale,
            png: None,
            document: None,
            beautify: None,
            created_at: crate::system::unix_now(),
            from_file: false,
            history_file: None,
            ocr: lumora_core::ocr::OcrCache::default(),
        }
    }

    /// Cache key for `image`: its address (the base never changes in place).
    pub fn ocr_key(image: &CGImage) -> usize {
        image as *const CGImage as usize
    }

    /// Cached OCR boxes for `base`, if it is this capture's original.
    pub fn cached_ocr(&self, base: &CGImage) -> Option<Arc<Vec<lumora_core::ocr::TextBox>>> {
        self.ocr.get(Self::ocr_key(base))
    }
}

pub struct App {
    pub mtm: MainThreadMarker,
    pub settings: RefCell<Settings>,
    pub(crate) settings_path: Option<PathBuf>,
    pub home: PathBuf,
    pub status: StatusBar,
    hotkeys: RefCell<HotkeyManager>,
    pub sink: EventSink,
    events: RefCell<VecDeque<UiEvent>>,
    drain_scheduled: Cell<bool>,
    pub mode: RefCell<Mode>,
    pub quick: QuickAccess,
    pub captures: RefCell<HashMap<u64, CaptureRecord>>,
    pins: RefCell<HashMap<u64, PinWindow>>,
    pub editors: RefCell<HashMap<u64, EditorWindow>>,
    toasts: ToastCenter,
    /// Actions whose shortcut another app already holds.
    hotkey_failures: RefCell<Vec<lumora_core::Action>>,
    pub settings_window: RefCell<Option<SettingsWindow>>,
    onboarding: RefCell<Option<Onboarding>>,
    onboarding_pending: Cell<bool>,
    /// Bumped every time a capture starts preparing; the watchdog only
    /// resets the generation it was armed for.
    prepare_gen: Cell<u64>,
    next_id: Cell<u64>,
    pub session: RefCell<RecordingSession>,
    pub checkpoint: RefCell<Option<lumora_capture::recorder::checkpoint::Checkpoint>>,
    /// A timed-out writer may still own pending.mp4 until its callback.
    pub finishing_movies: RefCell<HashSet<PathBuf>>,
    /// Running AI writing requests, by editor (capture) id.
    pub ai_jobs: RefCell<HashMap<u64, crate::ai_write_flow::AiJob>>,
    /// The Capture Text result panel (created on first use).
    pub text_panel: RefCell<Option<lumora_ui::text_result::TextResultPanel>>,
    /// Its running AI request.
    pub text_job: RefCell<Option<crate::ai_write_flow::AiJob>>,
    /// Open tutorial windows, by id.
    pub tutorials: RefCell<HashMap<u64, crate::tutorial_flow::OpenTutorial>>,
    /// Movies whose tutorial is being made.
    pub tutorial_busy: RefCell<std::collections::HashSet<PathBuf>>,
    /// Open transcript windows, by id.
    pub transcripts: RefCell<HashMap<u64, crate::transcribe_flow::OpenTranscript>>,
    /// Running transcriptions: movie → cancel flag.
    pub transcribe_jobs: RefCell<HashMap<PathBuf, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// Capture history: index, window and thumbnail cache.
    pub history: RefCell<crate::history_flow::HistoryState>,
    pub exports: RefCell<lumora_core::export::ExportQueue>,
    /// Serialize local copies, cleanup and revocation without blocking AppKit.
    pub share_busy: Cell<bool>,
    pub next_share_cleanup: Cell<Option<u64>>,
    /// Open trim / GIF windows, by id.
    pub trims: RefCell<crate::clip_flow::Trims>,
}

impl App {
    /// Cached OCR boxes of capture `id`'s original, when `base` is it.
    pub fn cached_ocr(&self, id: u64, base: &CGImage) -> Option<Arc<Vec<lumora_core::ocr::TextBox>>> {
        self.captures.borrow().get(&id)?.editable.as_ref()?.cached_ocr(base)
    }

    /// Keep the original runs in memory. Only explicitly supplied visible
    /// text may seed history, never the raw contents of the OCR cache.
    pub fn store_ocr(
        &self,
        id: u64,
        key: usize,
        boxes: Arc<Vec<lumora_core::ocr::TextBox>>,
        history_text: Option<String>,
    ) {
        let (file, identity, text) = {
            let mut caps = self.captures.borrow_mut();
            let Some(rec) = caps.get_mut(&id) else { return };
            let Some(ed) = rec.editable.as_mut() else { return };
            if Editable::ocr_key(&ed.original) != key {
                return;
            }
            ed.ocr.store(key, boxes);
            let Some(text) = history_text.filter(|_| !rec.temp) else { return };
            let Some(identity) = ed.history_file else { return };
            (rec.file.clone(), identity, text)
        };
        self.history_note_ocr(file, identity, text);
    }

    /// Login items skip the permission check, guide and launch toast.
    pub fn start(mtm: MainThreadMarker, delegate: &AppDelegate, at_login: bool) -> Rc<App> {
        let home = system::home_dir();
        let settings_path = Settings::default_path();
        let settings = settings_path.as_deref().map(Settings::load_or_default).unwrap_or_default();
        let lang = system::apply_language(settings.general.language);
        log::info!(
            "starting Lumora {} (settings: {:?}, language: {}, bundle: {}, log: {:?}, macOS {})",
            env!("CARGO_PKG_VERSION"),
            settings_path,
            lang.tag(),
            objc2_foundation::NSBundle::mainBundle().bundlePath(),
            crate::logger::log_path(),
            objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString(),
        );
        if let Some(term) = system::launched_from_terminal() {
            log::warn!(
                "launched from a terminal ({term}): macOS attributes Screen Recording requests to the terminal, \
                 not Lumora; open Lumora from Finder/Spotlight/Launchpad to grant it"
            );
        }

        let app = Rc::new_cyclic(|weak: &Weak<App>| {
            let w = weak.clone();
            let sink: EventSink = Rc::new(move |event| {
                if let Some(app) = w.upgrade() {
                    app.enqueue(event);
                }
            });
            App {
                mtm,
                status: StatusBar::new(mtm, delegate, &settings),
                quick: QuickAccess::new(mtm, sink.clone(), settings.general.quick_access_timeout),
                settings: RefCell::new(settings),
                settings_path,
                home,
                hotkeys: RefCell::new(HotkeyManager::new()),
                sink,
                events: RefCell::new(VecDeque::new()),
                drain_scheduled: Cell::new(false),
                mode: RefCell::new(Mode::Idle),
                captures: RefCell::new(HashMap::new()),
                pins: RefCell::new(HashMap::new()),
                editors: RefCell::new(HashMap::new()),
                toasts: ToastCenter::new(mtm),
                hotkey_failures: RefCell::new(Vec::new()),
                settings_window: RefCell::new(None),
                onboarding: RefCell::new(None),
                onboarding_pending: Cell::new(false),
                prepare_gen: Cell::new(0),
                next_id: Cell::new(1),
                session: RefCell::new(RecordingSession::default()),
                checkpoint: RefCell::new(None),
                finishing_movies: RefCell::new(HashSet::new()),
                ai_jobs: RefCell::new(HashMap::new()),
                text_panel: RefCell::new(None),
                text_job: RefCell::new(None),
                tutorials: RefCell::new(HashMap::new()),
                tutorial_busy: RefCell::new(std::collections::HashSet::new()),
                transcripts: RefCell::new(HashMap::new()),
                transcribe_jobs: RefCell::new(HashMap::new()),
                history: RefCell::new(Default::default()),
                exports: RefCell::new(Default::default()),
                share_busy: Cell::new(false),
                next_share_cleanup: Cell::new(Some(0)),
                trims: RefCell::new(HashMap::new()),
            }
        });
        APP.with(|a| *a.borrow_mut() = Rc::downgrade(&app));
        app.apply_hotkeys();
        system::clean_temp_dir(app.settings.borrow().save_folder(&app.home));
        app.start_share_cleanup();

        // Finish launching before activating any window. Pass the silent
        // preflight through to the panel, and never request access on launch.
        match Launch::decide(at_login, permission::has_screen_recording) {
            Launch::Quiet => {}
            Launch::Guide => {
                // Give the menu-bar app time to activate. A capture or menu
                // command in the meantime takes precedence over this guide.
                let weak = Rc::downgrade(&app);
                app.onboarding_pending.set(true);
                lumora_ui::util::schedule_timer(0.3, false, move || {
                    if let Some(app) = weak.upgrade() {
                        if app.onboarding_pending.replace(false) {
                            app.present_onboarding(false);
                        }
                    }
                    false
                });
            }
            Launch::Feedback => app.schedule_launch_feedback(),
        }
        app
    }

    /// Shortly after launch (once the menu bar has laid the item out), say
    /// that Lumora runs in the menu bar and list the main shortcuts. If the
    /// status item looks hidden, say where to turn it on and open Settings
    /// so there is something to click.
    fn schedule_launch_feedback(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        lumora_ui::util::schedule_timer(1.2, false, move || {
            if let Some(app) = weak.upgrade() {
                app.show_launch_feedback();
            }
            false
        });
    }

    fn show_launch_feedback(self: &Rc<Self>) {
        let summary = self.settings.borrow().shortcuts.launch_summary();
        if self.status.appears_visible() {
            let detail = summary.unwrap_or_else(|| tr(Msg::ToastRunningNoShortcuts).to_string());
            log::info!("launch toast: running in the menu bar");
            self.toasts.show_for(ToastKind::Success, tr(Msg::ToastRunningTitle), Some(&detail), 6.0);
        } else {
            log::warn!("status item does not appear to be visible");
            self.toasts.show_for(
                ToastKind::Warning,
                tr(Msg::ToastMenuBarHiddenTitle),
                Some(tr(Msg::ToastMenuBarHiddenDetail)),
                10.0,
            );
            self.show_settings();
        }
    }

    /// The user opened Lumora again (Finder, Spotlight, Launchpad) while it
    /// is running: show the onboarding without permission, Settings with it.
    pub fn handle_reopen(self: &Rc<Self>) {
        log::info!("reopen");
        if permission::has_screen_recording() {
            self.show_settings();
            NSApplication::sharedApplication(self.mtm).activate();
        } else {
            self.present_onboarding(false);
        }
    }

    /// Tell the user how something went, with a toast HUD.
    pub fn notify(&self, notice: Notice, detail: Option<String>) {
        // Repeating a capture or recording shortcut must not replace
        // Vision's progress with the generic "press Esc" overlay hint.
        if notice == Notice::Warning(Msg::ToastBusy) {
            if let Mode::Recognizing { progress, .. } = *self.mode.borrow() {
                self.toasts.show_for(ToastKind::Progress, tr(progress), None, RECOGNITION_TIMEOUT_SECS);
                return;
            }
        }
        let (kind, msg) = match notice {
            Notice::Success(m) => (ToastKind::Success, m),
            Notice::Warning(m) => (ToastKind::Warning, m),
            Notice::Error(m) => (ToastKind::Error, m),
        };
        log::info!("toast: {}{}", tr(msg), detail.as_deref().map(|d| format!(" — {d}")).unwrap_or_default());
        self.toasts.show(kind, tr(msg), detail.as_deref());
    }

    /// A toast with a ready-made (formatted) title.
    pub fn notify_text(&self, kind: ToastKind, title: &str, detail: Option<&str>) {
        log::info!("toast: {title}");
        self.toasts.show(kind, title, detail);
    }

    /// File inspection and passthrough export can block. Keep them out of
    /// the native writer watchdog and reject callbacks after shutdown.
    pub(crate) fn process_recording<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce() -> Result<T, lumora_capture::CaptureError> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
        let request = self.next_id();
        self.set_mode(Mode::ProcessingRecording(request));
        let weak = Rc::downgrade(self);
        lumora_ui::util::schedule_timer(0.25, false, move || {
            if let Some(app) = weak.upgrade() {
                if matches!(*app.mode.borrow(), Mode::ProcessingRecording(r) if r == request) {
                    app.toasts.show_for(
                        lumora_ui::toast::ToastKind::Progress,
                        tr(Msg::RecordingProcessing),
                        None,
                        60.0,
                    );
                }
            }
            false
        });
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated)).exec_async(
            move || {
                let result = work();
                on_main(move |app| {
                    if !matches!(*app.mode.borrow(), Mode::ProcessingRecording(r) if r == request) {
                        return;
                    }
                    app.toasts.clear_progress();
                    app.set_mode(Mode::Idle);
                    match result {
                        Ok(value) => done(app, value),
                        Err(e) => app.fail_with(Msg::ToastRecordingFailed, e),
                    }
                });
            },
        );
    }

    /// Finish only the active scroll export, leaving any later warning visible.
    pub(crate) fn end_scroll_export(&self) -> bool {
        if !matches!(*self.mode.borrow(), Mode::ExportingScroll) {
            return false;
        }
        self.toasts.clear_progress();
        self.set_mode(Mode::Idle);
        true
    }

    pub fn shutdown(&self) {
        self.exports.borrow_mut().cancel_remaining();
        // Do not cancel a writer with committed fragments on quit. If the
        // process exits before completion, the draft still holds pending.mp4.
        if let Mode::Recording { recorder: Some(recorder), timer, .. } = self.mode.replace(Mode::Idle) {
            timer.invalidate();
            recorder.stop(|_| {});
        }
        self.quick.dismiss_all();
        self.editors.borrow_mut().clear();
    }

    pub fn next_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    /// Replace the mode, dropping the old one *after* the borrow ends (its
    /// destructors may close windows that re-enter the app).
    pub fn set_mode(&self, mode: Mode) {
        if matches!(mode, Mode::Idle) {
            // Esc, selection timeout and failed starts must not attach this
            // checkpoint to a subsequent, unrelated recording.
            self.checkpoint.borrow_mut().take();
        }
        let old = self.mode.replace(mode);
        drop(old);
    }

    // -- commands -----------------------------------------------------------

    pub fn dispatch(self: &Rc<Self>, cmd: Command) {
        log::info!("command {cmd:?} (mode: {})", self.mode.borrow().name());
        match cmd {
            Command::CaptureArea => self.begin_selection(lumora_ui::events::OverlayMode::Capture, false),
            Command::CaptureWindow => self.begin_selection(lumora_ui::events::OverlayMode::Capture, true),
            Command::CaptureFullscreen => self.capture_fullscreen(),
            Command::CaptureText => self.begin_selection(lumora_ui::events::OverlayMode::Text, false),
            Command::ToggleRecording => self.toggle_recording(),
            Command::PauseRecording => self.pause_recording(),
            Command::ResumeRecording => self.choose_checkpoint(true),
            Command::RecoverRecording => self.choose_checkpoint(false),
            Command::OpenFolder => {
                let folder = self.settings.borrow().save_folder(&self.home);
                system::open_folder(&folder);
            }
            Command::ShowHistory => self.show_history(),
            Command::ManageExports => self.manage_exports(),
            Command::ManageShares => self.manage_shares(),
            Command::ScrollingCapture => self.toggle_scrolling_capture(),
            Command::OpenDocument => self.open_document_panel(),
            Command::MakeTutorial => self.choose_recording_for_tutorial(),
            Command::Transcribe => self.choose_recording_for_transcript(),
            Command::ShowSettings => self.show_settings(),
            Command::ShowOnboarding => self.show_onboarding(),
            Command::Quit => NSApplication::sharedApplication(self.mtm).terminate(None),
        }
    }

    /// Ensure Screen Recording permission; shows onboarding (brought to the
    /// front) and a toast when missing. Never fails silently.
    pub fn require_permission(self: &Rc<Self>) -> bool {
        if permission::has_screen_recording() {
            return true;
        }
        log::info!("capture refused: Screen Recording permission missing (preflight false)");
        self.present_onboarding(false);
        self.notify(Notice::Warning(Msg::ToastPermissionMissing), Some(tr(Msg::ToastPermissionMissingDetail).into()));
        false
    }

    /// Whether a new capture/recording/scroll session may start: the app is
    /// idle and Screen Recording is allowed. Every refusal is logged and
    /// shown. A session stuck in `Preparing` (ScreenCaptureKit never
    /// answered) is the watchdog's job, see [`App::begin_preparing`].
    pub fn ready_for_capture(self: &Rc<Self>, what: &str) -> bool {
        let mode = self.mode.borrow().name();
        if mode != "idle" {
            log::info!("{what} refused: busy ({mode})");
            self.notify(Notice::Warning(Msg::ToastBusy), Some(tr(Msg::ToastBusyDetail).into()));
            return false;
        }
        if !self.require_permission() {
            return false;
        }
        log::info!("{what}: starting");
        true
    }

    /// Vision has no reliable percentage. Hide the spinner for instant
    /// results and keep the timeout separate from ScreenCaptureKit's.
    pub fn begin_recognition(self: &Rc<Self>, progress: Msg, failure: Msg) -> u64 {
        let request = self.next_id();
        self.set_mode(Mode::Recognizing { request, progress });
        let weak = Rc::downgrade(self);
        lumora_ui::util::schedule_timer(0.15, false, move || {
            if let Some(app) = weak.upgrade() {
                if app.recognizing(request) {
                    app.toasts.show_for(ToastKind::Progress, tr(progress), None, RECOGNITION_TIMEOUT_SECS);
                }
            }
            false
        });
        let weak = Rc::downgrade(self);
        lumora_ui::util::schedule_timer(RECOGNITION_TIMEOUT_SECS, false, move || {
            if let Some(app) = weak.upgrade() {
                if app.end_recognition(request) {
                    app.notify(Notice::Error(failure), Some(tr(Msg::RecognitionTimedOut).into()));
                }
            }
            false
        });
        request
    }

    fn recognizing(&self, request: u64) -> bool {
        matches!(*self.mode.borrow(), Mode::Recognizing { request: id, .. } if id == request)
    }

    /// Consume a result at most once. A late callback cannot change the
    /// clipboard, save a screenshot or reset a later recording.
    pub fn end_recognition(&self, request: u64) -> bool {
        if !self.recognizing(request) {
            return false;
        }
        self.set_mode(Mode::Idle);
        self.toasts.clear_progress();
        true
    }

    /// Enter `Preparing` and arm a watchdog: if nothing moved the app out of
    /// this preparation within [`PREPARE_TIMEOUT_SECS`], reset to idle and
    /// say so (otherwise every later capture would be refused as busy).
    pub fn begin_preparing(self: &Rc<Self>, what: &'static str) -> u64 {
        self.set_mode(Mode::Preparing);
        self.arm_prepare_watchdog(what)
    }

    /// A timed-out screenshot must never reset a subsequent recording.
    pub fn on_prepared(generation: u64, handler: impl FnOnce(&Rc<App>) + Send + 'static) {
        on_main(move |app| {
            if app.prepare_gen.get() == generation && matches!(*app.mode.borrow(), Mode::Preparing) {
                handler(app);
            }
        });
    }

    /// Arm the watchdog for the `Preparing` state the app is already in.
    pub fn arm_prepare_watchdog(self: &Rc<Self>, what: &'static str) -> u64 {
        let gen = self.prepare_gen.get().wrapping_add(1);
        self.prepare_gen.set(gen);
        let weak = Rc::downgrade(self);
        lumora_ui::util::schedule_timer(PREPARE_TIMEOUT_SECS, false, move || {
            let Some(app) = weak.upgrade() else { return false };
            let stuck = app.prepare_gen.get() == gen && matches!(*app.mode.borrow(), Mode::Preparing);
            if stuck {
                log::error!("{what}: ScreenCaptureKit did not answer within {PREPARE_TIMEOUT_SECS} s; resetting");
                app.set_mode(Mode::Idle);
                app.notify(Notice::Error(Msg::ToastCaptureStalled), Some(tr(Msg::ToastCaptureStalledDetail).into()));
            }
            false
        });
        gen
    }

    /// macOS refused the capture although the preflight says it is allowed:
    /// the grant usually belongs to an older (differently signed) build.
    pub fn show_reset_permission_help(self: &Rc<Self>) {
        log::error!("screen capture refused although preflight says granted (stale TCC grant?)");
        lumora_ui::util::force_activate(self.mtm);
        let alert = objc2_app_kit::NSAlert::new(self.mtm);
        alert.setAlertStyle(objc2_app_kit::NSAlertStyle::Warning);
        alert.setMessageText(&objc2_foundation::NSString::from_str(tr(Msg::ResetPermissionTitle)));
        alert.setInformativeText(&objc2_foundation::NSString::from_str(tr(Msg::ResetPermissionBody)));
        alert.addButtonWithTitle(&objc2_foundation::NSString::from_str(tr(Msg::OpenSystemSettings)));
        alert.addButtonWithTitle(&objc2_foundation::NSString::from_str(tr(Msg::ResetPermissionClose)));
        if alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn {
            system::open_url(permission::SCREEN_RECORDING_SETTINGS_URL);
        }
    }

    // -- UI events ----------------------------------------------------------

    fn enqueue(&self, event: UiEvent) {
        self.events.borrow_mut().push_back(event);
        if !self.drain_scheduled.replace(true) {
            on_main(|app| app.drain_events());
        }
    }

    // A worker callback can run after the next click but before drain_events
    // assigns that click a request number.
    pub(crate) fn pending_history_copy_or_close(&self) -> bool {
        self.events.borrow().iter().any(|event| {
            matches!(
                event,
                UiEvent::History(
                    HistoryAction::Copy(_)
                        | HistoryAction::CopyText(..)
                        | HistoryAction::CopyOverview(..)
                        | HistoryAction::CopyFilteredOcr(..)
                        | HistoryAction::CopyVisibleText(..)
                        | HistoryAction::CopySelectedOcr(..)
                        | HistoryAction::CopySelectedJson(..)
                        | HistoryAction::CopySelectedTsv(..)
                        | HistoryAction::CopySelectedCsv(..)
                        | HistoryAction::CopySelectedPaths(..)
                        | HistoryAction::CopyFavoriteList(..)
                        | HistoryAction::CopyOcrMarkdown(..)
                        | HistoryAction::Closed
                )
            )
        })
    }

    // Both empty actions supersede feedback, but neither will publish a
    // replacement snapshot. Only a later edit or close can supersede that.
    pub(crate) fn pending_history_favorite_or_close(&self, include_hints: bool) -> bool {
        self.events.borrow().iter().any(|event| match event {
            UiEvent::History(HistoryAction::SetFavorite { .. } | HistoryAction::Closed) => true,
            UiEvent::History(HistoryAction::SetFavorites { paths, .. }) => include_hints || !paths.is_empty(),
            UiEvent::History(HistoryAction::FavoriteHint(_)) => include_hints,
            _ => false,
        })
    }

    pub(crate) fn pending_history_batch_tag_or_close(&self) -> bool {
        self.events.borrow().iter().any(|event| {
            matches!(
                event,
                UiEvent::History(
                    HistoryAction::SetTag { .. }
                        | HistoryAction::ReplaceTag { .. }
                        | HistoryAction::ClearCheckedTags(_)
                        | HistoryAction::EditDetails(_)
                        | HistoryAction::TagHint(_)
                        | HistoryAction::Closed
                )
            )
        })
    }

    fn drain_events(self: &Rc<Self>) {
        self.drain_scheduled.set(false);
        loop {
            let next = self.events.borrow_mut().pop_front();
            match next {
                Some(e) => self.handle_event(e),
                None => break,
            }
        }
    }

    fn handle_event(self: &Rc<Self>, event: UiEvent) {
        // Tag names are arbitrary user text, including both names in a merge.
        match &event {
            UiEvent::History(
                HistoryAction::SetTag { .. }
                | HistoryAction::ReplaceTag { .. }
                | HistoryAction::ClearCheckedTags(_)
                | HistoryAction::EditDetails(_)
                | HistoryAction::RenameTag { .. }
                | HistoryAction::DeleteTag { .. },
            ) => {
                log::debug!("ui event history tag edit");
            }
            _ => log::debug!("ui event {event:?}"),
        }
        match event {
            UiEvent::OverlayConfirmed { mode, target } => self.on_overlay_confirmed(mode, target),
            UiEvent::OverlayCancelled { .. } => {
                if matches!(*self.mode.borrow(), Mode::Selecting { .. }) {
                    self.set_mode(Mode::Idle);
                }
            }
            UiEvent::Card { id, action } => self.on_card_action(id, action),
            UiEvent::CardDismissed(id) => {
                // An open editor still needs the capture.
                if !self.editors.borrow().contains_key(&id) {
                    self.captures.borrow_mut().remove(&id);
                }
            }
            UiEvent::Editor { id, action } => self.on_editor(id, *action),
            UiEvent::PinClosed(id) => {
                self.pins.borrow_mut().remove(&id);
            }
            UiEvent::CountdownFinished => self.on_countdown_finished(),
            UiEvent::CountdownCancelled => self.cancel_recording_setup(),
            UiEvent::StopRecording => self.stop_recording(),
            UiEvent::ScrollCaptureDone => self.scroll_done_pressed(),
            UiEvent::ScrollCaptureCancel => self.cancel_scrolling_capture(),
            UiEvent::SettingsChanged(s) => self.apply_settings(*s),
            UiEvent::EditOcrRules => lumora_ui::ocr_rules::edit(self.mtm, self.settings_path.as_deref()),
            UiEvent::BeautifyChanged { from, style } => self.on_beautify_changed(from, *style),
            UiEvent::ShortcutRecording(on) => self.hotkeys.borrow_mut().suspend(on),
            UiEvent::Onboarding(id, action) => self.on_onboarding(id, action),
            UiEvent::TextResult(action) => self.on_text_result(action),
            UiEvent::Tutorial { id, action } => self.on_tutorial(id, action),
            UiEvent::Transcript { id, action } => self.on_transcript(id, action),
            UiEvent::History(action) => self.on_history(action),
            UiEvent::Trim { id, action } => self.on_trim(id, action),
            UiEvent::AiKeyRequested(provider) => self.on_ai_key_requested(provider),
            UiEvent::AiKeySave { provider, key } => self.on_ai_key_save(provider, key),
            UiEvent::AiTestConnection { id, settings, key } => self.on_ai_test_connection(id, *settings, key),
        }
    }

    fn on_card_action(self: &Rc<Self>, id: u64, action: CardAction) {
        match action {
            CardAction::Share => {
                // Release the borrow before the modal picker runs its event loop.
                let file = self.captures.borrow().get(&id).map(|rec| rec.file.clone());
                if let Some(file) = file {
                    self.share_capture(file);
                }
            }
            CardAction::Copy => {
                if let Some(rec) = self.captures.borrow().get(&id) {
                    match (&rec.image, rec.video) {
                        (Some(img), false) => {
                            // The record holds the plain capture; the file
                            // (and so the clipboard) gets the beautified one.
                            // Render (when on) and encode off the main thread,
                            // then put PNG data on the pasteboard.
                            let style = self.settings.borrow().beautify.clone();
                            let (img, scale, file) = (img.clone(), rec.scale, rec.file.clone());
                            DispatchQueue::global_queue(dispatch2::GlobalQueueIdentifier::QualityOfService(
                                dispatch2::DispatchQoS::UserInitiated,
                            ))
                            .exec_async(move || {
                                let out = lumora_capture::beautify_render::beautify_for_export(img, &style, scale);
                                match lumora_capture::image::png_bytes(&out, scale) {
                                    Ok(png) => on_main(move |_| {
                                        lumora_capture::clipboard::copy_png(&png, Some(&file));
                                    }),
                                    Err(e) => {
                                        log::warn!("PNG encode for copy failed, copying the bitmap: {e}");
                                        on_main(move |_| {
                                            lumora_capture::clipboard::copy_image(&out, scale, Some(&file))
                                        });
                                    }
                                }
                            });
                        }
                        _ => lumora_capture::clipboard::copy_file(&rec.file),
                    }
                }
                self.quick.dismiss(id);
            }
            CardAction::Save => {
                let folder = self.settings.borrow().save_folder(&self.home);
                let mut caps = self.captures.borrow_mut();
                if let Some(rec) = caps.get_mut(&id) {
                    if rec.temp {
                        let name = rec.file.file_name().map(PathBuf::from).unwrap_or_default();
                        let stem = name.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        let ext = name.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        let dest = lumora_core::filename::unique_path(&folder, &stem, &ext, |p| p.exists());
                        let _ = std::fs::create_dir_all(&folder);
                        if std::fs::rename(&rec.file, &dest)
                            .or_else(|_| std::fs::copy(&rec.file, &dest).map(|_| ()))
                            .is_ok()
                        {
                            // Sidecars (click log, tutorial) follow the movie.
                            if rec.video {
                                move_sidecars(&rec.file, &dest);
                                for o in self.tutorials.borrow_mut().values_mut().filter(|o| o.movie == rec.file) {
                                    o.movie = dest.clone();
                                }
                                for o in self.transcripts.borrow_mut().values_mut().filter(|o| o.movie == rec.file) {
                                    o.movie = dest.clone();
                                }
                            }
                            rec.file = dest.clone();
                            rec.temp = false;
                            let source = rec.source.clone().and_then(|s| s.for_image(&dest));
                            self.history_note_with_source(dest, source);
                        }
                    }
                    system::reveal_in_finder(&rec.file);
                }
                drop(caps);
                self.quick.dismiss(id);
            }
            CardAction::Pin => {
                let pin = self.captures.borrow().get(&id).and_then(|rec| {
                    let image = rec.image.clone()?;
                    let frame = lumora_ui::util::flip(rec.frame, self.mtm);
                    Some(PinWindow::show(self.mtm, id, image, frame, self.sink.clone()))
                });
                if let Some(pin) = pin {
                    self.pins.borrow_mut().insert(id, pin);
                }
                self.quick.dismiss(id);
            }
            CardAction::Delete => {
                let removed = self.captures.borrow_mut().remove(&id);
                if let Some(rec) = removed {
                    self.history_forget(rec.file.clone());
                    system::trash(&rec.file);
                    let doc = lumora_core::lumora_doc::doc_path_for(&rec.file);
                    if rec.editable.is_some() && doc.exists() {
                        system::trash(&doc);
                    }
                    if rec.video {
                        for side in recording_sidecars(&rec.file) {
                            if side.exists() {
                                system::trash(&side);
                            }
                        }
                    }
                }
                self.quick.dismiss(id);
            }
            CardAction::Open => {
                if let Some(rec) = self.captures.borrow().get(&id) {
                    open_file(&rec.file);
                }
            }
            CardAction::DraggedOut => self.quick.dismiss(id),
            CardAction::Tutorial => {
                let movie = self.captures.borrow().get(&id).map(|rec| rec.file.clone());
                if let Some(movie) = movie {
                    self.make_tutorial(movie);
                }
                self.quick.dismiss(id);
            }
            CardAction::Subtitles => {
                let movie = self.captures.borrow().get(&id).map(|rec| rec.file.clone());
                if let Some(movie) = movie {
                    self.open_or_transcribe(movie);
                }
                self.quick.dismiss(id);
            }
            CardAction::Trim => {
                let rec = self.captures.borrow().get(&id).map(|rec| (rec.file.clone(), rec.temp, rec.frame));
                if let Some((movie, temp, frame)) = rec {
                    self.open_trim(movie, temp, Some(frame));
                }
                self.quick.dismiss(id);
            }
            CardAction::Annotate => {
                self.open_editor(id);
                self.quick.dismiss(id);
            }
        }
    }

    // -- settings -------------------------------------------------------------

    pub(crate) fn show_settings(self: &Rc<Self>) {
        if let Some(w) = self.settings_window.borrow().as_ref() {
            if w.is_visible() {
                w.focus(self.mtm);
                return;
            }
        }
        let w = SettingsWindow::show(self.mtm, self.settings.borrow().clone(), self.home.clone(), self.sink.clone());
        w.set_unavailable(&self.hotkey_failures.borrow());
        *self.settings_window.borrow_mut() = Some(w);
    }

    fn apply_settings(self: &Rc<Self>, mut new: Settings) {
        // The settings window can predate edits made in Capture History.
        new.history_filters.clone_from(&self.settings.borrow().history_filters);
        let login_changed = new.general.launch_at_login != self.settings.borrow().general.launch_at_login;
        let language_changed = new.general.language != self.settings.borrow().general.language;
        *self.settings.borrow_mut() = new;
        let s = self.settings.borrow();
        if let Some(path) = &self.settings_path {
            if let Err(e) = s.save(path) {
                log::error!("saving settings failed: {e}");
            }
        }
        self.quick.set_timeout(s.general.quick_access_timeout);
        self.status.update_shortcuts(&s);
        if login_changed {
            if let Err(e) = system::set_launch_at_login(s.general.launch_at_login) {
                log::warn!("launch at login: {e}");
            }
        }
        let beautify = s.beautify.clone();
        let ai_enabled = s.ai.enabled;
        drop(s);
        for editor in self.editors.borrow().values() {
            editor.set_beautify(beautify.clone());
            editor.set_ai_enabled(ai_enabled);
        }
        if let Some(p) = self.text_panel.borrow().as_ref() {
            p.set_ai_enabled(ai_enabled);
        }
        self.apply_hotkeys();
        if language_changed {
            self.apply_language();
        }
        if let Some(guide) = self.onboarding.borrow().as_ref() {
            guide.update(guide.step(), self.onboarding_shortcut());
        }
        // Save folder, file-name template or retention may have changed.
        if self.history_open() {
            self.refresh_history();
        }
    }

    /// An editor's beautify panel changed the style: remember it (Settings,
    /// saved to disk) and push it to the other editors and the Settings
    /// window's snapshot.
    fn on_beautify_changed(self: &Rc<Self>, from: u64, style: lumora_core::beautify::BeautifyStyle) {
        let style = style.validated();
        {
            let mut s = self.settings.borrow_mut();
            if s.beautify == style {
                return;
            }
            s.beautify = style.clone();
        }
        if let Some(path) = &self.settings_path {
            if let Err(e) = self.settings.borrow().save(path) {
                log::error!("saving settings failed: {e}");
            }
        }
        for (id, editor) in self.editors.borrow().iter() {
            if *id != from {
                editor.set_beautify(style.clone());
            }
        }
        if let Some(w) = self.settings_window.borrow().as_ref() {
            w.set_beautify(style);
        }
    }

    /// Switch the UI language live: menus re-title, the Settings window is
    /// rebuilt in place. Open editors keep their language until reopened.
    fn apply_language(self: &Rc<Self>) {
        let lang = system::apply_language(self.settings.borrow().general.language);
        log::info!("language: {}", lang.tag());
        self.status.relabel();
        self.relabel_history();
        self.update_export_progress();
        let reopen = self.settings_window.borrow_mut().take();
        if let Some(old) = reopen.filter(|w| w.is_visible()) {
            let origin = old.origin();
            drop(old);
            self.show_settings();
            if let Some(w) = self.settings_window.borrow().as_ref() {
                w.set_origin(origin);
            }
        }
    }

    fn apply_hotkeys(&self) {
        let bindings = self.settings.borrow().shortcuts.bound();
        let failed = self.hotkeys.borrow_mut().set(bindings.clone());
        for a in &failed {
            log::warn!("shortcut for “{}” is in use by another app", a.title());
        }
        // Toast only for newly failing shortcuts, so re-applying settings
        // doesn't nag; the Shortcuts tab always shows the full picture.
        let previous = self.hotkey_failures.replace(failed.clone());
        if let Some(a) = failed.iter().find(|a| !previous.contains(a)) {
            if let Some((_, hk)) = bindings.iter().find(|(b, _)| b == a) {
                let detail = lumora_core::i18n::trf(Msg::ToastShortcutTakenDetail, &[hk]);
                self.notify(Notice::Warning(Msg::ToastShortcutTaken), Some(detail));
            }
        }
        if let Some(w) = self.settings_window.borrow().as_ref() {
            w.set_unavailable(&failed);
        }
    }

    // -- onboarding -----------------------------------------------------------

    fn onboarding_shortcut(&self) -> Option<Hotkey> {
        let action = lumora_core::Action::CaptureArea;
        self.settings.borrow().shortcuts.get(action).filter(|_| !self.hotkey_failures.borrow().contains(&action))
    }

    fn show_onboarding(&self) {
        self.present_onboarding(permission::has_screen_recording());
    }

    pub(crate) fn present_onboarding(&self, allowed: bool) {
        self.onboarding_pending.set(false);
        let shortcut = self.onboarding_shortcut();
        if let Some(guide) = self.onboarding.borrow().as_ref() {
            guide.update(guide.step().checked(allowed), shortcut);
            guide.bring_to_front(self.mtm);
            return;
        }
        let guide = Onboarding::show(self.mtm, self.sink.clone(), self.next_id(), Step::open(allowed), shortcut);
        log::info!("onboarding shown, {}", guide.diagnostics(self.mtm));
        let id = guide.id();
        *self.onboarding.borrow_mut() = Some(guide);
        // One visibility retry for menu-bar launches. Never poll TCC or
        // bring a replacement window forward on an old timer.
        lumora_ui::util::schedule_timer(1.0, false, move || {
            with_app(|app| {
                if let Some(guide) = app.onboarding.borrow().as_ref().filter(|g| g.id() == id) {
                    if !guide.is_visible() {
                        guide.bring_to_front(app.mtm);
                    }
                }
            });
            false
        });
    }

    // Events are queued, and the system request can run a nested event
    // loop. Neither a closing window nor its callbacks own the next guide.
    fn onboarding_step(&self, id: u64) -> Option<Step> {
        self.onboarding.borrow().as_ref().filter(|g| g.id() == id).map(Onboarding::step)
    }

    fn update_onboarding(&self, id: u64, step: Step) {
        if let Some(guide) = self.onboarding.borrow().as_ref().filter(|g| g.id() == id) {
            guide.update(step, self.onboarding_shortcut());
        }
    }

    fn on_onboarding(&self, id: u64, action: OnboardingAction) {
        let Some(step) = self.onboarding_step(id) else { return };
        match action {
            OnboardingAction::RequestAccess => {
                if step != Step::Intro {
                    return;
                }
                self.update_onboarding(id, Step::Requesting);
                // Never hold a RefCell borrow across a system dialog.
                let granted = permission::request_screen_recording();
                if self.onboarding_step(id) != Some(Step::Requesting) {
                    return;
                }
                if granted {
                    self.update_onboarding(id, Step::Requesting.resolved(true));
                    return;
                }
                // Some builds need one actual SCK query for TCC to list
                // Lumora. Never open System Settings from a late callback.
                permission::probe_screen_capture(move |ok| {
                    on_main(move |app| {
                        if app.onboarding_step(id) == Some(Step::Requesting) {
                            // Capture uses preflight as its gate even if SCK
                            // returned content. Keep the guide consistent.
                            log::info!("onboarding capture probe finished (ok: {ok})");
                            let allowed = permission::has_screen_recording();
                            app.update_onboarding(id, Step::Requesting.resolved(allowed));
                        }
                    });
                });
            }
            OnboardingAction::Returned | OnboardingAction::CheckAgain => {
                let allowed = permission::has_screen_recording();
                // Explicit refresh also lets the user recover from a
                // stalled probe. A focus event alone must not cancel it.
                let next = if action == OnboardingAction::CheckAgain && step == Step::Requesting {
                    step.resolved(allowed)
                } else {
                    step.checked(allowed)
                };
                self.update_onboarding(id, next);
            }
            OnboardingAction::OpenSystemSettings => system::open_url(permission::SCREEN_RECORDING_SETTINGS_URL),
            OnboardingAction::Relaunch => {
                if matches!(step, Step::Granted | Step::Settings) {
                    system::relaunch(self.mtm);
                }
            }
            OnboardingAction::Dismiss => {
                let guide = self.onboarding.borrow_mut().take();
                drop(guide);
            }
        }
    }
}

/// Everything Lumora keeps next to a recording: click log, tutorial steps,
/// tutorial images folder and transcript.
fn recording_sidecars(movie: &std::path::Path) -> [PathBuf; 4] {
    [
        lumora_core::click_log::sidecar_path(movie),
        lumora_core::tutorial::sidecar_path(movie),
        lumora_core::tutorial::image_dir(movie),
        lumora_core::transcript::sidecar_path(movie),
    ]
}

/// Rename `a` to `b`, falling back to copy-then-delete across volumes
/// (folders copied recursively). Best effort.
fn move_path(a: &std::path::Path, b: &std::path::Path) -> std::io::Result<()> {
    fn copy_all(a: &std::path::Path, b: &std::path::Path) -> std::io::Result<()> {
        if std::fs::symlink_metadata(a)?.is_dir() {
            std::fs::create_dir_all(b)?;
            for e in std::fs::read_dir(a)? {
                let e = e?;
                copy_all(&e.path(), &b.join(e.file_name()))?;
            }
            Ok(())
        } else {
            std::fs::copy(a, b).map(|_| ())
        }
    }
    if std::fs::rename(a, b).is_ok() {
        return Ok(());
    }
    copy_all(a, b)?;
    // The copy is complete; a leftover original is only scratch-folder litter.
    let _ = if a.is_dir() { std::fs::remove_dir_all(a) } else { std::fs::remove_file(a) };
    Ok(())
}

/// Move a recording's sidecars (click log, tutorial steps + images,
/// transcript) along with it when Save takes it out of the scratch folder.
/// The movie may get a new unique name, so `steps.json` is rewritten to point
/// at the renamed `<stem>.tutorial/` folder.
fn move_sidecars(from: &std::path::Path, to: &std::path::Path) {
    for (a, b) in recording_sidecars(from).into_iter().zip(recording_sidecars(to)) {
        if a.exists() && !b.exists() && move_path(&a, &b).is_err() {
            log::warn!("could not move {}", a.display());
        }
    }
    let steps = lumora_core::tutorial::sidecar_path(to);
    if let Ok(mut t) = std::fs::read_to_string(&steps)
        .map_err(|_| ())
        .and_then(|j| lumora_core::tutorial::Tutorial::from_json(&j).map_err(|_| ()))
    {
        if t.relocate(from, to) && std::fs::write(&steps, t.to_json()).is_err() {
            log::warn!("could not update {}", steps.display());
        }
    }
}
