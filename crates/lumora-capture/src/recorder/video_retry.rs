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

pub(crate) struct VideoRetry<T> {
    latest: Option<T>,
    timer: Timer,
    delay: Duration,
    late_delay: Duration,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new(fps: u32) -> Self {
        // Leave a quarter of the frame interval for dispatch jitter at 30/60 fps.
        let late_delay = Duration::from_micros(750_000 / u64::from(fps.clamp(30, 60)));
        Self { latest: None, timer: Timer::Idle, delay: VIDEO_RETRY_DELAY, late_delay }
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
            self.delay = VIDEO_RETRY_DELAY;
            if !matches!(self.timer, Timer::Idle) {
                self.timer = Timer::Armed;
            }
            return None;
        }
        self.latest = Some(retain());
        match self.timer {
            Timer::Idle => {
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
        self.delay = if self.delay > VIDEO_RETRY_DELAY {
            VIDEO_RETRY_DELAY
        } else {
            // Dispatch may already be providing some or all of the extra wait.
            self.late_delay.saturating_sub(lateness).max(VIDEO_RETRY_DELAY)
        };
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.timer = Timer::Idle;
        self.latest.take()
    }
}
