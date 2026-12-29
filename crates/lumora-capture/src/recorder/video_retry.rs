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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Retry<T> {
    Empty,
    Defer(Duration),
    Probe { sample: T, replacement_due: Option<Instant> },
}

// An overdue replacement can lead to a short miss in the same burst
// or to another busy pair across a single direct write.
#[derive(Clone, Copy)]
enum MissPattern {
    Ordinary,
    AfterOverdue,
    // An overdue replacement was followed immediately by one direct write.
    Pair(PairHistory),
}

/// Feedback for a run of busy frames between direct writes.
enum Burst {
    // Startup, a successful short retry or a failed long one.
    Uncertain,
    Learning(MissPattern),
    // The last short retry missed, then exactly one frame wrote directly.
    Confirming(MissPattern),
    Resumed,
}

#[derive(Clone, Copy)]
enum PairHistory {
    First,
    Repeated,
}

enum Hint {
    // Without a direct write, the next busy frame still learns a short miss.
    Overdue(Option<PairHistory>),
    Pair(PairHistory),
    ShortMiss(MissPattern),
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
    // After a direct write, an empty callback may still be armed. Until
    // another busy frame, only a pending hint can need a second reset.
    direct_ready: bool,
    timer: Timer,
    // None uses the short wait. Some holds the compensated long wait.
    extended: Option<Duration>,
    late_delay: Duration,
    pair_lag_limit_ns: u32,
    hint_window: Duration,
    recovery_ttl: Duration,
    cadence: Cadence,
    burst: Burst,
    hint: Option<(Instant, Hint)>,
    trial_after: Option<Instant>,
    last_overdue_pattern: Option<Instant>,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new(fps: u32) -> Self {
        // Leave a quarter of the frame interval for dispatch jitter at 30/60 fps.
        let late_delay = Duration::from_micros(750_000 / u64::from(fps.clamp(30, 60)));
        let hint_window = late_delay * 8 / 3;
        let recovery_ttl = late_delay * 2;
        Self {
            latest: None,
            direct_ready: false,
            timer: Timer::Idle,
            extended: None,
            late_delay,
            // The clamped delay is at most 25 ms. Divide once per recording.
            pair_lag_limit_ns: late_delay.subsec_nanos() / 6,
            hint_window,
            recovery_ttl,
            cadence: Cadence::Alternating(0),
            burst: Burst::Uncertain,
            hint: None,
            trial_after: None,
            last_overdue_pattern: None,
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
        if !busy {
            if self.direct_ready {
                return None;
            }
            // An idle timer already has an empty slot. A queued callback
            // can still be reused after releasing its superseded sample.
            if !matches!(self.timer, Timer::Idle) {
                self.latest = None;
                self.timer = Timer::Armed;
            }
            // A direct write can separate two busy pairs. A second direct
            // write clears the hint, even when callbacks arrive in a burst.
            if self.extended.take().is_none() && self.hint.is_some() {
                self.hint = match self.hint.take() {
                    Some((until, Hint::Overdue(Some(next)))) => {
                        // Allow two frame intervals from the miss, not from this write.
                        Some((until + (self.hint_window - self.recovery_ttl), Hint::Pair(next)))
                    }
                    _ => None,
                };
            }
            self.cadence = Cadence::Alternating(0);
            self.burst = Burst::Learning(MissPattern::Ordinary);
            self.direct_ready = self.hint.is_none();
            return None;
        }
        self.direct_ready = false;
        // Release before retain() so two surfaces never overlap.
        if self.latest.is_some() {
            self.latest = None;
        }
        self.latest = Some(retain());
        match self.timer {
            Timer::Idle => {
                // Sustained stalls usually have no hint to take or expire.
                if self.hint.is_some() {
                    self.apply_hint(now);
                }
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
            Hint::Overdue(_) => self.burst = Burst::Learning(MissPattern::AfterOverdue),
            Hint::Pair(pair) => self.burst = Burst::Learning(MissPattern::Pair(pair)),
            Hint::ShortMiss(pattern) => self.burst = Burst::Confirming(pattern),
            Hint::Extend(delay) => self.borrow_wait(now, delay),
        }
    }

    fn borrow_wait(&mut self, now: Instant, delay: Duration) {
        self.extended = Some(delay);
        self.burst = Burst::Resumed;
        // A borrowed timer may be overtaken before it even probes.
        // Limit further trials for one second unless a write proves
        // the delay works. Regular backoff remains available.
        self.trial_after = Some(now + Duration::from_secs(1));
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
        self.last_overdue_pattern = None;
        self.cadence = match self.cadence {
            Cadence::Shifted | Cadence::Recovered => Cadence::Recovered,
            Cadence::Alternating(_) => Cadence::Alternating(0),
        };
        if !matches!(self.burst, Burst::Uncertain) {
            self.trial_after = None;
            self.hint = Some((now + self.recovery_ttl, Hint::Extend(delay)));
        }
    }

    /// Defer at most once. After two missed pairs separated by direct writes,
    /// wait for the next replacement to actually arrive before trying a longer
    /// delay. A larger dispatch spike still probes immediately.
    #[inline]
    pub(crate) fn poll_retry(&mut self, now: Instant) -> Retry<T> {
        let replacement_due = match self.timer {
            Timer::Replaced(due) => {
                if let Some(wait) = self.replacement_wait(now, due) {
                    self.timer = Timer::Deferred;
                    return Retry::Defer(wait);
                }
                Some(due)
            }
            _ => None,
        };
        match self.take() {
            Some(sample) => Retry::Probe { sample, replacement_due },
            None => Retry::Empty,
        }
    }

    /// Change which frames get the longer wait without adding a timer.
    pub(crate) fn on_retry_busy(&mut self, now: Instant, due: Instant, replacement_due: Option<Instant>) {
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
        self.backoff_after_miss(now, due, replacement_due);
    }

    /// Only discount the superseded frame's wait when the previous burst
    /// also had an overdue replacement followed by a missed short probe.
    fn short_probe_deadline(&mut self, now: Instant, due: Instant, overdue: Option<Instant>) -> Instant {
        let Some(latest) = overdue else { return due };
        if !matches!(self.burst, Burst::Confirming(MissPattern::AfterOverdue))
            || now.saturating_duration_since(latest) >= self.late_delay - VIDEO_RETRY_DELAY
        {
            return due;
        }
        if self.allow_overdue_trial(now) {
            latest
        } else {
            due
        }
    }

    // An abrupt recovery can overtake a longer wait. Require a quiet
    // second or a successful long probe before another overdue trial.
    fn allow_overdue_trial(&mut self, now: Instant) -> bool {
        // Even a rejected attempt restarts the quiet period. An unrepresentable
        // deadline is still in the future for every possible callback.
        let Some(last) = self.last_overdue_pattern.replace(now) else { return true };
        last.checked_add(Duration::from_secs(1)).is_some_and(|until| now >= until)
    }

    // Reserve half the quarter-frame jitter margin for the deferred callback.
    fn pair_lag_fits(&self, now: Instant, due: Instant) -> bool {
        // At the limit the replacement still qualifies. If the deadline
        // would overflow, every representable callback is within the limit.
        let Some(limit) = due.checked_add(Duration::new(0, self.pair_lag_limit_ns)) else { return true };
        now <= limit
    }

    // Only replacements can defer. Keep this bookkeeping out of ordinary probes.
    fn replacement_wait(&mut self, now: Instant, due: Instant) -> Option<Duration> {
        if due > now {
            return Some(due - now);
        }

        // A lone short miss can leave the same burst on regular long backoff.
        // Only a replacement of a short timer has any wait left to borrow.
        if self.extended.is_some() || !matches!(self.burst, Burst::Learning(MissPattern::Pair(PairHistory::Repeated))) {
            return None;
        }
        self.try_pair_wait(now, due)
    }

    // Keep the trial checks off ordinary replacements. Only a granted
    // trial needs the exact lag to compensate the borrowed wait.
    #[inline(never)]
    fn try_pair_wait(&mut self, now: Instant, due: Instant) -> Option<Duration> {
        if !self.pair_lag_fits(now, due)
            || !self.allow_overdue_trial(now)
            || self.trial_after.is_some_and(|until| now < until)
        {
            return None;
        }
        let delay = self.late_delay - (now - due);
        // Remember the full wait for recovery. Only the remaining part needs a timer.
        self.borrow_wait(now, delay);
        Some(delay - VIDEO_RETRY_DELAY)
    }

    fn overdue_hint(&self, now: Instant, latest: Instant) -> Hint {
        let pair = if !self.pair_lag_fits(now, latest) {
            None
        } else if matches!(self.burst, Burst::Learning(MissPattern::Pair(_))) {
            Some(PairHistory::Repeated)
        } else {
            Some(PairHistory::First)
        };
        Hint::Overdue(pair)
    }

    /// Alternating busy and direct frames never get to use the normal
    /// backoff. Require two short misses across single direct writes before
    /// borrowing the adjusted delay. A single miss is often just jitter.
    #[inline]
    pub(crate) fn backoff_after_miss(&mut self, now: Instant, due: Instant, replacement_due: Option<Instant>) {
        if matches!(self.burst, Burst::Learning(_) | Burst::Confirming(_)) {
            self.learn_after_miss(now, due, replacement_due);
        } else {
            // Uncertain bursts and borrowed waits cannot prime another trial.
            self.backoff(now.saturating_duration_since(due));
        }
    }

    // Keep replacement deadlines and hint bookkeeping out of sustained stalls.
    // Recheck the burst after backoff, which can end a run of misses.
    #[inline(never)]
    fn learn_after_miss(&mut self, now: Instant, due: Instant, replacement_due: Option<Instant>) {
        let overdue = replacement_due.filter(|&latest| latest > due);
        let deadline = self.short_probe_deadline(now, due, overdue);
        self.backoff(now.saturating_duration_since(deadline));
        let Some(delay) = self.extended else {
            // Dispatch already supplied the whole wait. Do not count a
            // subsequent busy frame in this burst as another isolated miss.
            if matches!(self.burst, Burst::Learning(_) | Burst::Confirming(_)) {
                if let Some(latest) = overdue {
                    self.hint = Some((now + self.recovery_ttl, self.overdue_hint(now, latest)));
                }
                self.burst = Burst::Learning(MissPattern::Ordinary);
            }
            return;
        };
        // The trial itself is not evidence for borrowing another long wait.
        if deadline != due {
            return;
        }
        if self.trial_after.is_some_and(|until| now < until) {
            return;
        }
        let hint = match self.burst {
            Burst::Learning(pattern) => Hint::ShortMiss(pattern),
            Burst::Confirming(_) => Hint::Extend(delay),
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
        // Both waits are at most 25 ms. Any whole second of dispatch lag
        // consumes the entire extension, regardless of its fractional part.
        let remaining_ns = self.late_delay.subsec_nanos().saturating_sub(lateness.subsec_nanos());
        self.extended = (lateness.as_secs() == 0 && remaining_ns > VIDEO_RETRY_DELAY.subsec_nanos())
            .then_some(Duration::new(0, remaining_ns));
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        self.timer = Timer::Idle;
        self.latest.take()
    }
}
