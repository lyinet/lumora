//! A single delayed attempt on the existing serial recording queue.
//! The timer owns no sample. Replacing the slot releases the old surface.

use std::time::{Duration, Instant};

/// First probe after a directly writable frame.
pub(crate) const VIDEO_RETRY_DELAY: Duration = Duration::from_millis(8);

const SHORT_NS: u32 = VIDEO_RETRY_DELAY.subsec_nanos();

/// Target 96 MiB of tightly packed BGRA across the capture queue. Keep at
/// least three surfaces even when that exceeds the target. A retained sample
/// references a capture surface, so don't count it as an extra pixel copy.
pub(crate) fn capture_queue_depth(width: u32, height: u32) -> u8 {
    const PIXELS: u64 = 96 * 1024 * 1024 / 4;
    let area = u64::from(width) * u64::from(height);
    (PIXELS / area.max(1)).clamp(3, 6) as u8
}

// Probe feedback arrives after the callback consumes its timer. The next
// busy frame consumes any hint before arming a timer, so only one of the
// two timestamps can be live on the serial recording queue.
enum Schedule {
    Idle,
    Hinted(Instant, Hint), // time of the probe that produced the hint
    Armed,
    /// A replacement timer was already deferred once. Do not defer it again.
    Deferred,
    Replaced(Instant), // arrival of the latest replacement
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

#[derive(Clone, Copy)]
enum Hint {
    // A direct write promotes this to Pair without restarting the window.
    Overdue(Option<PairHistory>),
    Pair(PairHistory),
    ShortMiss(MissPattern),
    // Same compensated wait in nanoseconds, different lifetimes.
    Trial(u32),
    Recovery(u32),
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
    schedule: Schedule,
    // The actual wait is in [8, 25] ms. Exactly 8 ms is always a short
    // probe, even after dispatch compensation. Keep full nanosecond precision.
    delay_ns: u32,
    late_delay_ns: u32,
    cadence: Cadence,
    burst: Burst,
    trial_started: Option<Instant>,
    last_overdue_pattern: Option<Instant>,
}

impl<T> VideoRetry<T> {
    pub(crate) fn new(fps: u32) -> Self {
        // Leave a quarter of the frame interval for dispatch jitter at 30/60 fps.
        // Truncate to whole microseconds before deriving the windows.
        let late_delay_ns = (750_000 / fps.clamp(30, 60)) * 1_000;
        Self {
            latest: None,
            direct_ready: false,
            schedule: Schedule::Idle,
            delay_ns: SHORT_NS,
            late_delay_ns,
            cadence: Cadence::Alternating(0),
            burst: Burst::Uncertain,
            trial_started: None,
            last_overdue_pattern: None,
        }
    }

    // Derive the window from the frame rate, never the compensated wait.
    // Even the intermediate product (25 ms * 8) fits in u32 nanoseconds.
    fn hint_window_ns(&self) -> u32 {
        self.late_delay_ns * 8 / 3
    }

    fn recovery_ttl_ns(&self) -> u32 {
        self.late_delay_ns * 2
    }

    fn delay(&self) -> Duration {
        Duration::new(0, self.delay_ns)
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
            let was_short = std::mem::replace(&mut self.delay_ns, SHORT_NS) == SHORT_NS;
            match &mut self.schedule {
                // One direct write can separate busy pairs. A second
                // direct write clears even a promoted hint.
                Schedule::Hinted(_, hint) if was_short => {
                    if let Hint::Overdue(Some(next)) = *hint {
                        *hint = Hint::Pair(next);
                    } else {
                        self.schedule = Schedule::Idle;
                    }
                }
                Schedule::Idle | Schedule::Hinted(..) => {}
                Schedule::Armed | Schedule::Replaced(_) | Schedule::Deferred => {
                    // Reuse the callback after releasing the superseded sample.
                    self.latest = None;
                    self.schedule = Schedule::Armed;
                }
            }
            self.cadence = Cadence::Alternating(0);
            self.burst = Burst::Learning(MissPattern::Ordinary);
            self.direct_ready = !matches!(self.schedule, Schedule::Hinted(..));
            return None;
        }
        self.direct_ready = false;
        // Release before retain() so two surfaces never overlap.
        if self.latest.is_some() {
            self.latest = None;
        }
        self.latest = Some(retain());
        match self.schedule {
            Schedule::Idle => {}
            Schedule::Hinted(issued, hint) => self.apply_hint(issued, hint, now),
            Schedule::Armed | Schedule::Replaced(_) => {
                // A delayed callback may still be queued when a newer busy
                // frame arrives. Let that frame get its full wait
                // instead of probing it at the older frame's deadline.
                self.schedule = Schedule::Replaced(now());
                return None;
            }
            Schedule::Deferred => return None,
        }
        self.schedule = Schedule::Armed;
        Some(self.delay())
    }

    fn apply_hint(&mut self, issued: Instant, hint: Hint, now: impl FnOnce() -> Instant) {
        // Without an intervening direct write, normal backoff takes priority.
        if self.delay_ns != SHORT_NS {
            return;
        }
        // Only calculate deadlines for hints that survive direct writes and regular backoff.
        // Both windows include their final nanosecond.
        let window_ns = match hint {
            Hint::Overdue(_) | Hint::Recovery(_) => self.recovery_ttl_ns(),
            Hint::Pair(_) | Hint::ShortMiss(_) | Hint::Trial(_) => self.hint_window_ns(),
        };
        let now = now();
        if issued.checked_add(Duration::new(0, window_ns)).is_some_and(|until| now > until) {
            return;
        }
        match hint {
            Hint::Overdue(_) => self.burst = Burst::Learning(MissPattern::AfterOverdue),
            Hint::Pair(pair) => self.burst = Burst::Learning(MissPattern::Pair(pair)),
            Hint::ShortMiss(pattern) => self.burst = Burst::Confirming(pattern),
            Hint::Trial(delay_ns) | Hint::Recovery(delay_ns) => self.borrow_wait(now, delay_ns),
        }
    }

    fn borrow_wait(&mut self, now: Instant, delay_ns: u32) {
        self.delay_ns = delay_ns;
        self.burst = Burst::Resumed;
        // A borrowed timer may be overtaken before it even probes.
        // A successful write clears this timestamp. Only compute the
        // cooldown deadline if another trial actually needs it.
        self.trial_started = Some(now);
    }

    /// Bridge one directly writable frame in a recurring stall. Expire
    /// after 1.5 frame intervals so a static screen cannot carry the hint
    /// into a later burst. Keep any dispatch compensation already applied.
    pub(crate) fn on_retry_written(&mut self, now: Instant) {
        if self.delay_ns == SHORT_NS {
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
            self.trial_started = None;
            self.schedule = Schedule::Hinted(now, Hint::Recovery(self.delay_ns));
        }
    }

    /// Defer at most once. After two missed pairs separated by direct writes,
    /// wait for the next replacement to actually arrive before trying a longer
    /// delay. A larger dispatch spike still probes immediately.
    #[inline]
    pub(crate) fn poll_retry(&mut self, now: Instant) -> Retry<T> {
        let replacement_due = match self.schedule {
            Schedule::Replaced(arrival) => {
                // The wait stays fixed across replacements. A direct
                // write resets both the wait and the replacement.
                let due = arrival + self.delay();
                if let Some(wait) = self.replacement_wait(now, due) {
                    self.schedule = Schedule::Deferred;
                    return Retry::Defer(wait);
                }
                Some(due)
            }
            Schedule::Armed | Schedule::Deferred => None,
            Schedule::Idle | Schedule::Hinted(..) => return Retry::Empty,
        };
        match self.take() {
            Some(sample) => Retry::Probe { sample, replacement_due },
            None => Retry::Empty,
        }
    }

    /// Change which frames get the longer wait without adding a timer.
    pub(crate) fn on_retry_busy(&mut self, now: Instant, due: Instant, replacement_due: Option<Instant>) {
        const MISSED_LONG_PROBES: u8 = 5;
        if self.delay_ns != SHORT_NS {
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
                    self.delay_ns = SHORT_NS;
                }
            }
        }
        self.backoff_after_miss(now, due, replacement_due);
    }

    // At the boundary dispatch has already consumed the whole extension.
    // An overflowing deadline is later than any representable callback.
    fn extension_spent(&self, now: Instant, due: Instant) -> bool {
        let extension = Duration::new(0, self.late_delay_ns - SHORT_NS);
        due.checked_add(extension).is_some_and(|limit| now >= limit)
    }

    // An abrupt recovery can overtake a longer wait. Require a quiet
    // second or a successful long probe before another overdue trial.
    fn allow_overdue_trial(&mut self, now: Instant) -> bool {
        // Even a rejected attempt restarts the quiet period.
        Self::cooldown_elapsed(self.last_overdue_pattern.replace(now), now)
    }

    fn cooldown_elapsed(start: Option<Instant>, now: Instant) -> bool {
        // An unrepresentable deadline is still in the future for every callback.
        let Some(last) = start else { return true };
        last.checked_add(Duration::from_secs(1)).is_some_and(|until| now >= until)
    }

    // Reserve half the quarter-frame jitter margin for the deferred callback.
    fn pair_lag_fits(&self, now: Instant, due: Instant) -> bool {
        // At the limit the replacement still qualifies. If the deadline
        // would overflow, every representable callback is within the limit.
        let Some(limit) = due.checked_add(Duration::new(0, self.late_delay_ns / 6)) else { return true };
        now <= limit
    }

    // Keep the deferral checks out of the inlined ordinary probe.
    #[inline(never)]
    fn replacement_wait(&mut self, now: Instant, due: Instant) -> Option<Duration> {
        if due > now {
            return Some(due - now);
        }

        // A lone short miss can leave the same burst on regular long backoff.
        // Only a replacement of a short timer has any wait left to borrow.
        if self.delay_ns != SHORT_NS || !matches!(self.burst, Burst::Learning(MissPattern::Pair(PairHistory::Repeated)))
        {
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
            || !Self::cooldown_elapsed(self.trial_started, now)
        {
            return None;
        }
        // pair_lag_fits limits this lag to at most one sixth of the long
        // wait, so it fits in a second and the result still exceeds 8 ms.
        let delay_ns = self.late_delay_ns - (now - due).subsec_nanos();
        // Remember the full wait for recovery. Only the remaining part needs a timer.
        self.borrow_wait(now, delay_ns);
        Some(Duration::new(0, delay_ns - SHORT_NS))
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
        if let Some(latest) = replacement_due.filter(|&latest| latest > due) {
            // Only a matching prior burst can discount the superseded wait.
            // A trial cannot itself be evidence for another borrowed wait.
            if matches!(self.burst, Burst::Confirming(MissPattern::AfterOverdue))
                && !self.extension_spent(now, latest)
                && self.allow_overdue_trial(now)
            {
                self.backoff(now.saturating_duration_since(latest));
                return;
            }

            // A replacement often arrives a full frame late. Once dispatch
            // has consumed the extension, backoff would keep the 8 ms wait.
            if self.delay_ns == SHORT_NS && self.extension_spent(now, due) {
                self.schedule = Schedule::Hinted(now, self.overdue_hint(now, latest));
                self.burst = Burst::Learning(MissPattern::Ordinary);
                return;
            }
        }

        self.backoff(now.saturating_duration_since(due));
        if self.delay_ns == SHORT_NS {
            // A short miss late enough to consume its own extension must
            // not count as another isolated miss in this burst.
            if matches!(self.burst, Burst::Learning(_) | Burst::Confirming(_)) {
                self.burst = Burst::Learning(MissPattern::Ordinary);
            }
            return;
        }
        if !Self::cooldown_elapsed(self.trial_started, now) {
            return;
        }
        let hint = match self.burst {
            Burst::Learning(pattern) => Hint::ShortMiss(pattern),
            Burst::Confirming(_) => Hint::Trial(self.delay_ns),
            Burst::Uncertain | Burst::Resumed => return,
        };
        // An 8 ms probe can fire much earlier than an extended one. Allow
        // two frame intervals from this miss for the next busy callback.
        self.schedule = Schedule::Hinted(now, hint);
    }

    /// Return true when the next wait is short. After a borrowed probe,
    /// the next frame still needs the normal, lag-adjusted attempt.
    fn finish_long_miss(&mut self) -> bool {
        let borrowed = matches!(self.burst, Burst::Resumed);
        self.delay_ns = SHORT_NS;
        self.burst = Burst::Uncertain;
        !borrowed
    }

    /// A busy probe drops its sample. If even the longer probe missed,
    /// release the next frame earlier during prolonged stalls.
    pub(crate) fn backoff(&mut self, lateness: Duration) {
        if self.delay_ns != SHORT_NS && self.finish_long_miss() {
            return;
        }
        // Both waits are at most 25 ms. Any whole second of dispatch lag
        // consumes the entire extension, regardless of its fractional part.
        let remaining_ns = self.late_delay_ns.saturating_sub(lateness.subsec_nanos());
        self.delay_ns = if lateness.as_secs() == 0 { remaining_ns.max(SHORT_NS) } else { SHORT_NS };
    }

    /// Consume the timer even if the input is still busy. Only a new
    /// complete frame may arm another attempt.
    pub(crate) fn take(&mut self) -> Option<T> {
        // Taking an empty slot must not consume previous probe feedback.
        if !matches!(self.schedule, Schedule::Hinted(..)) {
            self.schedule = Schedule::Idle;
        }
        self.latest.take()
    }
}
