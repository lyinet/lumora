//! Scrolling capture: choose an area (live overlay), then the user scrolls
//! while Lumora screenshots that area and stitches the frames that moved
//! (`lumora_core::scroll_capture`). Frames follow the user's scroll-wheel /
//! trackpad events inside the area (a global `NSEvent` monitor, see
//! `lumora_ui::scroll_monitor`; `lumora_core::scroll_trigger` decides when),
//! with a timer as fallback for scrolling that sends no wheel events; the
//! wheel deltas go to the stitcher as hints. No synthetic scroll events and
//! no extra permission. Done / ↩ (or the shortcut again) hands the tall
//! image to the normal capture pipeline; Cancel / Esc drops it.
//!
//! The session never ends on its own before the content has scrolled:
//! identical frames, in-place changes (a click that focuses the window, a
//! hover, a caret) and single failed frames are skipped. After scrolling
//! started it stops by itself only at the height cap or after
//! [`LOST_LIMIT`] frames in a row that line up with nothing. Screenshot
//! failures are retried and then pause the session so the stitched content is
//! still available for Done or for recovery with another scroll.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_capture::content::ShareableContent;
use lumora_capture::screenshot::{self, ShotTarget};
use lumora_capture::CaptureError;
use lumora_core::geometry::Rect;
use lumora_core::history::CaptureSource;
use lumora_core::i18n::{tr, Msg};
use lumora_core::scroll_capture::{
    Frame, MatchInfo, Push, ScrollHint, ScrollStitcher, Summary, LOST_LIMIT, MAX_HEIGHT,
};
use lumora_core::scroll_trigger::{self, CaptureRecovery, ScrollScheduler, Trigger, WheelDelta, POLL_INTERVAL};
use lumora_core::selection::Target;
use lumora_ui::recording_hud::RecordingBorder;
use lumora_ui::scroll_hud::ScrollControl;
use lumora_ui::scroll_monitor::{ScrollMonitor, WheelInfo};
use lumora_ui::toast::ToastKind;
use lumora_ui::util;
use objc2::rc::Retained;
use objc2_foundation::NSTimer;

use crate::app::{on_main, App, Mode, Notice};

/// Wheel events logged one by one (debug) before only the frames are.
const DEBUG_EVENTS: usize = 40;

/// Seconds after the first content fetch before the one frames use, so the
/// control and border are on screen in it.
const CONTENT_REFETCH: f64 = 0.12;

/// Done arriving sooner than this after the control appeared is the tail of
/// the selection gesture (a held ↩, a double-click's second up), not the
/// user finishing: ignored.
const DONE_ARMING: f64 = 0.35;

/// What one frame did, reported to the main thread.
struct FrameOutcome {
    push: Push,
    frames: usize,
    scrolled: bool,
    /// How the frame was matched (offset, fixed bands, scores).
    matched: Option<MatchInfo>,
    /// Counts so far.
    summary: Summary,
    /// Pixels per point of the frame.
    scale: f64,
    /// Why the frame was taken.
    trigger: Trigger,
}

/// Restarted / lost frames logged at info (with how they were matched)
/// before the rest go to debug only.
const INFO_FRAMES: usize = 5;

/// State the capture callbacks (any queue) share with the main thread.
struct Shared {
    /// The stitch so far and the frames' pixels per point.
    stitch: Mutex<(ScrollStitcher, f64)>,
    /// Done or cancelled: late frames are ignored.
    stopped: AtomicBool,
    /// Fetched after our chrome is on screen (refetched once), so it is
    /// excluded.
    content: Mutex<Option<Arc<ShareableContent>>>,
}

/// A running scrolling capture (lives in [`Mode::Scrolling`]).
pub struct ScrollSession {
    source: Option<CaptureSource>,
    control: ScrollControl,
    _border: RecordingBorder,
    timer: Retained<NSTimer>,
    shared: Arc<Shared>,
    /// When frames are taken (main thread only).
    scheduler: RefCell<ScrollScheduler>,
    /// Wheel events from other apps; removed with the session.
    _monitor: ScrollMonitor,
    /// The captured area, global top-left points, whole pixels.
    area: Rect,
    /// The same area in AppKit global points (wheel events' space).
    appkit_area: Rect,
    started: std::time::Instant,
    /// Set on the main thread until the result has updated the scheduler.
    busy: Cell<bool>,
}

impl std::fmt::Debug for ScrollSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScrollSession").field("area", &self.area).finish_non_exhaustive()
    }
}

impl App {
    /// The menu item / shortcut: choose an area, or finish the running one.
    pub fn toggle_scrolling_capture(self: &Rc<Self>) {
        let scrolling = matches!(*self.mode.borrow(), Mode::Scrolling(_));
        if scrolling {
            self.finish_scrolling_capture("shortcut or menu pressed again", None);
        } else {
            self.begin_selection(lumora_ui::events::OverlayMode::Scroll, false);
        }
    }

    /// The overlay chose `target`: show the control and start taking frames.
    pub fn begin_scrolling(self: &Rc<Self>, content: &ShareableContent, target: Target) {
        let (wanted, kind, source) = match target {
            Target::Area(r) => (r, "area", None),
            Target::Window(w) => (w.frame, "window", CaptureSource::from_window(w.app_name, w.title)),
            Target::Display(frame) => (frame, "display", None),
        };
        // One display per capture (the frames come from one display's stream).
        let Some((area, _)) = content
            .display_for_rect(wanted)
            .and_then(|d| wanted.intersection(&d.frame).map(|a| (a.integral(d.scale), d.scale)))
        else {
            return self.fail(CaptureError::TargetGone("display"));
        };
        let appkit = util::flip(area, self.mtm);
        let border = RecordingBorder::show_with(self.mtm, appkit, lumora_ui::tokens::color::ACCENT);
        let visible = util::screen_under_mouse(self.mtm).map(|s| util::rect(s.visibleFrame())).unwrap_or(appkit);
        let control = ScrollControl::show(self.mtm, visible, appkit, self.sink.clone());
        let shared = Arc::new(Shared {
            stitch: Mutex::new((ScrollStitcher::new(MAX_HEIGHT), 1.0)),
            stopped: AtomicBool::new(false),
            content: Mutex::new(None),
        });
        let weak = Rc::downgrade(self);
        let timer = util::schedule_timer(POLL_INTERVAL, true, move || {
            let Some(app) = weak.upgrade() else { return false };
            app.scroll_tick()
        });
        let weak = Rc::downgrade(self);
        let monitor = ScrollMonitor::start(self.mtm, move |w| {
            if let Some(app) = weak.upgrade() {
                app.on_wheel(w);
            }
        });
        log::info!(
            "scrolling capture started on a {kind}: {area:?}; scroll-wheel monitor {}",
            if monitor.is_active() { "on" } else { "unavailable, timer only" }
        );
        self.set_mode(Mode::Scrolling(Box::new(ScrollSession {
            source,
            control,
            _border: border,
            timer,
            shared: shared.clone(),
            scheduler: RefCell::new(ScrollScheduler::default()),
            _monitor: monitor,
            area,
            appkit_area: appkit,
            started: std::time::Instant::now(),
            busy: Cell::new(false),
        })));
        // Frames start once content is fetched with our chrome on screen.
        // Captures exclude Lumora as an application, so its windows never
        // show; the snapshot is still refetched once the control and border
        // have been ordered in, so the window-list fallback (Lumora not
        // listed as an application) covers them too.
        self.fetch_scroll_content(true, shared);
    }

    /// Fetch the content frames are taken from. `first`: refetch once more
    /// after a short delay, once the control and border are surely on screen.
    fn fetch_scroll_content(self: &Rc<Self>, first: bool, shared: Arc<Shared>) {
        ShareableContent::fetch(move |res| {
            on_main(move |app| match res {
                // A cancelled session's late fetch must never populate or
                // tear down a subsequent session.
                _ if shared.stopped.load(Ordering::Acquire) => {}
                Ok(c) => {
                    let mode = app.mode.borrow();
                    let Mode::Scrolling(s) = &*mode else { return };
                    if first {
                        let weak = Rc::downgrade(app);
                        let _ = util::schedule_timer(CONTENT_REFETCH, false, move || {
                            if let Some(app) = weak.upgrade() {
                                if !shared.stopped.load(Ordering::Acquire) {
                                    app.fetch_scroll_content(false, shared.clone());
                                }
                            }
                            false
                        });
                        return;
                    }
                    let own = c.own_window_ids();
                    let control = s.control.window_number();
                    log::info!(
                        "scrolling capture: content ready; Lumora excluded as an app: {}; own windows {:?} (control {}{})",
                        c.excludes_own_app(),
                        own,
                        control,
                        if s.control.is_inside_area() { ", inside the area, ignoring the mouse" } else { ", outside the area" },
                    );
                    if let Ok(mut slot) = s.shared.content.lock() {
                        *slot = Some(Arc::new(c));
                    };
                }
                Err(e) => {
                    if app.end_scrolling(Mode::Idle).is_some() {
                        log::info!("scrolling capture ended: shareable content failed: {e}");
                        app.fail(e);
                    }
                }
            })
        });
    }

    /// A wheel event anywhere: count it if it is over the area.
    fn on_wheel(self: &Rc<Self>, w: WheelInfo) {
        let mode = self.mode.borrow();
        let Mode::Scrolling(s) = &*mode else { return };
        let Ok(mut sched) = s.scheduler.try_borrow_mut() else { return };
        if !scroll_trigger::in_area(&s.appkit_area, w.point) {
            sched.ignored();
            return;
        }
        let paused = sched.paused();
        sched.wheel(s.started.elapsed().as_secs_f64(), w.event);
        if paused && !sched.paused() {
            s.control.set_state(Msg::ScrollPrompt);
            log::info!("scrolling capture: resumed after a frame failure");
        }
        if sched.counts().events <= DEBUG_EVENTS {
            log::debug!(
                "scrolling capture: wheel Δy {:.1} {}{}",
                w.event.delta_y,
                if w.event.precise { "pt" } else { "lines" },
                if w.event.momentum_end {
                    " (momentum end)"
                } else if w.event.momentum {
                    " (momentum)"
                } else {
                    ""
                }
            );
        }
    }

    /// Take the next frame if the scheduler wants one and none is in
    /// flight. `false` stops the timer (the session ended).
    fn scroll_tick(self: &Rc<Self>) -> bool {
        let mode = self.mode.borrow();
        let Mode::Scrolling(s) = &*mode else { return false };
        let content = match s.shared.content.lock() {
            Ok(c) => c.clone(),
            Err(_) => return false,
        };
        let Some(content) = content else { return true };
        if s.busy.get() {
            return true;
        }
        let now = s.started.elapsed().as_secs_f64();
        let Ok(mut sched) = s.scheduler.try_borrow_mut() else { return true };
        let Some(trigger) = sched.poll(now) else { return true };
        s.busy.set(true);
        let delta = sched.captured(now, trigger);
        drop(sched);
        if trigger.is_scroll() {
            log::debug!(
                "scrolling capture: frame by {} at {now:.2} s; wheel Δy {:.1} {} over {} event(s)",
                trigger.label(),
                delta.delta_y,
                if delta.precise { "pt" } else { "lines" },
                delta.events
            );
        }
        self.take_scroll_frame(s, content, trigger, delta);
        true
    }

    /// Screenshot the area and stitch it (off the main thread).
    fn take_scroll_frame(
        self: &Rc<Self>,
        s: &ScrollSession,
        content: Arc<ShareableContent>,
        trigger: Trigger,
        delta: WheelDelta,
    ) {
        let shared = s.shared.clone();
        let opts = self.shot_options();
        screenshot::capture(&content, ShotTarget::Area(s.area), opts, move |res| {
            if shared.stopped.load(Ordering::Acquire) {
                return;
            }
            let outcome = res.and_then(|shot| {
                let (w, h, px) = lumora_capture::image::try_bgra_pixels(&shot.image)?;
                let frame = Frame::new(w, h, 4, px).ok_or(CaptureError::Empty)?;
                let mut st = shared
                    .stitch
                    .lock()
                    .map_err(|_| CaptureError::Framework("scrolling stitch lock poisoned".into()))?;
                if shared.stopped.load(Ordering::Acquire) {
                    return Err(CaptureError::Cancelled);
                }
                let hint = ScrollHint::from_wheel(&delta, shot.scale);
                let push = st.0.push_hinted(frame, hint);
                if push != Push::Mismatch {
                    st.1 = shot.scale;
                }
                Ok(FrameOutcome {
                    push,
                    frames: st.0.frames(),
                    scrolled: st.0.scrolled(),
                    matched: st.0.last_match().copied(),
                    summary: st.0.summary(),
                    scale: shot.scale,
                    trigger,
                })
            });
            on_main(move |app| {
                if !shared.stopped.load(Ordering::Acquire) {
                    app.on_scroll_frame(outcome);
                }
            });
        });
    }

    fn on_scroll_frame(self: &Rc<Self>, outcome: Result<FrameOutcome, CaptureError>) {
        let mode = self.mode.borrow();
        let Mode::Scrolling(s) = &*mode else { return };
        let now = s.started.elapsed().as_secs_f64();
        let o = match outcome {
            Ok(o) => o,
            Err(CaptureError::ImageTooLarge) => {
                drop(mode);
                self.scroll_image_too_large();
                return;
            }
            Err(e) => {
                let recovery = s.scheduler.borrow_mut().frame_failed(now);
                s.busy.set(false);
                match recovery {
                    CaptureRecovery::Retry { delay } => {
                        s.control.set_state(Msg::ScrollRetrying);
                        log::info!("scrolling capture: frame failed, retrying in {delay:.2}s: {e}");
                    }
                    CaptureRecovery::Pause => {
                        s.control.set_state(Msg::ScrollPaused);
                        log::info!("scrolling capture paused after repeated failures; keeping the stitch: {e}");
                        let detail = if s.shared.stitch.lock().is_ok_and(|st| st.0.frames() > 0) {
                            Msg::ToastScrollPausedDetail
                        } else {
                            Msg::ToastScrollRetryDetail
                        };
                        drop(mode);
                        self.notify(Notice::Warning(Msg::ToastScrollPaused), Some(tr(detail).into()));
                    }
                }
                return;
            }
        };
        let mut sched = s.scheduler.borrow_mut();
        sched.frame_succeeded();
        // Motion on a timer frame (keys, scroll bar) keeps the timer fast.
        if o.trigger == Trigger::Fallback && matches!(o.push, Push::Appended(_) | Push::Prepended(_) | Push::Moved) {
            sched.moved_without_wheel(now);
        }
        drop(sched);
        s.busy.set(false);
        s.control.set_state(Msg::ScrollPrompt);
        s.control.set_progress(o.frames, o.summary.height);
        drop(mode);

        let FrameOutcome { push, frames, scrolled, matched, summary, scale, trigger } = o;
        let matched = matched.map_or_else(|| "first frame".to_string(), |m| m.to_string());
        log::debug!(
            "scrolling capture: frame {} ({}): {push:?}; {matched}; {}x{} px @{scale}x, {frames} kept",
            summary.pushed,
            trigger.label(),
            summary.width,
            summary.height
        );
        self.on_scroll_push(push, frames, scrolled, &matched, &summary);
    }

    fn scroll_image_too_large(self: &Rc<Self>) {
        if self.end_scrolling(Mode::Idle).is_some() {
            self.fail(CaptureError::ImageTooLarge);
        }
    }

    /// React to what the stitcher did with a frame (logs at info only what
    /// helps a report; every frame is logged at debug).
    fn on_scroll_push(self: &Rc<Self>, push: Push, frames: usize, scrolled: bool, matched: &str, summary: &Summary) {
        match push {
            Push::TooLarge => self.scroll_image_too_large(),
            Push::Capped(_) if scrolled => {
                self.finish_scrolling_capture("height cap reached", Some((Msg::ToastScrollCapped, None)));
            }
            Push::Capped(_) => {
                log::info!("scrolling capture: the area alone reaches the height cap; waiting for Done");
            }
            Push::NoOverlap => {
                self.finish_scrolling_capture(
                    &format!("{LOST_LIMIT} frames in a row lined up with nothing"),
                    Some((Msg::ToastScrollNoOverlap, Some(Msg::ToastScrollNoOverlapDetail))),
                );
            }
            Push::Restarted if summary.restarted <= INFO_FRAMES => {
                log::info!(
                    "scrolling capture: content changed before any scroll, not as a scroll; restarted ({matched})"
                );
            }
            Push::Lost(n) if summary.lost <= INFO_FRAMES => {
                log::info!("scrolling capture: frame lined up with nothing ({n} in a row; {matched})");
            }
            Push::Mismatch => log::info!("scrolling capture: frame of another size skipped"),
            Push::Appended(rows) => log::debug!("scrolling capture: +{rows} rows below ({frames} frames)"),
            Push::Prepended(rows) => log::debug!("scrolling capture: +{rows} rows above ({frames} frames)"),
            Push::Restarted | Push::Lost(_) | Push::Started | Push::Unchanged | Push::Moved => {}
        }
    }

    /// Done / ↩ on the control. Ignored in the first [`DONE_ARMING`]
    /// seconds (the tail of the selection gesture).
    pub fn scroll_done_pressed(self: &Rc<Self>) {
        let age = match &*self.mode.borrow() {
            Mode::Scrolling(s) => s.started.elapsed().as_secs_f64(),
            _ => return,
        };
        if age < DONE_ARMING {
            log::info!("scrolling capture: Done {age:.2} s after the control appeared; ignored (selection gesture)");
            return;
        }
        self.finish_scrolling_capture("Done or ↩ pressed", None);
    }

    /// Stop taking frames and close the chrome; returns the session.
    fn end_scrolling(&self, next: Mode) -> Option<Box<ScrollSession>> {
        if !matches!(*self.mode.borrow(), Mode::Scrolling(_)) {
            return None;
        }
        let Mode::Scrolling(s) = self.mode.replace(next) else { return None };
        s.shared.stopped.store(true, Ordering::Release);
        s.timer.invalidate();
        Some(s)
    }

    /// Stitch what we have and send it down the capture pipeline. `reason`
    /// is logged.
    fn finish_scrolling_capture(self: &Rc<Self>, reason: &str, warning: Option<(Msg, Option<Msg>)>) {
        let Some(session) = self.end_scrolling(Mode::ExportingScroll) else { return };
        let ScrollSession { shared, area, started, scheduler, source, .. } = *session;
        let triggers = scheduler.into_inner().counts();
        log::info!("scrolling capture finished after {:.1} s: {reason}; {triggers}", started.elapsed().as_secs_f64());
        if let Some((title, detail)) = warning {
            self.notify(Notice::Warning(title), detail.map(|msg| tr(msg).into()));
        } else {
            self.notify_text(ToastKind::Progress, tr(Msg::ToastScrollExporting), None);
        }
        DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated)).exec_async(
            move || {
                // Waits for a frame still being stitched.
                let taken = shared
                    .stitch
                    .lock()
                    .map(|mut st| (std::mem::replace(&mut st.0, ScrollStitcher::new(1)), st.1))
                    .ok();
                let result = match taken {
                    Some((st, scale)) if st.frames() > 0 => {
                        log::info!(
                            "scrolling capture summary: {} frame(s), {} px; {}; last match: {}",
                            st.frames(),
                            st.height(),
                            st.summary(),
                            st.last_match().map_or_else(|| "none".to_string(), |m| m.to_string())
                        );
                        match st.into_image_checked() {
                            Some((w, h, px)) => {
                                lumora_capture::image::from_bgra(w, h, &px).map(|img| (img, scale, w, h))
                            }
                            None => Err(CaptureError::ImageTooLarge),
                        }
                    }
                    _ => Err(CaptureError::Empty),
                };
                on_main(move |app| {
                    if !app.end_scroll_export() {
                        return;
                    }
                    match result {
                        Ok((img, scale, w, h)) => {
                            let s = if scale > 0.0 { scale } else { 1.0 };
                            let frame = Rect::new(area.min_x(), area.min_y(), w as f64 / s, h as f64 / s);
                            app.finish_capture(img, s, frame, source);
                        }
                        Err(e) => app.fail(e),
                    }
                });
            },
        );
    }

    /// Cancel / Esc: throw the frames away.
    pub fn cancel_scrolling_capture(self: &Rc<Self>) {
        if self.end_scrolling(Mode::Idle).is_some() {
            log::info!("scrolling capture cancelled (Cancel or Esc)");
        }
    }
}
