//! Screen recording: `SCStream` → `AVAssetWriter` (MP4, H.264 or HEVC).
//!
//! ```text
//!  SCStream ──(sample buffers on `com.lumora.recorder` serial queue)──▶ StreamOutput
//!                                                                         │
//!                                     first complete frame starts session │
//!                                                                         ▼
//!                                         AVAssetWriter ◀── video / system audio / mic inputs
//! ```
//!
//! All writer access happens on the single serial sample queue (or, during
//! stop, strictly after the stream has stopped delivering), which is what
//! makes the `SendBox` wrappers sound.
//!
//! Our own windows (recording border, stop control, HUDs) are excluded by
//! excluding Lumora as an application
//! (`SCContentFilter(display:excludingApplications:exceptingWindows:)`), so
//! they are visible to the user but never appear in the video — except the
//! window numbers listed in
//! [`RecordOptions::allow_windows`] (the click-ripple overlays) in display or
//! area mode. A desktop-independent window target records only that window.
//!
//! Microphone: on macOS 15+ ScreenCaptureKit delivers it; on macOS 14 an
//! `AVCaptureSession` ([`crate::mic`]) delivers it on the same serial queue,
//! retimed from its synchronisation clock to the host clock SC uses.

pub mod checkpoint;
mod video_retry;

use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use lumora_core::geometry::Rect;
use lumora_core::settings::{Codec, Recording};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVFileTypeMPEG4, AVMediaTypeAudio, AVMediaTypeVideo,
    AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC,
    AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey, AVVideoHeightKey,
    AVVideoMaxKeyFrameIntervalKey, AVVideoProfileLevelH264HighAutoLevel, AVVideoProfileLevelKey, AVVideoWidthKey,
};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSObject, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCFrameStatus, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
    SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};

use self::video_retry::{capture_queue_depth, Retry, VideoRetry};
use crate::content::{ns_error, rect_from_cg, rect_to_cg, ShareableContent};
use crate::{CaptureError, SendBox};

/// `kCVPixelFormatType_32BGRA` ('BGRA').
const PIXEL_FORMAT_BGRA: u32 = 0x4247_5241;
/// `kAudioFormatMPEG4AAC` ('aac ').
const AUDIO_FORMAT_AAC: u32 = 0x6161_6320;

/// What and how to record.
#[derive(Debug, Clone)]
pub struct RecordOptions {
    /// Display to record (`CGDirectDisplayID`).
    pub display_id: u32,
    /// A desktop-independent window target. `None` means display/area mode.
    pub window_id: Option<u32>,
    /// Sub-rectangle in global top-left points; `None` records the display.
    /// Ignored when `window_id` is set.
    pub area: Option<Rect>,
    pub settings: Recording,
    /// Destination `.mp4`; must not exist yet.
    pub output: PathBuf,
    /// Lumora window numbers that must appear in display/area video (click
    /// ripples). Desktop-independent window captures do not use this list.
    pub allow_windows: Vec<u32>,
}

/// Asynchronous notifications from a running recorder (arbitrary queue).
#[derive(Debug, Clone, PartialEq)]
pub enum RecorderEvent {
    /// The first frame was written; the clock is running. `host_time` is
    /// that frame's presentation time on the host clock (seconds), the
    /// zero point of the movie's timeline.
    Started { host_time: f64 },
    /// The microphone could not be started (permission denied, device
    /// gone…); recording continues without it.
    MicUnavailable(CaptureError),
    /// The stream stopped unexpectedly (display unplugged, permission
    /// revoked…). The partial file is finalised if possible.
    Failed(CaptureError),
}

type EventSink = Box<dyn Fn(RecorderEvent) + Send + Sync>;

enum Append {
    Done(Option<f64>),
    Busy,
}

struct WriterState {
    // At most one retained screen surface, accessed under the writer lock.
    retry: VideoRetry<SendBox<Retained<CMSampleBuffer>>>,
    writer: SendBox<Retained<AVAssetWriter>>,
    video: SendBox<Retained<AVAssetWriterInput>>,
    audio: Option<SendBox<Retained<AVAssetWriterInput>>>,
    mic: Option<SendBox<Retained<AVAssetWriterInput>>>,
    /// Host-clock seconds of the first video frame.
    session_start: Option<f64>,
    /// Set once stop begins; no further appends are allowed.
    closed: bool,
    output: PathBuf,
}

impl WriterState {
    fn write_error(&self, source: &str) -> CaptureError {
        // SAFETY: the writer is accessed under the state lock.
        let reason = unsafe { self.writer.error() }
            .map(|e| e.localizedDescription().to_string())
            .unwrap_or_else(|| format!("{source} sample could not be appended"));
        CaptureError::Write { path: self.output.display().to_string(), reason }
    }

    /// Called on the sample queue with a valid sample. Only a successful
    /// first video append starts the user-visible clock and unlocks audio.
    fn append(&mut self, sample: &CMSampleBuffer, kind: SCStreamOutputType) -> Result<Append, CaptureError> {
        let (input, source) = if kind == SCStreamOutputType::Screen {
            (Some(&self.video), "video")
        } else if self.session_start.is_none() {
            return Ok(Append::Done(None));
        } else if kind == SCStreamOutputType::Audio {
            (self.audio.as_ref(), "system audio")
        } else {
            (self.mic.as_ref(), "microphone")
        };
        let Some(input) = input else { return Ok(Append::Done(None)) };
        // SAFETY: the caller serialises access and checked the sample.
        unsafe {
            if self.writer.status() != AVAssetWriterStatus::Writing {
                return Err(self.write_error(source));
            }
            if !input.isReadyForMoreMediaData() {
                return Ok(Append::Busy);
            }
            let start = self.session_start.is_none().then(|| {
                let pts = sample.presentation_time_stamp();
                let seconds = pts.seconds();
                self.writer.startSessionAtSourceTime(pts);
                seconds
            });
            if !input.appendSampleBuffer(sample) {
                return Err(self.write_error(source));
            }
            if let Some(seconds) = start {
                self.session_start = Some(seconds);
                return Ok(Append::Done(Some(seconds)));
            }
            Ok(Append::Done(None))
        }
    }

    fn discard(&mut self) {
        self.closed = true;
        self.retry.take();
        // SAFETY: no more appends or finalisation after discarding.
        unsafe {
            if self.writer.status() == AVAssetWriterStatus::Writing {
                self.writer.cancelWriting();
            }
        }
        if self.session_start.is_none() {
            let _ = std::fs::remove_file(&self.output);
        }
    }
}

impl Drop for WriterState {
    fn drop(&mut self) {
        if !self.closed {
            // Stream setup may fail before a Recorder exists.
            self.discard();
        }
    }
}

struct Shared {
    queue: dispatch2::DispatchRetained<DispatchQueue>,
    state: Mutex<WriterState>,
    on_event: EventSink,
    failed: AtomicBool,
    stopping: AtomicBool,
}

pub struct OutputIvars {
    shared: Arc<Shared>,
}

define_class!(
    /// Receives sample buffers and stream lifecycle callbacks.
    #[unsafe(super(NSObject))]
    #[name = "LumoraStreamOutput"]
    #[ivars = OutputIvars]
    struct StreamOutput;

    unsafe impl NSObjectProtocol for StreamOutput {}

    unsafe impl SCStreamOutput for StreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn stream_did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            self.ivars().shared.handle_sample(sample, kind);
        }
    }

    unsafe impl SCStreamDelegate for StreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        fn stream_did_stop(&self, _stream: &SCStream, error: &NSError) {
            let shared = &self.ivars().shared;
            let err = ns_error(error as *const NSError as *mut NSError);
            shared.notify_failed(err);
        }
    }
);

impl StreamOutput {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars { shared });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// Whether a screen sample carries a complete, new frame. Idle/blank frames
/// (nothing changed on screen) have no pixels and must not be appended.
fn is_complete_frame(sample: &CMSampleBuffer) -> bool {
    // SAFETY: read-only CoreMedia accessors on a valid buffer.
    unsafe {
        if !sample.is_valid() || sample.image_buffer().is_none() {
            return false;
        }
        let Some(attachments) = sample.sample_attachments_array(false) else { return false };
        // SAFETY: CFArray is toll-free bridged to NSArray, and SC's sample
        // attachments are dictionaries keyed by SCStreamFrameInfo strings.
        let array: &NSArray<NSDictionary<NSString, AnyObject>> = &*(&*attachments
            as *const objc2_core_foundation::CFArray)
            .cast::<NSArray<NSDictionary<NSString, AnyObject>>>();
        let Some(info) = array.firstObject() else { return false };
        let Some(status) = info.objectForKey(SCStreamFrameInfoStatus) else { return false };
        let Ok(number) = status.downcast::<NSNumber>() else { return false };
        SCFrameStatus(number.integerValue()) == SCFrameStatus::Complete
    }
}

impl Shared {
    fn notify_failed(&self, error: CaptureError) {
        if !self.failed.swap(true, Ordering::SeqCst) {
            (self.on_event)(RecorderEvent::Failed(error));
        }
    }

    fn handle_sample(self: &Arc<Self>, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
        // Idle screen samples need no writer access. Keep CoreMedia and
        // attachment lookups outside the lock shared with stop/discard.
        if kind == SCStreamOutputType::Screen {
            if !is_complete_frame(sample) {
                return;
            }
        } else if !unsafe { sample.is_valid() } {
            return;
        }
        let Ok(mut st) = self.state.lock() else { return };
        if st.closed || self.failed.load(Ordering::SeqCst) {
            return;
        }
        let result = st.append(sample, kind);
        let delay = if kind == SCStreamOutputType::Screen {
            let retry = matches!(result, Ok(Append::Busy)) && !self.stopping.load(Ordering::Acquire);
            st.retry.on_frame(retry, Instant::now, || {
                // SAFETY: the borrowed callback buffer is retained here. Only
                // this serial queue reads it again, under the writer lock.
                unsafe { SendBox::new(objc2::Message::retain(sample)) }
            })
        } else {
            None
        };
        drop(st);
        self.report_append(result);
        if let Some(delay) = delay {
            self.schedule_retry(delay);
        }
    }

    fn report_append(&self, result: Result<Append, CaptureError>) {
        match result {
            Ok(Append::Done(Some(host_time))) => (self.on_event)(RecorderEvent::Started { host_time }),
            Err(error) => self.notify_failed(error),
            Ok(Append::Done(None) | Append::Busy) => {}
        }
    }

    fn schedule_retry(self: &Arc<Self>, delay: Duration) {
        let weak = Arc::downgrade(self);
        let due = Instant::now() + delay;
        if let Ok(when) = dispatch2::DispatchTime::try_from(delay) {
            let scheduled = self.queue.after(when, move || {
                if let Some(shared) = weak.upgrade() {
                    shared.retry_video(due);
                }
            });
            if scheduled.is_ok() {
                return;
            }
        }
        // If dispatch cannot accept the timer, allow the next frame to retry.
        if let Ok(mut st) = self.state.lock() {
            st.retry.take();
        }
    }

    fn retry_video(self: &Arc<Self>, due: Instant) {
        let Ok(mut st) = self.state.lock() else { return };
        if st.closed || self.stopping.load(Ordering::Acquire) || self.failed.load(Ordering::SeqCst) {
            st.retry.take();
            return;
        }
        let now = Instant::now();
        let (sample, replacement_due) = match st.retry.poll_retry(now) {
            Retry::Empty => return,
            Retry::Defer(remaining) => {
                drop(st);
                self.schedule_retry(remaining);
                return;
            }
            Retry::Probe { sample, replacement_due } => (sample, replacement_due),
        };
        // SAFETY: still on the sample queue with an owned buffer. It was
        // complete when captured, but may have been invalidated since.
        if !unsafe { sample.is_valid() } {
            return;
        }
        let result = st.append(&sample, SCStreamOutputType::Screen);
        match &result {
            Ok(Append::Busy) => st.retry.on_retry_busy(now, due, replacement_due),
            Ok(Append::Done(_)) => st.retry.on_retry_written(now),
            Err(_) => {}
        }
        drop(sample);
        drop(st);
        self.report_append(result);
    }

    /// macOS 14 microphone path: retime onto the host clock and append.
    fn handle_mic(&self, sample: &CMSampleBuffer, clock: &crate::mic::HostClock) {
        let Ok(mut st) = self.state.lock() else { return };
        if st.closed || st.session_start.is_none() || self.failed.load(Ordering::SeqCst) {
            return;
        }
        // SAFETY: on the serial sample queue while holding the lock.
        let result = unsafe {
            if !sample.is_valid() {
                return;
            }
            let Some((pts, dur, buffer)) = clock.to_host(sample) else { return };
            if !lumora_core::click_log::time::audio_overlaps_session(pts, dur, st.session_start) {
                return;
            }
            st.append(&buffer, SCStreamOutputType::Microphone)
        };
        drop(st);
        if let Err(error) = result {
            self.notify_failed(error);
        }
    }
}

/// A running recording. Dropping it without calling [`Recorder::stop`]
/// stops the stream and discards the file.
pub struct Recorder {
    stream: SendBox<Retained<SCStream>>,
    /// Retained until the stream has fully stopped (taken in `stop`).
    output: Option<SendBox<Retained<StreamOutput>>>,
    shared: Arc<Shared>,
    path: PathBuf,
    stopped: bool,
    /// macOS 14 microphone capture (stopped before the stream).
    mic: Option<crate::mic::MicSession>,
    capture_frame: Rect,
    video_size: (u32, u32),
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder").field("path", &self.path).finish_non_exhaustive()
    }
}

fn constant<T: ?Sized>(c: Option<&'static T>, name: &str) -> Result<&'static T, CaptureError> {
    c.ok_or_else(|| CaptureError::Framework(format!("AVFoundation constant {name} unavailable")))
}

/// Round down to an even number ≥ 2 (H.264/HEVC require even dimensions).
fn even(v: u32) -> u32 {
    (v & !1).max(2)
}

struct WriterSetupCleanup {
    writer: Option<Retained<AVAssetWriter>>,
    path: PathBuf,
}

impl Drop for WriterSetupCleanup {
    fn drop(&mut self) {
        if let Some(writer) = self.writer.take() {
            // SAFETY: still owned by the setup code, no queued samples yet.
            unsafe {
                if writer.status() == AVAssetWriterStatus::Writing {
                    writer.cancelWriting();
                }
            }
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn build_writer(path: &Path, width: u32, height: u32, s: &Recording) -> Result<WriterState, CaptureError> {
    // Never arm a cleanup guard for a file that already belongs to the user.
    if path.try_exists().unwrap_or(true) {
        return Err(CaptureError::Write { path: path.display().to_string(), reason: "output unavailable".into() });
    }
    let url = crate::clipboard::file_url(path)
        .ok_or(CaptureError::Write { path: path.display().to_string(), reason: "invalid path".into() })?;
    // SAFETY: constructing AVFoundation objects with valid arguments.
    unsafe {
        let file_type = constant(AVFileTypeMPEG4, "AVFileTypeMPEG4")?;
        let writer = AVAssetWriter::initWithURL_fileType_error(AVAssetWriter::alloc(), &url, file_type)
            .map_err(|e| CaptureError::Framework(e.localizedDescription().to_string()))?;
        let mut cleanup = WriterSetupCleanup { writer: Some(writer.clone()), path: path.to_path_buf() };

        // Periodic movie fragments leave complete media before a torn
        // tail. Request the same cadence as the key-frame interval.
        writer.setMovieFragmentInterval(CMTime::with_seconds(2.0, 600));

        let codec = match s.codec {
            Codec::H264 => constant(AVVideoCodecTypeH264, "AVVideoCodecTypeH264")?,
            Codec::Hevc => constant(AVVideoCodecTypeHEVC, "AVVideoCodecTypeHEVC")?,
        };
        let bitrate = NSNumber::numberWithLongLong(s.bitrate_for(width, height) as i64);
        let fps = NSNumber::numberWithUnsignedInt(s.fps);
        let keyframe = NSNumber::numberWithUnsignedInt(s.fps * 2);
        let mut ckeys: Vec<&NSString> = vec![
            constant(AVVideoAverageBitRateKey, "AVVideoAverageBitRateKey")?,
            constant(AVVideoExpectedSourceFrameRateKey, "AVVideoExpectedSourceFrameRateKey")?,
            constant(AVVideoMaxKeyFrameIntervalKey, "AVVideoMaxKeyFrameIntervalKey")?,
        ];
        let mut cvals: Vec<&AnyObject> = vec![&bitrate, &fps, &keyframe];
        if s.codec == Codec::H264 {
            ckeys.push(constant(AVVideoProfileLevelKey, "AVVideoProfileLevelKey")?);
            cvals.push(constant(AVVideoProfileLevelH264HighAutoLevel, "AVVideoProfileLevelH264HighAutoLevel")?);
        }
        let compression = NSDictionary::<NSString, AnyObject>::from_slices(&ckeys, &cvals);
        let w = NSNumber::numberWithUnsignedInt(width);
        let h = NSNumber::numberWithUnsignedInt(height);
        let video_settings = NSDictionary::<NSString, AnyObject>::from_slices(
            &[
                constant(AVVideoCodecKey, "AVVideoCodecKey")?,
                constant(AVVideoWidthKey, "AVVideoWidthKey")?,
                constant(AVVideoHeightKey, "AVVideoHeightKey")?,
                constant(AVVideoCompressionPropertiesKey, "AVVideoCompressionPropertiesKey")?,
            ],
            &[codec, &w, &h, &compression],
        );
        let video = AVAssetWriterInput::initWithMediaType_outputSettings(
            AVAssetWriterInput::alloc(),
            constant(AVMediaTypeVideo, "AVMediaTypeVideo")?,
            Some(&video_settings),
        );
        video.setExpectsMediaDataInRealTime(true);
        if !writer.canAddInput(&video) {
            return Err(CaptureError::Framework("cannot add video input".into()));
        }
        writer.addInput(&video);

        let make_audio = || -> Result<Retained<AVAssetWriterInput>, CaptureError> {
            // Audio settings keys are plain strings equal to their names
            // (AVFAudio's AVFormatIDKey etc.).
            let fmt = NSNumber::numberWithUnsignedInt(AUDIO_FORMAT_AAC);
            let rate = NSNumber::numberWithDouble(48_000.0);
            let channels = NSNumber::numberWithUnsignedInt(2);
            let bitrate = NSNumber::numberWithUnsignedInt(128_000);
            let settings = NSDictionary::<NSString, AnyObject>::from_slices(
                &[
                    &*NSString::from_str("AVFormatIDKey"),
                    &*NSString::from_str("AVSampleRateKey"),
                    &*NSString::from_str("AVNumberOfChannelsKey"),
                    &*NSString::from_str("AVEncoderBitRateKey"),
                ],
                &[&*fmt, &*rate, &*channels, &*bitrate],
            );
            let input = AVAssetWriterInput::initWithMediaType_outputSettings(
                AVAssetWriterInput::alloc(),
                constant(AVMediaTypeAudio, "AVMediaTypeAudio")?,
                Some(&settings),
            );
            input.setExpectsMediaDataInRealTime(true);
            if !writer.canAddInput(&input) {
                return Err(CaptureError::RecordingAudioUnavailable);
            }
            writer.addInput(&input);
            Ok(input)
        };
        let audio = if s.system_audio { Some(make_audio()?) } else { None };
        let mic = if s.microphone { Some(make_audio()?) } else { None };

        if !writer.startWriting() {
            let reason = writer.error().map(|e| e.localizedDescription().to_string()).unwrap_or_default();
            return Err(CaptureError::Framework(format!("could not start writing: {reason}")));
        }

        // SAFETY (SendBox): only touched on the serial sample queue / after
        // the stream stops; see module docs.
        let state = WriterState {
            retry: VideoRetry::new(s.fps),
            writer: SendBox::new(writer),
            video: SendBox::new(video),
            audio: audio.map(|a| SendBox::new(a)),
            mic: mic.map(|m| SendBox::new(m)),
            session_start: None,
            closed: false,
            output: path.to_path_buf(),
        };
        cleanup.writer.take();
        Ok(state)
    }
}

impl Recorder {
    /// Start recording. Returns once the stream has been asked to start;
    /// [`RecorderEvent::Started`] follows when the first frame lands.
    ///
    /// `content` should be fetched *after* Lumora's own recording chrome
    /// (border, stop button) is on screen so those windows get excluded.
    pub fn start(
        content: &ShareableContent,
        opts: RecordOptions,
        on_event: impl Fn(RecorderEvent) + Send + Sync + 'static,
    ) -> Result<Recorder, CaptureError> {
        Self::start_segment(content, opts, None, on_event)
    }

    /// Resume only after checking the actual output dimensions, before
    /// creating a writer or starting the stream.
    pub fn start_segment(
        content: &ShareableContent,
        opts: RecordOptions,
        expected: Option<(u32, u32)>,
        on_event: impl Fn(RecorderEvent) + Send + Sync + 'static,
    ) -> Result<Recorder, CaptureError> {
        let (filter, display_frame, frame, scale) = if let Some(window_id) = opts.window_id {
            let window = content.sc_window(window_id).ok_or(CaptureError::TargetGone("window"))?;
            // A desktop-independent filter keeps the selected window's own
            // pixels even when another window overlaps it.
            // SAFETY: the window is retained from the current shareable content.
            let (filter, mut frame, size, scale) = unsafe {
                let filter = SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window);
                let info = SCShareableContent::infoForFilter(&filter);
                (filter, rect_from_cg(window.frame()), info.contentRect().size, f64::from(info.pointPixelScale()))
            };
            if size.width <= 0.0 || size.height <= 0.0 || !scale.is_finite() || scale <= 0.0 {
                return Err(CaptureError::Empty);
            }
            frame.size = lumora_core::geometry::Size::new(size.width, size.height);
            (filter, None, frame, scale)
        } else {
            let display_info = content
                .displays()
                .into_iter()
                .find(|d| d.id == opts.display_id)
                .ok_or(CaptureError::TargetGone("display"))?;
            let display = content.sc_display(opts.display_id).ok_or(CaptureError::TargetGone("display"))?;
            let scale = display_info.scale;
            let frame = match opts.area {
                Some(a) => a.intersection(&display_info.frame).ok_or(CaptureError::Empty)?.integral(scale),
                None => display_info.frame,
            };
            (content.display_filter(&display, &opts.allow_windows), Some(display_info.frame), frame, scale)
        };
        let (pw, ph) = frame.pixel_size(scale);
        let (width, height) = (even(pw), even(ph));
        let s = &opts.settings;

        if let Some((w, h)) = expected {
            if (w, h) != (width, height) {
                use lumora_core::i18n::{trf, Msg};
                return Err(CaptureError::Framework(trf(Msg::RecordingSizeMismatch, &[&w, &h])));
            }
        }
        let state = build_writer(&opts.output, width, height, s)?;
        let queue = DispatchQueue::new("com.lumora.recorder", None);
        let shared = Arc::new(Shared {
            queue: queue.clone(),
            state: Mutex::new(state),
            on_event: Box::new(on_event),
            failed: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let output = StreamOutput::new(shared.clone());

        // SAFETY: configuring fresh objects, then handing them to SCStream.
        let stream = unsafe {
            let config = SCStreamConfiguration::new();
            config.setWidth(width as usize);
            config.setHeight(height as usize);
            if let Some(display_frame) = display_frame {
                if opts.area.is_some() {
                    config.setSourceRect(rect_to_cg(frame.relative_to(&display_frame)));
                }
            }
            config.setMinimumFrameInterval(CMTime::new(1, s.fps as i32));
            config.setPixelFormat(PIXEL_FORMAT_BGRA);
            config.setShowsCursor(s.show_cursor);
            config.setQueueDepth(capture_queue_depth(width, height).into());
            // Keep a resized window inside the fixed movie dimensions.
            config.setScalesToFit(opts.window_id.is_some());
            if opts.window_id.is_some() {
                config.setIgnoreShadowsSingleWindow(true);
            }
            if s.system_audio {
                config.setCapturesAudio(true);
                config.setSampleRate(48_000);
                config.setChannelCount(2);
                config.setExcludesCurrentProcessAudio(true);
            }
            // Microphone capture through ScreenCaptureKit is macOS 15+; on
            // 14 an AVCaptureSession takes over (started below).
            let mic_supported = config.respondsToSelector(sel!(setCaptureMicrophone:));
            if s.microphone && mic_supported {
                config.setCaptureMicrophone(true);
                if let Some(id) = &s.microphone_device {
                    if config.respondsToSelector(sel!(setMicrophoneCaptureDeviceID:)) {
                        config.setMicrophoneCaptureDeviceID(Some(&NSString::from_str(id)));
                    }
                }
            }

            let delegate = ProtocolObject::from_ref(&*output);
            let stream =
                SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), &filter, &config, Some(delegate));
            let out = ProtocolObject::from_ref(&*output);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(out, SCStreamOutputType::Screen, Some(&queue))
                .map_err(|e| CaptureError::Framework(e.localizedDescription().to_string()))?;
            if s.system_audio {
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(out, SCStreamOutputType::Audio, Some(&queue))
                    .map_err(|e| CaptureError::Framework(e.localizedDescription().to_string()))?;
            }
            if s.microphone && mic_supported {
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(out, SCStreamOutputType::Microphone, Some(&queue))
                    .map_err(|e| CaptureError::Framework(e.localizedDescription().to_string()))?;
            }
            stream
        };

        // macOS 14: microphone through AVCaptureSession on the same queue.
        let mic = if s.microphone && !crate::mic::sc_microphone_supported() {
            let shared_mic = shared.clone();
            match crate::mic::MicSession::start(s.microphone_device.as_deref(), &queue, move |sample, clock| {
                shared_mic.handle_mic(sample, clock)
            }) {
                Ok(m) => Some(m),
                Err(e) => {
                    log::warn!("microphone unavailable: {e}");
                    (shared.on_event)(RecorderEvent::MicUnavailable(e));
                    None
                }
            }
        } else {
            None
        };

        let shared_for_start = shared.clone();
        let started = RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                shared_for_start.notify_failed(ns_error(error));
            }
        });
        // SAFETY: valid stream and block.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };

        // SAFETY (SendBox): SCStream is internally synchronised; we only call
        // start/stop on it. The output object is only retained, never used.
        Ok(Recorder {
            stream: unsafe { SendBox::new(stream) },
            output: Some(unsafe { SendBox::new(output) }),
            shared,
            path: opts.output,
            stopped: false,
            mic,
            capture_frame: frame,
            video_size: (width, height),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Recorded area in global Quartz points (after clipping/integral).
    pub fn capture_frame(&self) -> Rect {
        self.capture_frame
    }

    /// Encoded video size in pixels.
    pub fn video_size(&self) -> (u32, u32) {
        self.video_size
    }

    /// Stop and finalise the file. `completion` runs on an arbitrary queue
    /// with the finished file path.
    pub fn stop(mut self, completion: impl FnOnce(Result<PathBuf, CaptureError>) + Send + 'static) {
        self.stopped = true;
        // Do not start a deferred write once the user has requested stop.
        self.shared.stopping.store(true, Ordering::Release);
        if let Some(mic) = self.mic.take() {
            mic.stop();
        }
        let shared = self.shared.clone();
        let path = self.path.clone();
        let queue = shared.queue.clone();
        // Keep the output object alive until the stream has fully stopped.
        let keep_alive = Mutex::new(Some((self.output.take(), completion)));
        let block = RcBlock::new(move |_error: *mut NSError| {
            let Some((output, completion)) = keep_alive.lock().ok().and_then(|mut k| k.take()) else { return };
            let shared = shared.clone();
            let path = path.clone();
            // Hop onto the sample queue so finalisation is ordered after any
            // in-flight sample callbacks.
            queue.exec_async(move || {
                let _output = output;
                finish(&shared, path, completion);
            });
        });
        // SAFETY: valid stream and block.
        unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&block)) };
    }
}

/// Mark inputs finished and finalise the MP4.
fn finish(shared: &Shared, path: PathBuf, completion: impl FnOnce(Result<PathBuf, CaptureError>) + Send + 'static) {
    let Ok(mut st) = shared.state.lock() else {
        return completion(Err(CaptureError::Framework("recorder state poisoned".into())));
    };
    // A failed writer must not be sent markAsFinished or finishWriting.
    // SAFETY: we are on the sample queue under the state lock.
    if unsafe { st.writer.status() } != AVAssetWriterStatus::Writing {
        let error = st.write_error("recording");
        st.discard();
        drop(st);
        return completion(Err(error));
    }
    if st.session_start.is_none() {
        st.discard();
        drop(st);
        return completion(Err(CaptureError::Cancelled));
    }
    st.closed = true;
    // Finalisation never waits for the retry timer.
    st.retry.take();
    // SAFETY: we're on the sample queue and the stream has stopped, so no
    // concurrent appends can happen.
    unsafe {
        st.video.markAsFinished();
        if let Some(a) = &st.audio {
            a.markAsFinished();
        }
        if let Some(m) = &st.mic {
            m.markAsFinished();
        }
        // SAFETY (SendBox): the writer is only used again inside its own
        // completion handler, after all other access has ended.
        let writer = SendBox::new(st.writer.clone());
        let slot = Mutex::new(Some(completion));
        let done = RcBlock::new(move || {
            let Some(cb) = slot.lock().ok().and_then(|mut s| s.take()) else { return };
            if writer.status() == AVAssetWriterStatus::Completed {
                cb(Ok(path.clone()));
            } else {
                let reason = writer.error().map(|e| e.localizedDescription().to_string()).unwrap_or_default();
                // The writer may already have committed playable fragments.
                cb(Err(CaptureError::Write { path: path.display().to_string(), reason }));
            }
        });
        st.writer.finishWritingWithCompletionHandler(&done);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.stopped {
            if let Ok(mut st) = self.shared.state.lock() {
                st.discard();
            }
            // SAFETY: stopping a running stream with no completion handler.
            unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
        }
    }
}

/// Poster frame for a finished recording (first frame, at most
/// `max_side` pixels on its longer side) for the Quick Access card.
pub fn thumbnail(
    path: &Path,
    max_side: f64,
) -> Option<objc2_core_foundation::CFRetained<objc2_core_graphics::CGImage>> {
    use objc2_av_foundation::{AVAsset, AVAssetImageGenerator};
    let url = crate::clipboard::file_url(path)?;
    // SAFETY: plain setters on a fresh generator for a local file.
    let generator = unsafe {
        let asset = AVAsset::assetWithURL(&url);
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(objc2_core_foundation::CGSize::new(max_side, max_side));
        generator
    };
    // SAFETY: CMTime construction has no preconditions.
    let start = unsafe { CMTime::new(0, 600) };
    // Blocks until AVFoundation hands the frame over (we are off main).
    crate::av_sync::image_at(&generator, start).inspect_err(|e| log::warn!("recording thumbnail: {e}")).ok()
}

/// Pixel size of a movie's first video track (`None` if it has none or
/// can't be read). Blocks on AVFoundation's async loader; call off main.
pub fn video_dimensions(path: &Path) -> Option<(u32, u32)> {
    use objc2_av_foundation::{AVAsset, AVMediaTypeVideo};
    let url = crate::clipboard::file_url(path)?;
    // SAFETY: a local file URL; the media type constant is a valid static.
    let (asset, video) = unsafe { (AVAsset::assetWithURL(&url), AVMediaTypeVideo?) };
    let track = crate::av_sync::tracks(&asset, video).ok()?.into_iter().next()?;
    // SAFETY: read-only property of a loaded track.
    let size = unsafe { track.naturalSize() };
    let (w, h) = (size.width.abs().round(), size.height.abs().round());
    (w >= 1.0 && h >= 1.0).then_some((w as u32, h as u32))
}

#[cfg(test)]
mod tests {
    use super::even;

    #[test]
    fn even_dimensions() {
        assert_eq!(even(1921), 1920);
        assert_eq!(even(1080), 1080);
        assert_eq!(even(1), 2);
    }
}
