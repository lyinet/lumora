//! A single delayed attempt on the existing serial recording queue.
//! The timer owns no sample. Replacing the slot releases the old surface.

use std::time::{Duration, Instant};

/// First probe after a directly writable frame.
pub(crate) const VIDEO_RETRY_DELAY: Duration = Duration::from_millis(8);

/// Target 96 MiB of tightly packed BGRA across the capture queue. Keep at
/// least three surfaces even when that exceeds the target. A retained sample
/// references a capture surface, so don't count it as an extra pixel copy.
pub(crate) fn capture_queue_depth(width: u32, height: u32) -> u8 {
    const PIXELS: u64 = 96 * 1024 * 1024 / 4;
    let area = u64::from(width) * u64::from(height);
    (PIXELS / area.max(1)).clamp(3, 6) as u8
}

enum Timer {
    Idle,
    Armed,
    Extended,
    Replaced(Instant),
}

/// Feedback for a run of busy frames between direct writes.
enum Burst {
    // Startup, a successful short retry or a failed long one.
    Uncertain,
    Learning,
    Resumed,
}

pub(crate) struct VideoRetry<T> {
    latest: Option<T>,
    timer: Timer,
    delay: Duration,
    late_delay: Duration,
    burst: Burst,
    // Only an extended probe that actually wrote a frame earns a warm start.
    recovery: Option<(Instant, Duration)>,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new(fps: u32) -> Self {
        // Leave a quarter of the frame interval for dispatch jitter at 30/60 fps.
        let late_delay = Duration::from_micros(750_000 / u64::from(fps.clamp(30, 60)));
        Self {
            latest: None,
            timer: Timer::Idle,
            delay: VIDEO_RETRY_DELAY,
            late_delay,
            burst: Burst::Uncertain,
            recovery: None,
        }
    }

    /// Called after each complete video frame's first write attempt.
    /// Only a new timer needs a delay. An outstanding timer can be reused.
    pub(crate) fn on_frame(
        &mut self,
        busy: bool,
        now: impl FnOnce() -> Instant,
        retain: impl FnOnce() -> T,
    ) -> Option<Duration> {
        // Drop first: assigning Some(retain()) directly briefly owns both.
        self.latest = None;
        if !busy {
            // The first direct write resets delay. A second one also
            // clears the hint, even when callbacks arrive in a burst.
            if self.delay == VIDEO_RETRY_DELAY {
                self.recovery = None;
            }
            self.delay = VIDEO_RETRY_DELAY;
            self.burst = Burst::Learning;
            if !matches!(self.timer, Timer::Idle) {
                self.timer = Timer::Armed;
            }
            return None;
        }
        self.latest = Some(retain());
        match self.timer {
            Timer::Idle => {
                if let Some((until, delay)) = self.recovery.take() {
                    // Read the clock only on a return to backpressure.
                    if self.delay == VIDEO_RETRY_DELAY && now() <= until {
                        self.delay = delay;
                        self.burst = Burst::Resumed;
                    }
                }
                self.timer = if self.delay > VIDEO_RETRY_DELAY { Timer::Extended } else { Timer::Armed };
                Some(self.delay)
            }
            Timer::Armed => None,
            Timer::Extended | Timer::Replaced(_) => {
                self.timer = Timer::Replaced(now() + self.delay);
                None
            }
        }
    }

    /// Bridge one directly writable frame in a recurring stall. Expire
    /// after 1.5 frame intervals so a static screen cannot carry the hint
    /// into a later burst. Keep any dispatch compensation already applied.
    pub(crate) fn on_retry_written(&mut self, now: Instant) {
        if self.delay == VIDEO_RETRY_DELAY {
            self.burst = Burst::Uncertain;
        } else if !matches!(self.burst, Burst::Uncertain) {
            self.recovery = Some((now + self.late_delay * 2, self.delay));
        }
    }

    /// An extended timer can run just after a newer frame arrived. Wait
    /// out that frame's remaining delay once, without probing it too early.
    /// The replacement timer cannot defer again, even in a continuous burst.
    pub(crate) fn defer_replacement(&mut self, now: Instant) -> Option<Duration> {
        let Timer::Replaced(due) = self.timer else { return None };
        self.timer = Timer::Armed;
        (due > now).then(|| due - now)
    }

    /// A busy probe drops its sample. If even the longer probe missed,
    /// release the next frame earlier during prolonged stalls.
    pub(crate) fn on_retry_busy(&mut self, lateness: Duration) {
        if self.delay > VIDEO_RETRY_DELAY {
            // A borrowed delay must not displace the normal extended
            // attempt on the following frame if this burst starts slower.
            let resumed = matches!(self.burst, Burst::Resumed);
            self.burst = Burst::Uncertain;
            if !resumed {
                self.delay = VIDEO_RETRY_DELAY;
                return;
            }
        }
        // Dispatch may already be providing some or all of the extra wait.
        self.delay = self.late_delay.saturating_sub(lateness).max(VIDEO_RETRY_DELAY);
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.timer = Timer::Idle;
        self.latest.take()
    }
}
