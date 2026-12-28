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
    /// A replacement timer was already deferred once. Do not defer it again.
    Deferred,
    Replaced(Instant),
}

/// Feedback for a run of busy frames between direct writes.
enum Burst {
    // Startup, a successful short retry or a failed long one.
    Uncertain,
    Learning,
    // The last short retry missed, then exactly one frame wrote directly.
    Confirming,
    Resumed,
}

enum Hint {
    ShortMiss,
    Extend(Duration),
}

// Alternating short and long delays can put every long probe on the
// unwritable half of a repeating two-frame stall.
enum Cadence {
    Alternating(u8), // failed long probes since the last write or trial
    Shifted,
    Recovered,
}

pub(crate) struct VideoRetry<T> {
    latest: Option<T>,
    timer: Timer,
    // None uses the short wait. Some holds the compensated long wait.
    extended: Option<Duration>,
    late_delay: Duration,
    hint_window: Duration,
    recovery_ttl: Duration,
    cadence: Cadence,
    burst: Burst,
    hint: Option<(Instant, Hint)>,
    trial_after: Option<Instant>,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new(fps: u32) -> Self {
        // Leave a quarter of the frame interval for dispatch jitter at 30/60 fps.
        let late_delay = Duration::from_micros(750_000 / u64::from(fps.clamp(30, 60)));
        let hint_window = late_delay * 8 / 3;
        let recovery_ttl = late_delay * 2;
        Self {
            latest: None,
            timer: Timer::Idle,
            extended: None,
            late_delay,
            hint_window,
            recovery_ttl,
            cadence: Cadence::Alternating(0),
            burst: Burst::Uncertain,
            hint: None,
            trial_after: None,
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
            if self.extended.take().is_none() {
                self.hint = None;
            }
            self.cadence = Cadence::Alternating(0);
            self.burst = Burst::Learning;
            if !matches!(self.timer, Timer::Idle) {
                self.timer = Timer::Armed;
            }
            return None;
        }
        self.latest = Some(retain());
        match self.timer {
            Timer::Idle => {
                self.apply_hint(now);
                self.timer = Timer::Armed;
                Some(self.extended.unwrap_or(VIDEO_RETRY_DELAY))
            }
            Timer::Armed | Timer::Replaced(_) => {
                // A delayed callback may still be queued when a newer busy
                // frame arrives. Let that frame get its full wait
                // instead of probing it at the older frame's deadline.
                self.timer = Timer::Replaced(now() + self.extended.unwrap_or(VIDEO_RETRY_DELAY));
                None
            }
            Timer::Deferred => None,
        }
    }

    fn apply_hint(&mut self, now: impl FnOnce() -> Instant) {
        let Some((until, hint)) = self.hint.take() else { return };
        // Without an intervening direct write, normal backoff takes priority.
        if self.extended.is_some() {
            return;
        }
        let now = now();
        if now > until {
            return;
        }
        match hint {
            Hint::ShortMiss => self.burst = Burst::Confirming,
            Hint::Extend(delay) => {
                self.extended = Some(delay);
                self.burst = Burst::Resumed;
                // A borrowed timer may be overtaken before it even probes.
                // Limit further trials for one second unless a write proves
                // the delay works. Regular backoff remains available.
                self.trial_after = Some(now + Duration::from_secs(1));
            }
        }
    }

    /// Bridge one directly writable frame in a recurring stall. Expire
    /// after 1.5 frame intervals so a static screen cannot carry the hint
    /// into a later burst. Keep any dispatch compensation already applied.
    pub(crate) fn on_retry_written(&mut self, now: Instant) {
        let Some(delay) = self.extended else {
            self.cadence = Cadence::Alternating(0);
            self.burst = Burst::Uncertain;
            return;
        };
        self.cadence = match self.cadence {
            Cadence::Shifted | Cadence::Recovered => Cadence::Recovered,
            Cadence::Alternating(_) => Cadence::Alternating(0),
        };
        if !matches!(self.burst, Burst::Uncertain) {
            self.trial_after = None;
            self.hint = Some((now + self.recovery_ttl, Hint::Extend(delay)));
        }
    }

    /// An armed timer can run just after a newer frame arrived. Wait
    /// out that frame's remaining delay once, without probing it too early.
    /// The replacement timer cannot defer again, even in a continuous burst.
    pub(crate) fn defer_replacement(&mut self, now: Instant) -> Option<Duration> {
        let Timer::Replaced(due) = self.timer else { return None };
        self.timer = Timer::Deferred;
        (due > now).then(|| due - now)
    }

    /// Change which frames get the longer wait without adding a timer.
    pub(crate) fn on_retry_busy(&mut self, now: Instant, due: Instant) {
        const MISSED_LONG_PROBES: u8 = 5;
        if self.extended.is_some() {
            match self.cadence {
                Cadence::Alternating(n) if n + 1 < MISSED_LONG_PROBES => {
                    self.cadence = Cadence::Alternating(n + 1);
                    // A regular long miss needs no dispatch lag or hint calculation.
                    if self.finish_long_miss() {
                        return;
                    }
                }
                // Try the same compensated delay on the opposite frame.
                // A successful switch earns another try after one miss.
                Cadence::Alternating(_) | Cadence::Recovered => {
                    self.cadence = Cadence::Shifted;
                    return;
                }
                Cadence::Shifted => {
                    // This trial replaced a short wait. Apply the usual
                    // backoff from that wait with the latest dispatch lag.
                    self.cadence = Cadence::Alternating(0);
                    self.extended = None;
                }
            }
        }
        self.backoff_after_miss(now, due);
    }

    /// Alternating busy and direct frames never get to use the normal
    /// backoff. Require two short misses across single direct writes before
    /// borrowing the adjusted delay. A single miss is often just jitter.
    pub(crate) fn backoff_after_miss(&mut self, now: Instant, due: Instant) {
        self.backoff(now.saturating_duration_since(due));
        let Some(delay) = self.extended else {
            // Dispatch already supplied the whole wait. Do not count a
            // subsequent busy frame in this burst as another isolated miss.
            if matches!(self.burst, Burst::Confirming) {
                self.burst = Burst::Learning;
            }
            return;
        };
        if self.trial_after.is_some_and(|until| now < until) {
            return;
        }
        let hint = match self.burst {
            Burst::Learning => Hint::ShortMiss,
            Burst::Confirming => Hint::Extend(delay),
            Burst::Uncertain | Burst::Resumed => return,
        };
        // An 8 ms probe can fire much earlier than an extended one. Allow
        // two frame intervals from this miss for the next busy callback.
        self.hint = Some((now + self.hint_window, hint));
    }

    /// Return true when the next wait is short. After a borrowed probe,
    /// the next frame still needs the normal, lag-adjusted attempt.
    fn finish_long_miss(&mut self) -> bool {
        let borrowed = matches!(self.burst, Burst::Resumed);
        self.extended = None;
        self.burst = Burst::Uncertain;
        !borrowed
    }

    /// A busy probe drops its sample. If even the longer probe missed,
    /// release the next frame earlier during prolonged stalls.
    pub(crate) fn backoff(&mut self, lateness: Duration) {
        if self.extended.is_some() && self.finish_long_miss() {
            return;
        }
        // Dispatch may already be providing some or all of the extra wait.
        let delay = self.late_delay.saturating_sub(lateness);
        self.extended = (delay > VIDEO_RETRY_DELAY).then_some(delay);
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.timer = Timer::Idle;
        self.latest.take()
    }
}
