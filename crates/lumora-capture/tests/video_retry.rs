#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use std::time::{Duration, Instant};
use video_retry::{capture_queue_depth, Retry, VideoRetry, VIDEO_RETRY_DELAY};

#[test]
fn one_retry_fits_inside_a_60_fps_interval() {
    assert!(!VIDEO_RETRY_DELAY.is_zero());
    assert!(VIDEO_RETRY_DELAY < Duration::from_secs(1) / 60);
}

#[test]
fn writable_frames_never_retain() {
    let mut queue = VideoRetry::<u32>::new(60);
    for _ in 0..2 {
        assert_eq!(queue.on_frame(false, || unreachable!(), || panic!("unexpected retain")), None);
    }
    assert_eq!(queue.take(), None);
}

#[test]
fn repeated_direct_frames_let_an_empty_callback_drain_and_rearm() {
    let start = Instant::now();
    let mut queue = VideoRetry::new(60);
    assert_eq!(queue.on_frame(true, || start, || 1), Some(VIDEO_RETRY_DELAY));
    assert_eq!(queue.on_frame(false, || unreachable!(), || unreachable!()), None);
    assert_eq!(queue.on_frame(false, || unreachable!(), || unreachable!()), None);
    let drained = start + VIDEO_RETRY_DELAY;
    assert_eq!(queue.poll_retry(drained), Retry::Empty);
    assert_eq!(queue.on_frame(true, || drained, || 2), Some(VIDEO_RETRY_DELAY));
    assert_eq!(queue.poll_retry(drained + VIDEO_RETRY_DELAY), Retry::Probe { sample: 2, replacement_due: None });
}

#[test]
fn direct_writes_release_armed_replaced_and_deferred_samples_before_timer_reuse() {
    use std::rc::Rc;

    let start = Instant::now();
    let step = VIDEO_RETRY_DELAY / 2;
    for (replace, defer) in [(false, false), (true, false), (true, true)] {
        let mut queue = VideoRetry::new(60);
        // A busy frame must invalidate the shortcut even after a long writable run.
        for _ in 0..128 {
            assert_eq!(queue.on_frame(false, || unreachable!(), || unreachable!()), None);
        }
        let surface = Rc::new(1);
        assert_eq!(queue.on_frame(true, || start, || surface.clone()), Some(VIDEO_RETRY_DELAY));
        let mut due = start + VIDEO_RETRY_DELAY;
        if replace {
            assert_eq!(queue.on_frame(true, || start + step, || surface.clone()), None);
        }
        if defer {
            assert_eq!(queue.poll_retry(due), Retry::Defer(step));
            due += step;
        }
        assert_eq!(Rc::strong_count(&surface), 2);
        for _ in 0..2 {
            assert_eq!(queue.on_frame(false, || unreachable!(), || unreachable!()), None);
            assert_eq!(Rc::strong_count(&surface), 1);
        }
        // The next busy frame reuses the callback with its own full wait.
        assert_eq!(queue.on_frame(true, || due - step, || Rc::new(2)), None);
        assert_eq!(queue.poll_retry(due), Retry::Defer(step));
        assert_eq!(queue.poll_retry(due + step), Retry::Probe { sample: Rc::new(2), replacement_due: None });
        assert_eq!(queue.poll_retry(due + step), Retry::Empty);
    }
}

#[test]
fn busy_burst_coalesces_and_releases_the_old_surface() {
    use std::rc::Rc;
    let mut queue = VideoRetry::new(60);
    let first = Rc::new(1);
    assert_eq!(queue.on_frame(true, Instant::now, || first.clone()), Some(VIDEO_RETRY_DELAY));
    assert_eq!(Rc::strong_count(&first), 2);
    for n in 2..=4096 {
        let delay = queue.on_frame(true, Instant::now, || {
            assert_eq!(Rc::strong_count(&first), 1, "retained both old and new frames");
            Rc::new(n)
        });
        assert_eq!(delay, None);
    }
    assert_eq!(Rc::strong_count(&first), 1);
    assert_eq!(queue.take().as_deref(), Some(&4096));
    assert!(queue.take().is_none());
}

#[test]
fn a_new_busy_frame_moves_an_armed_retry_deadline() {
    let mut queue = VideoRetry::new(60);
    let start = Instant::now();
    assert_eq!(queue.on_frame(true, || start, || 1), Some(VIDEO_RETRY_DELAY));

    let newer = start + Duration::from_millis(5);
    assert_eq!(queue.on_frame(true, || newer, || 2), None);
    let scheduled = start + VIDEO_RETRY_DELAY;
    assert_eq!(queue.poll_retry(scheduled), Retry::Defer(Duration::from_millis(5)));
    let due = newer + VIDEO_RETRY_DELAY;
    assert_eq!(queue.poll_retry(due), Retry::Probe { sample: 2, replacement_due: None });
    assert_eq!(queue.take(), None);
}

#[test]
fn only_the_latest_replacement_sets_the_compensated_deadline() {
    let start = Instant::now();
    let ns = Duration::from_nanos(1);
    for fps in 30..=60 {
        let long = Duration::from_micros(750_000 / fps);
        for lag in [ns, long - VIDEO_RETRY_DELAY - ns] {
            let wait = long - lag;
            for early in [true, false] {
                let mut slot = VideoRetry::new(fps as u32);
                slot.backoff(lag);
                assert_eq!(slot.on_frame(true, || unreachable!(), || 0), Some(wait));
                for id in 1..=5 {
                    assert_eq!(slot.on_frame(true, || start + Duration::from_millis(id), || id), None);
                }
                let due = start + Duration::from_millis(5) + wait;
                if early {
                    assert_eq!(slot.poll_retry(due - ns), Retry::Defer(ns));
                }
                let replacement_due = (!early).then_some(due);
                assert_eq!(slot.poll_retry(due), Retry::Probe { sample: 5, replacement_due });
                assert_eq!(slot.poll_retry(due), Retry::Empty);
            }
        }
    }
}

#[test]
fn direct_write_discards_a_long_replacement_before_callback_reuse() {
    let start = Instant::now();
    let mut slot = VideoRetry::new(30);
    slot.backoff(Duration::from_millis(1));
    assert_eq!(slot.on_frame(true, || unreachable!(), || 0), Some(Duration::from_millis(24)));
    for id in 1..=3 {
        assert_eq!(slot.on_frame(true, || start + Duration::from_millis(id), || id), None);
    }
    assert_eq!(slot.on_frame(false, || unreachable!(), || unreachable!()), None);
    let latest = start + Duration::from_millis(18);
    assert_eq!(slot.on_frame(true, || latest, || 4), None);
    // The original callback fires 6 ms after sample 4. Only 2 ms of
    // its new short wait remain, irrespective of the old long wait.
    assert_eq!(slot.poll_retry(start + Duration::from_millis(24)), Retry::Defer(Duration::from_millis(2)));
    assert_eq!(slot.poll_retry(latest + VIDEO_RETRY_DELAY), Retry::Probe { sample: 4, replacement_due: None });
}

#[test]
fn success_cancels_stale_retry_and_next_busy_frame_reuses_timer() {
    let mut queue = VideoRetry::new(60);
    assert_eq!(queue.on_frame(true, Instant::now, || 1), Some(VIDEO_RETRY_DELAY));
    assert_eq!(queue.on_frame(false, Instant::now, || 2), None);
    assert_eq!(queue.take(), None);
    assert_eq!(queue.on_frame(true, Instant::now, || 3), Some(VIDEO_RETRY_DELAY));
    assert_eq!(queue.on_frame(false, Instant::now, || 4), None);
    assert_eq!(queue.on_frame(true, Instant::now, || 5), None);
    assert_eq!(queue.take(), Some(5));
}

#[test]
fn busy_retry_or_teardown_consumes_slot_once() {
    let mut queue = VideoRetry::new(60);
    for i in 0..256 {
        assert_eq!(queue.on_frame(true, Instant::now, || i), Some(VIDEO_RETRY_DELAY));
        assert_eq!(queue.take(), Some(i));
        assert_eq!(queue.take(), None);
    }
}

#[test]
fn queue_depth_uses_output_pixels_and_stays_bounded() {
    for (w, h, expected) in [
        (1920, 1080, 6),
        (2560, 1440, 6),
        (3072, 1536, 5),
        (3072, 2048, 4),
        (3072, 2050, 3),
        (3840, 2160, 3),
        (5120, 2880, 3),
        (u32::MAX, u32::MAX, 3),
        (0, 0, 6),
    ] {
        assert_eq!(capture_queue_depth(w, h), expected);
        assert_eq!(capture_queue_depth(h, w), expected);
    }
}

#[test]
fn late_recovery_keeps_the_delay_until_a_direct_write() {
    for (fps, micros) in [(30, 25_000), (60, 12_500)] {
        let mut queue = VideoRetry::new(fps);
        let late = Duration::from_micros(micros);
        assert!(late < Duration::from_secs(1) / fps);
        assert_eq!(queue.on_frame(true, Instant::now, || 1), Some(VIDEO_RETRY_DELAY));
        assert_eq!(queue.take(), Some(1));
        let due = Instant::now();
        queue.on_retry_busy(due, due, None);
        assert_eq!(queue.take(), None);
        assert_eq!(queue.on_frame(true, Instant::now, || 2), Some(late));
        assert_eq!(queue.on_frame(true, Instant::now, || 3), None);
        assert_eq!(queue.take(), Some(3));
        assert_eq!(queue.on_frame(true, Instant::now, || 4), Some(late));
        assert_eq!(queue.on_frame(false, Instant::now, || unreachable!()), None);
        assert_eq!(queue.take(), None);
        assert_eq!(queue.on_frame(true, Instant::now, || 5), Some(VIDEO_RETRY_DELAY));
    }
}

#[test]
fn subtract_dispatch_lateness_without_probing_earlier_than_eight_ms() {
    for (lag, expected_us) in
        [(Duration::from_millis(2), 10_500), (Duration::from_millis(5), 8_000), (Duration::MAX, 8_000)]
    {
        let mut queue = VideoRetry::new(60);
        queue.backoff(lag);
        assert_eq!(queue.on_frame(true, Instant::now, || ()), Some(Duration::from_micros(expected_us)));
        assert_eq!(queue.take(), Some(()));
    }
}

#[test]
fn compensated_wait_matches_duration_arithmetic_at_every_frame_rate() {
    let ns = Duration::from_nanos(1);
    for fps in (29..=61).chain([0, u32::MAX]) {
        let long = Duration::from_micros(750_000 / u64::from(fps.clamp(30, 60)));
        let cutoff = long - VIDEO_RETRY_DELAY;
        for lag in [
            Duration::ZERO,
            ns,
            cutoff - ns,
            cutoff,
            cutoff + ns,
            long,
            Duration::from_secs(1) - ns,
            Duration::from_secs(1),
            Duration::from_secs(2) + ns,
            Duration::new(u64::MAX, 1),
            Duration::MAX,
        ] {
            let mut slot = VideoRetry::new(fps);
            slot.backoff(lag);
            let expected = long.saturating_sub(lag).max(VIDEO_RETRY_DELAY);
            assert_eq!(slot.on_frame(true, || unreachable!(), || ()), Some(expected), "{fps} fps, lag {lag:?}");
        }
    }
}

#[test]
fn regular_backoff_consumes_a_pending_hint_without_reading_the_clock() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    direct(&mut slot);
    assert_eq!(missed_probe(&mut slot, start, Duration::ZERO), VIDEO_RETRY_DELAY);
    // The next busy frame takes the regular long delay, superseding the
    // short-miss hint. A long miss must not leave that hint for a later frame.
    let long = Duration::from_micros(12_500);
    assert_eq!(slot.on_frame(true, || unreachable!(), || ()), Some(long));
    let due = start + Duration::from_millis(17) + long;
    assert_eq!(slot.poll_retry(due), Retry::Probe { sample: (), replacement_due: None });
    slot.on_retry_busy(due, due, None);
    assert_eq!(slot.on_frame(true, || unreachable!(), || ()), Some(VIDEO_RETRY_DELAY));
}

#[test]
fn prolonged_stalls_extend_only_one_short_wait_per_five_failed_pairs() {
    for (fps, late) in [(30, 25_000), (60, 12_500)] {
        let mut queue = VideoRetry::new(fps);
        for id in 0..256 {
            let delay = queue.on_frame(true, Instant::now, || id).unwrap();
            let trial = id != 0 && id % 10 == 0;
            assert_eq!(delay.as_micros(), if id % 2 == 1 || trial { late } else { 8_000 });
            assert_eq!(queue.take(), Some(id));
            let due = Instant::now();
            queue.on_retry_busy(due, due, None);
        }
    }
}

#[test]
fn teardown_releases_a_pending_frame_without_waiting() {
    let frame = std::rc::Rc::new(());
    let mut queue = VideoRetry::new(60);
    assert!(queue.on_frame(true, Instant::now, || frame.clone()).is_some());
    drop(queue);
    assert_eq!(std::rc::Rc::strong_count(&frame), 1);
}

#[test]
fn a_late_extended_timer_can_defer_only_once_for_its_replacement() {
    let mut queue = VideoRetry::new(60);
    let now = Instant::now();
    queue.on_retry_busy(now, now, None);
    let late = Duration::from_micros(12_500);
    assert_eq!(queue.on_frame(true, || now, || 1), Some(late));
    assert_eq!(queue.on_frame(true, || now, || 2), None);
    let newer = now + Duration::from_millis(1);
    assert_eq!(queue.on_frame(true, || newer, || 3), None);
    let first = newer + Duration::from_millis(2);
    assert_eq!(queue.poll_retry(first), Retry::Defer(Duration::from_micros(10_500)));
    assert_eq!(queue.on_frame(true, || first, || 4), None);
    let due = newer + late;
    assert_eq!(queue.poll_retry(due), Retry::Probe { sample: 4, replacement_due: None });
    assert_eq!(queue.take(), None);
}

#[test]
fn expired_or_superseded_replacements_cannot_extend_the_timer() {
    for direct in [false, true] {
        let mut queue = VideoRetry::new(30);
        let now = Instant::now();
        queue.on_retry_busy(now, now, None);
        let delay = queue.on_frame(true, || now, || 1).unwrap();
        assert_eq!(queue.on_frame(true, || now, || 2), None);
        if direct {
            assert_eq!(queue.on_frame(false, || unreachable!(), || unreachable!()), None);
            assert_eq!(queue.poll_retry(now + delay), Retry::Empty);
        } else {
            let due = now + delay;
            assert_eq!(queue.poll_retry(due), Retry::Probe { sample: 2, replacement_due: Some(due) });
        }
        assert_eq!(queue.take(), None);
    }
}

// The original timer and both replacements share one callback. Only the
// last replacement's deadline can explain how late its probe actually was.
fn overdue_miss(slot: &mut VideoRetry<()>, start: Instant, period: Duration, lag: Duration) {
    let scheduled = start + VIDEO_RETRY_DELAY;
    assert_eq!(slot.on_frame(true, || start, || ()), Some(VIDEO_RETRY_DELAY));
    for elapsed in [period / 2, period] {
        assert_eq!(slot.on_frame(true, || start + elapsed, || ()), None);
    }
    let latest_due = scheduled + period;
    let now = latest_due + lag;
    let Retry::Probe { replacement_due, .. } = slot.poll_retry(now) else {
        panic!("expected the latest frame without another timer");
    };
    assert_eq!(replacement_due, Some(latest_due));
    slot.on_retry_busy(now, scheduled, replacement_due);
    assert_eq!(slot.poll_retry(now), Retry::Empty);
}

fn poll_pair(slot: &mut VideoRetry<()>, at: Instant, period: Duration, lag: Duration) -> Retry<()> {
    assert_eq!(slot.on_frame(true, || at, || ()), Some(VIDEO_RETRY_DELAY));
    assert_eq!(slot.on_frame(true, || at + period, || ()), None);
    slot.poll_retry(at + period + VIDEO_RETRY_DELAY + lag)
}

fn prime_pairs(slot: &mut VideoRetry<()>, start: Instant, period: Duration) {
    direct(slot);
    for offset in [0, 3] {
        overdue_miss(slot, start + period * offset, period, Duration::ZERO);
        direct(slot);
    }
}

#[test]
fn repeated_pairs_defer_only_the_replacement_and_learn_its_actual_lag() {
    for fps in [30, 31, 47, 59, 60] {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        for lag in [Duration::ZERO, Duration::from_millis(1), long / 6] {
            let mut slot = VideoRetry::new(fps);
            let start = Instant::now();
            prime_pairs(&mut slot, start, period);
            let at = start + period * 6;
            let delay = long - lag;
            assert_eq!(poll_pair(&mut slot, at, period, lag), Retry::Defer(delay - VIDEO_RETRY_DELAY));
            let due = at + period + long;
            assert_eq!(slot.poll_retry(due), Retry::Probe { sample: (), replacement_due: None });
            assert_eq!(slot.poll_retry(due), Retry::Empty);
            slot.on_retry_written(due);
            direct(&mut slot);
            assert_eq!(busy(&mut slot, at + period * 3), delay);
        }
    }
}

#[test]
fn pair_lag_limit_is_inclusive_for_both_history_and_the_trial() {
    let start = Instant::now();
    let tick = Duration::from_nanos(1);
    for fps in 30..=60 {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let limit = long / 6;
        for first in [limit - tick, limit, limit + tick] {
            for last in [limit - tick, limit, limit + tick] {
                let mut slot = VideoRetry::new(fps);
                direct(&mut slot);
                overdue_miss(&mut slot, start, period, first);
                direct(&mut slot);
                overdue_miss(&mut slot, start + period * 3, period, Duration::ZERO);
                direct(&mut slot);
                let at = start + period * 6;
                let expected = if first <= limit && last <= limit {
                    Retry::Defer(long - last - VIDEO_RETRY_DELAY)
                } else {
                    Retry::Probe { sample: (), replacement_due: Some(at + period + VIDEO_RETRY_DELAY) }
                };
                assert_eq!(poll_pair(&mut slot, at, period, last), expected, "{fps} fps, {first:?}, {last:?}");
            }
        }
    }
}

#[test]
fn an_early_callback_finishes_the_short_wait_even_after_repeated_pairs() {
    for fps in [30, 60] {
        let period = Duration::from_secs(1) / fps;
        let mut slot = VideoRetry::new(fps);
        let start = Instant::now();
        prime_pairs(&mut slot, start, period);
        let at = start + period * 6;
        assert_eq!(slot.on_frame(true, || at, || ()), Some(VIDEO_RETRY_DELAY));
        assert_eq!(slot.on_frame(true, || at + period, || ()), None);

        let due = at + period + VIDEO_RETRY_DELAY;
        let ns = Duration::from_nanos(1);
        assert_eq!(slot.poll_retry(due - ns), Retry::Defer(ns));
        assert_eq!(slot.poll_retry(due), Retry::Probe { sample: (), replacement_due: None });
        assert_eq!(slot.poll_retry(due), Retry::Empty);
        slot.on_retry_written(due);
        direct(&mut slot);
        assert_eq!(busy(&mut slot, at + period * 3), VIDEO_RETRY_DELAY);
    }
}

#[test]
fn both_pair_hints_need_one_direct_write_and_expire_from_the_miss() {
    let ns = Duration::from_nanos(1);
    for fps in 30..=60 {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        for step in [0, 1] {
            for reason in ["limit", "expired", "twice", "late", "no_direct"] {
                let mut slot = VideoRetry::new(fps);
                direct(&mut slot);
                let mut at = Instant::now();
                for i in 0..2 {
                    let lag = if i == step && reason == "late" { long / 6 + ns } else { Duration::ZERO };
                    overdue_miss(&mut slot, at, period, lag);
                    if i != step || reason != "no_direct" {
                        direct(&mut slot);
                    }
                    if i == step && reason == "twice" {
                        direct(&mut slot);
                    }
                    // Exercise the missing direct write while the shorter hint is still live.
                    if i == step && reason == "no_direct" {
                        at += period * 2;
                    } else {
                        at += period + VIDEO_RETRY_DELAY + lag + long * 8 / 3;
                        if i == step && reason == "expired" {
                            at += ns;
                        }
                    }
                }
                let retry = poll_pair(&mut slot, at, period, Duration::ZERO);
                let expected = if reason == "limit" {
                    Retry::Defer(long - VIDEO_RETRY_DELAY)
                } else {
                    Retry::Probe { sample: (), replacement_due: Some(at + period + VIDEO_RETRY_DELAY) }
                };
                assert_eq!(retry, expected, "{fps} {step} {reason}");
            }
        }
    }
}

#[test]
fn unpromoted_overdue_misses_use_the_shorter_window_even_when_pair_eligible() {
    let ns = Duration::from_nanos(1);
    for fps in 30..=60 {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        for lag in [Duration::ZERO, long / 6, long / 6 + ns] {
            for extra in [Duration::ZERO, ns] {
                let mut slot = VideoRetry::new(fps);
                let start = Instant::now();
                direct(&mut slot);
                overdue_miss(&mut slot, start, period, lag);
                let missed = start + period + VIDEO_RETRY_DELAY + lag;
                // No intervening direct write. Only a short miss within the
                // recovery window can confirm the next overdue replacement.
                let at = missed + long * 2 + extra;
                short_miss(&mut slot, at, Duration::ZERO);
                direct(&mut slot);
                overdue_miss(&mut slot, at + period * 2, period, Duration::ZERO);
                let expected = if extra.is_zero() { long } else { VIDEO_RETRY_DELAY };
                assert_eq!(busy(&mut slot, at + period * 4), expected, "{fps} {lag:?} {extra:?}");
            }
        }
    }
}

#[test]
fn a_confirmed_pair_still_probes_a_lone_frame_or_large_spike_without_deferring() {
    for fps in [30, 31, 47, 59, 60] {
        let period = Duration::from_secs(1) / fps;
        let limit = Duration::from_micros(750_000 / u64::from(fps)) / 6;
        let mut slot = VideoRetry::new(fps);
        let start = Instant::now();
        prime_pairs(&mut slot, start, period);
        let at = start + period * 6;
        assert_eq!(slot.on_frame(true, || at, || ()), Some(VIDEO_RETRY_DELAY));
        assert_eq!(slot.poll_retry(at + VIDEO_RETRY_DELAY), Retry::Probe { sample: (), replacement_due: None });
        slot.on_retry_written(at + VIDEO_RETRY_DELAY);
        prime_pairs(&mut slot, at + period * 2, period);
        overdue_miss(&mut slot, at + period * 8, period, limit + Duration::from_nanos(1));
    }
}

#[test]
fn whole_seconds_of_dispatch_lag_cannot_qualify_for_a_pair_trial() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    prime_pairs(&mut slot, start, period);
    overdue_miss(&mut slot, start + period * 6, period, Duration::from_secs(1));
}

#[test]
fn a_lone_short_miss_does_not_extend_the_next_long_replacement_twice() {
    for fps in [30, 60] {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let start = Instant::now();
        let mut slot = VideoRetry::new(fps);
        prime_pairs(&mut slot, start, period);
        short_miss(&mut slot, start + period * 6, Duration::ZERO);
        let at = start + period * 7;
        assert_eq!(slot.on_frame(true, || at, || ()), Some(long));
        assert_eq!(slot.on_frame(true, || at + period, || ()), None);
        let due = at + period + long;
        assert_eq!(slot.poll_retry(due), Retry::Probe { sample: (), replacement_due: Some(due) });
    }
}

#[test]
fn an_overtaken_pair_trial_needs_a_quiet_second() {
    let mut slot = VideoRetry::new(60);
    let period = Duration::from_secs(1) / 60;
    let start = Instant::now();
    // A rejection one nanosecond early must also restart the quiet period.
    let second = Duration::from_secs(1);
    let early = second - Duration::from_nanos(1);
    for (offset, defer) in [(Duration::ZERO, true), (early, false), (early * 2, false), (early * 2 + second, true)] {
        let at = start + offset;
        prime_pairs(&mut slot, at, period);
        let trial = at + period * 6;
        let due = trial + period + VIDEO_RETRY_DELAY;
        if defer {
            assert_eq!(poll_pair(&mut slot, trial, period, Duration::ZERO), Retry::Defer(Duration::from_micros(4500)));
            direct(&mut slot);
            assert_eq!(slot.poll_retry(due + period), Retry::Empty);
        } else {
            overdue_miss(&mut slot, trial, period, Duration::ZERO);
        }
    }
}

#[test]
fn overdue_pair_history_starts_when_the_original_extension_is_spent() {
    let start = Instant::now();
    let tick = Duration::from_nanos(1);
    for fps in 30..=60 {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let cutoff = long - VIDEO_RETRY_DELAY;
        for offset in [cutoff - tick, cutoff, cutoff + tick] {
            // The replacement is exactly on time. Only the original
            // timer has any dispatch lag, equal to the replacement offset.
            let mut slot = VideoRetry::new(fps);
            direct(&mut slot);
            overdue_miss(&mut slot, start, offset, Duration::ZERO);
            assert_eq!(busy(&mut slot, start + period), (long - offset).max(VIDEO_RETRY_DELAY));

            // A single nanosecond of remaining backoff makes this a
            // regular short miss instead of the first overdue pair.
            let mut slot = VideoRetry::new(fps);
            direct(&mut slot);
            overdue_miss(&mut slot, start, offset, Duration::ZERO);
            direct(&mut slot);
            overdue_miss(&mut slot, start + period * 2, period, Duration::ZERO);
            direct(&mut slot);
            let at = start + period * 5;
            let expected = if offset >= cutoff {
                Retry::Defer(cutoff)
            } else {
                Retry::Probe { sample: (), replacement_due: Some(at + period + VIDEO_RETRY_DELAY) }
            };
            assert_eq!(poll_pair(&mut slot, at, period, Duration::ZERO), expected, "{fps} fps, {offset:?}");
        }
    }
}

#[test]
fn repeated_overdue_replacement_charges_only_its_own_dispatch_lag() {
    for fps in 30..=60 {
        let period = Duration::from_secs(1) / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let cutoff = long - VIDEO_RETRY_DELAY;
        let ns = Duration::from_nanos(1);
        for lag in [Duration::ZERO, Duration::from_millis(1), cutoff - ns, cutoff, cutoff + ns] {
            let mut slot = VideoRetry::new(fps);
            let start = Instant::now();
            direct(&mut slot);
            overdue_miss(&mut slot, start, period, Duration::ZERO);
            short_miss(&mut slot, start + period * 2, Duration::ZERO);
            direct(&mut slot);
            overdue_miss(&mut slot, start + period * 4, period, lag);
            assert_eq!(busy(&mut slot, start + period * 6), (long - lag).max(VIDEO_RETRY_DELAY));

            // At the exact cutoff the replacement has no extension left.
            // It must not consume the next trial's one-second cooldown.
            let again = start + Duration::from_millis(300);
            direct(&mut slot);
            overdue_miss(&mut slot, again, period, Duration::ZERO);
            short_miss(&mut slot, again + period * 2, Duration::ZERO);
            direct(&mut slot);
            overdue_miss(&mut slot, again + period * 4, period, Duration::ZERO);
            let expected = if lag < cutoff { VIDEO_RETRY_DELAY } else { long };
            assert_eq!(busy(&mut slot, again + period * 6), expected, "{fps} fps, {lag:?}");
        }
    }
}

#[test]
fn isolated_overdue_probes_require_a_recent_matching_miss() {
    for fps in [30, 60] {
        let period = Duration::from_secs(1) / fps;
        for case in ["ordinary", "recovered", "two_direct", "expired", "stale_overdue", "startup"] {
            let mut slot = VideoRetry::new(fps);
            let start = Instant::now();
            if case != "startup" {
                direct(&mut slot);
            }
            if case != "ordinary" {
                overdue_miss(&mut slot, start, period, Duration::ZERO);
            }
            let at = start + period * if case == "stale_overdue" { 4 } else { 2 };
            if case == "recovered" {
                assert_eq!(busy(&mut slot, at), VIDEO_RETRY_DELAY);
                slot.on_retry_written(at + VIDEO_RETRY_DELAY);
            } else {
                short_miss(&mut slot, at, Duration::ZERO);
            }
            direct(&mut slot);
            if case == "two_direct" {
                direct(&mut slot);
            }
            let next = at + period * if case == "expired" { 3 } else { 2 };
            overdue_miss(&mut slot, next, period, Duration::ZERO);
            assert_eq!(busy(&mut slot, next + period * 2), VIDEO_RETRY_DELAY, "{case} {fps}");
        }
    }
}

#[test]
fn an_overtaken_adjustment_waits_for_a_quiet_second_or_a_successful_long_probe() {
    let period = Duration::from_secs(1) / 60;
    let long = Duration::from_micros(12_500);
    let start = Instant::now();
    let mut slot = VideoRetry::new(60);
    // Repeated overruns keep the cooldown alive. At exactly one second
    // the trial is available again, and a long success clears it early.
    for (offset, expected) in
        [(0, long), (700, VIDEO_RETRY_DELAY), (1400, VIDEO_RETRY_DELAY), (2400, long), (2700, long)]
    {
        let at = start + Duration::from_millis(offset);
        direct(&mut slot);
        overdue_miss(&mut slot, at, period, Duration::ZERO);
        short_miss(&mut slot, at + period * 2, Duration::ZERO);
        direct(&mut slot);
        overdue_miss(&mut slot, at + period * 4, period, Duration::ZERO);
        let next = at + period * 6;
        assert_eq!(slot.on_frame(true, || next, || ()), Some(expected), "{offset}");
        if offset == 0 {
            direct(&mut slot);
            assert_eq!(slot.poll_retry(next + period), Retry::Empty);
        } else {
            assert_eq!(slot.take(), Some(()));
            slot.on_retry_written(next + expected);
        }
    }
}

#[test]
fn ordinary_and_deferred_probes_use_the_actual_timer_deadline() {
    for replace in [false, true] {
        let mut queue = VideoRetry::new(60);
        let start = Instant::now();
        let mut scheduled = start + queue.on_frame(true, || start, || 1).unwrap();
        if replace {
            let newer = start + Duration::from_millis(5);
            assert_eq!(queue.on_frame(true, || newer, || 2), None);
            let Retry::Defer(wait) = queue.poll_retry(scheduled) else { panic!("expected deferral") };
            // Scheduling itself took one millisecond on the serial queue.
            scheduled += wait + Duration::from_millis(1);
        }
        let now = scheduled + Duration::from_millis(2);
        let expected = if replace { 2 } else { 1 };
        assert_eq!(queue.poll_retry(now), Retry::Probe { sample: expected, replacement_due: None });
        queue.on_retry_busy(now, scheduled, None);
        assert_eq!(queue.on_frame(true, || now, || 3), Some(Duration::from_micros(10_500)));
    }
}

fn direct(slot: &mut VideoRetry<()>) {
    assert_eq!(slot.on_frame(false, || unreachable!(), || unreachable!()), None);
}

fn busy(slot: &mut VideoRetry<()>, at: Instant) -> Duration {
    let delay = slot.on_frame(true, || at, || ()).unwrap();
    assert_eq!(slot.take(), Some(()));
    delay
}

// One short miss, followed by a successful extended probe.
fn recover(slot: &mut VideoRetry<()>, at: Instant, lag: Duration) -> Duration {
    assert_eq!(busy(slot, at), VIDEO_RETRY_DELAY);
    let due = at + VIDEO_RETRY_DELAY;
    slot.on_retry_busy(due + lag, due, None);
    let long = busy(slot, at + Duration::from_millis(16));
    slot.on_retry_written(at + Duration::from_millis(16) + long);
    long
}

#[test]
fn empty_polls_preserve_recovery_until_the_next_timer_is_armed() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    direct(&mut slot);
    let delay = recover(&mut slot, start, Duration::from_millis(2));
    let recovered = start + Duration::from_millis(16) + delay;
    assert_eq!(slot.poll_retry(recovered), Retry::Empty);
    direct(&mut slot);
    assert_eq!(slot.take(), None);
    let next = recovered + Duration::from_millis(20);
    assert_eq!(slot.on_frame(true, || next, || ()), Some(delay));
    // Once armed, a replacement gets a full compensated wait of its own.
    let step = Duration::from_millis(1);
    assert_eq!(slot.on_frame(true, || next + step, || ()), None);
    assert_eq!(slot.poll_retry(next + delay), Retry::Defer(step));
    assert_eq!(slot.poll_retry(next + delay + step), Retry::Probe { sample: (), replacement_due: None });
    assert_eq!(slot.poll_retry(next + delay + step), Retry::Empty);
}

#[test]
fn clearing_a_hint_does_not_leave_an_empty_callback_armed() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    direct(&mut slot);
    short_miss(&mut slot, start, Duration::ZERO);
    direct(&mut slot);
    short_miss(&mut slot, start + Duration::from_millis(32), Duration::ZERO);
    direct(&mut slot);
    direct(&mut slot);
    // The hint would still be valid here. No expiry check or timer reuse is needed.
    assert_eq!(slot.on_frame(true, || unreachable!(), || ()), Some(VIDEO_RETRY_DELAY));
    assert_eq!(slot.take(), Some(()));
}

#[test]
fn one_direct_write_can_bridge_recurring_pressure_with_compensated_delay() {
    let start = Instant::now();
    for (fps, micros) in [(30, 23_000), (60, 10_500)] {
        let mut slot = VideoRetry::new(fps);
        direct(&mut slot);
        let delay = recover(&mut slot, start, Duration::from_millis(2));
        assert_eq!(delay, Duration::from_micros(micros));
        let mut at = start + Duration::from_millis(16) + delay;
        for _ in 0..10 {
            direct(&mut slot);
            at += Duration::from_secs(2) / fps - delay;
            assert_eq!(busy(&mut slot, at), delay);
            at += delay;
            slot.on_retry_written(at);
        }
    }
}

#[test]
fn startup_and_two_direct_writes_do_not_prime_the_next_burst() {
    let start = Instant::now();
    for startup in [true, false] {
        let mut slot = VideoRetry::new(60);
        if !startup {
            direct(&mut slot);
        }
        recover(&mut slot, start, Duration::ZERO);
        if !startup {
            direct(&mut slot);
        }
        direct(&mut slot);
        assert_eq!(slot.on_frame(true, || unreachable!(), || ()), Some(VIDEO_RETRY_DELAY));
    }
}

#[test]
fn static_gap_expires_recovery_at_both_frame_rates() {
    let start = Instant::now();
    for (fps, limit) in [(30, 50), (60, 25)] {
        for expired in [false, true] {
            let mut slot = VideoRetry::new(fps);
            direct(&mut slot);
            let long = recover(&mut slot, start, Duration::ZERO);
            direct(&mut slot);
            let deadline = start + Duration::from_millis(16 + limit) + long;
            let at = if expired { deadline + Duration::from_nanos(1) } else { deadline };
            assert_eq!(busy(&mut slot, at), if expired { VIDEO_RETRY_DELAY } else { long });
        }
    }
}

#[test]
fn fast_recovery_prevents_a_later_stall_from_priming_the_burst() {
    let start = Instant::now();
    let mut slot = VideoRetry::new(60);
    direct(&mut slot);
    assert_eq!(busy(&mut slot, start), VIDEO_RETRY_DELAY);
    slot.on_retry_written(start + VIDEO_RETRY_DELAY);
    recover(&mut slot, start + Duration::from_millis(17), Duration::ZERO);
    direct(&mut slot);
    assert_eq!(busy(&mut slot, start + Duration::from_millis(66)), VIDEO_RETRY_DELAY);
}

#[test]
fn a_failed_borrowed_probe_preserves_normal_backoff_but_cannot_prime_again() {
    let start = Instant::now();
    let mut slot = VideoRetry::new(60);
    direct(&mut slot);
    let long = recover(&mut slot, start, Duration::ZERO);
    direct(&mut slot);
    assert_eq!(busy(&mut slot, start + Duration::from_millis(50)), long);
    let due = start + Duration::from_millis(50) + long;
    slot.on_retry_busy(due + Duration::from_millis(2), due, None);
    assert_eq!(busy(&mut slot, start + Duration::from_millis(67)), Duration::from_micros(10_500));
    slot.on_retry_written(start + Duration::from_millis(78));
    direct(&mut slot);
    assert_eq!(busy(&mut slot, start + Duration::from_millis(100)), VIDEO_RETRY_DELAY);
}

fn short_miss(slot: &mut VideoRetry<()>, at: Instant, lag: Duration) {
    assert_eq!(busy(slot, at), VIDEO_RETRY_DELAY);
    let due = at + VIDEO_RETRY_DELAY;
    slot.on_retry_busy(due + lag, due, None);
}

#[test]
fn two_isolated_misses_try_the_adjusted_delay_then_learn_from_the_write() {
    for (fps, micros) in [(30, 23_000), (60, 10_500)] {
        let mut slot = VideoRetry::new(fps);
        let start = Instant::now();
        let step = Duration::from_secs(2) / fps;
        direct(&mut slot);
        short_miss(&mut slot, start, Duration::ZERO);
        direct(&mut slot);
        short_miss(&mut slot, start + step, Duration::from_millis(2));
        direct(&mut slot);
        let delay = busy(&mut slot, start + step * 2);
        assert_eq!(delay, Duration::from_micros(micros));
        slot.on_retry_written(start + step * 2 + delay);
        direct(&mut slot);
        assert_eq!(busy(&mut slot, start + step * 3), delay);
    }
}

#[test]
fn trial_and_recovery_expire_from_their_own_probes_at_every_frame_rate() {
    let start = Instant::now();
    let lag = Duration::from_nanos(123_456);
    for fps in 30..=60 {
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let second = start + Duration::from_secs(2) / fps;
        let trial_limit = second + VIDEO_RETRY_DELAY + lag + long * 8 / 3;
        for (trial_extra, recovery_extra) in [(1, 0), (0, 0), (0, 1)] {
            let mut slot = VideoRetry::new(fps);
            direct(&mut slot);
            short_miss(&mut slot, start, lag);
            direct(&mut slot);
            short_miss(&mut slot, second, lag);
            direct(&mut slot);
            let at = trial_limit + Duration::from_nanos(trial_extra);
            let delay = busy(&mut slot, at);
            if trial_extra != 0 {
                assert_eq!(delay, VIDEO_RETRY_DELAY, "expired trial at {fps} fps");
                continue;
            }
            assert_eq!(delay, long - lag, "trial at {fps} fps");
            let written = at + delay;
            slot.on_retry_written(written);
            direct(&mut slot);
            let next = written + long * 2 + Duration::from_nanos(recovery_extra);
            let expected = if recovery_extra == 0 { delay } else { VIDEO_RETRY_DELAY };
            assert_eq!(busy(&mut slot, next), expected, "recovery at {fps} fps");
        }
    }
}

#[test]
fn recovery_preserves_the_last_nanosecond_of_an_extension() {
    let start = Instant::now();
    let ns = Duration::from_nanos(1);
    for fps in 30..=60 {
        let mut slot = VideoRetry::new(fps);
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let step = long * 2;
        direct(&mut slot);
        short_miss(&mut slot, start, Duration::ZERO);
        direct(&mut slot);
        short_miss(&mut slot, start + step, long - VIDEO_RETRY_DELAY - ns);
        direct(&mut slot);
        let trial = start + step * 2;
        let delay = busy(&mut slot, trial);
        assert_eq!(delay, VIDEO_RETRY_DELAY + ns);
        slot.on_retry_written(trial + delay);
        direct(&mut slot);
        // Exactly at the recovery deadline, the successful delay still applies.
        assert_eq!(busy(&mut slot, trial + delay + step), delay);
    }
}

#[test]
fn a_gap_or_second_direct_write_breaks_either_step_of_confirmation() {
    for (fps, ttl_ns) in [(30, 66_666_666), (60, 33_333_333)] {
        for prior_misses in [1, 2] {
            for (extra, double) in [(0, false), (1, false), (0, true)] {
                let mut slot = VideoRetry::new(fps);
                let mut at = Instant::now();
                for _ in 0..prior_misses {
                    direct(&mut slot);
                    short_miss(&mut slot, at, Duration::ZERO);
                    at += VIDEO_RETRY_DELAY + Duration::from_nanos(ttl_ns);
                }
                direct(&mut slot);
                if double {
                    direct(&mut slot);
                }
                at += Duration::from_nanos(extra);
                if prior_misses == 1 {
                    short_miss(&mut slot, at, Duration::ZERO);
                    direct(&mut slot);
                    at += Duration::from_secs(2) / fps;
                }
                let delay = busy(&mut slot, at);
                assert_eq!(delay > VIDEO_RETRY_DELAY, extra == 0 && !double);
            }
        }
    }
}

#[test]
fn startup_and_short_success_cannot_confirm_isolated_misses() {
    let start = Instant::now();
    let step = Duration::from_secs(2) / 60;
    let mut slot = VideoRetry::new(60);
    short_miss(&mut slot, start, Duration::ZERO);
    for id in 1..32 {
        direct(&mut slot);
        let at = start + step * id;
        if id % 2 == 1 {
            short_miss(&mut slot, at, Duration::ZERO);
        } else {
            assert_eq!(busy(&mut slot, at), VIDEO_RETRY_DELAY);
            slot.on_retry_written(at + VIDEO_RETRY_DELAY);
        }
    }
}

#[test]
fn dispatch_lateness_cannot_confirm_a_short_miss_on_the_following_frame() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    direct(&mut slot);
    short_miss(&mut slot, start, Duration::ZERO);
    direct(&mut slot);
    short_miss(&mut slot, start + period * 2, Duration::from_millis(5));
    short_miss(&mut slot, start + period * 3, Duration::ZERO);
    direct(&mut slot);
    assert_eq!(busy(&mut slot, start + period * 5), VIDEO_RETRY_DELAY);
}

#[test]
fn failed_or_overtaken_trials_require_fresh_misses_after_one_second() {
    for overtaken in [false, true] {
        let mut slot = VideoRetry::new(60);
        let step = Duration::from_millis(33);
        let start = Instant::now();
        for i in 0..2 {
            direct(&mut slot);
            short_miss(&mut slot, start + step * i, Duration::ZERO);
        }
        direct(&mut slot);
        let at = start + step * 2;
        let delay = slot.on_frame(true, || at, || ()).unwrap();
        assert_eq!(delay, Duration::from_micros(12_500));
        if overtaken {
            direct(&mut slot);
            assert_eq!(slot.take(), None);
        } else {
            assert_eq!(slot.take(), Some(()));
            slot.on_retry_busy(at + delay, at + delay, None);
            direct(&mut slot);
        }
        let boundary = at + Duration::from_secs(1) - VIDEO_RETRY_DELAY;
        for i in (0..=4).rev() {
            short_miss(&mut slot, boundary - step * i, Duration::ZERO);
            direct(&mut slot);
        }
        short_miss(&mut slot, boundary + step, Duration::ZERO);
        direct(&mut slot);
        assert_eq!(busy(&mut slot, boundary + step * 2), delay);
    }
}

#[test]
fn overtaken_wait_expires_at_one_second_for_both_trial_paths() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    let ns = Duration::from_nanos(1);
    for fps in 30..=60 {
        let period = second / fps;
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let step = long * 2;
        let trial = start + step * 2;
        for elapsed in [second - ns, second, second + ns] {
            let overtake = || {
                // Start with isolated misses so the pair-specific cooldown is clear.
                let mut slot = VideoRetry::new(fps);
                for at in [start, start + step] {
                    direct(&mut slot);
                    short_miss(&mut slot, at, Duration::ZERO);
                }
                direct(&mut slot);
                assert_eq!(slot.on_frame(true, || trial, || ()), Some(long));
                direct(&mut slot);
                assert_eq!(slot.poll_retry(trial + long), Retry::Empty);
                slot
            };
            let now = trial + elapsed;
            let mut slot = overtake();
            // The first miss must qualify, even though the second always comes after expiry.
            let first = now - VIDEO_RETRY_DELAY;
            short_miss(&mut slot, first, Duration::ZERO);
            direct(&mut slot);
            short_miss(&mut slot, first + step, Duration::ZERO);
            direct(&mut slot);
            let expected = if elapsed < second { VIDEO_RETRY_DELAY } else { long };
            assert_eq!(busy(&mut slot, first + step * 2), expected, "{fps} fps, {elapsed:?}");

            let mut slot = overtake();
            let at = now - period - VIDEO_RETRY_DELAY;
            prime_pairs(&mut slot, at - period * 6, period);
            let expected = if elapsed < second {
                Retry::Probe { sample: (), replacement_due: Some(now) }
            } else {
                Retry::Defer(long - VIDEO_RETRY_DELAY)
            };
            assert_eq!(poll_pair(&mut slot, at, period, Duration::ZERO), expected, "{fps} fps, {elapsed:?}");
        }
    }
}

#[test]
fn trial_cooldown_does_not_block_normal_backoff_or_proven_recovery() {
    let mut slot = VideoRetry::new(60);
    let start = Instant::now();
    let step = Duration::from_millis(33);
    for i in 0..2 {
        direct(&mut slot);
        short_miss(&mut slot, start + step * i, Duration::ZERO);
    }
    direct(&mut slot);
    let at = start + step * 2;
    let delay = busy(&mut slot, at);
    slot.on_retry_busy(at + delay, at + delay, None);
    direct(&mut slot);
    assert_eq!(recover(&mut slot, at + step, Duration::ZERO), delay);
    direct(&mut slot);
    assert_eq!(busy(&mut slot, at + step * 2 + Duration::from_millis(16)), delay);
}

fn missed_probe(slot: &mut VideoRetry<()>, at: Instant, lag: Duration) -> Duration {
    let delay = busy(slot, at);
    let due = at + delay;
    slot.on_retry_busy(due + lag, due, None);
    delay
}

#[test]
fn startup_and_borrowed_misses_charge_the_original_timer_across_replacements() {
    let start = Instant::now();
    let offset = Duration::from_millis(1);
    let ns = Duration::from_nanos(1);
    for fps in [30, 47, 60] {
        let long = Duration::from_micros(750_000 / u64::from(fps));
        let cutoff = long - VIDEO_RETRY_DELAY;
        for borrowed in [false, true] {
            for lag in [offset, cutoff - ns, cutoff, cutoff + ns, Duration::from_secs(1)] {
                let mut slot = VideoRetry::new(fps);
                let delay = if borrowed {
                    direct(&mut slot);
                    let delay = recover(&mut slot, start, offset);
                    assert_eq!(delay, long - offset);
                    direct(&mut slot);
                    delay
                } else {
                    VIDEO_RETRY_DELAY
                };
                let at = start + Duration::from_millis(50);
                assert_eq!(slot.on_frame(true, || at, || ()), Some(delay));
                assert_eq!(slot.on_frame(true, || at + offset, || ()), None);
                let due = at + delay;
                let now = due + lag;
                let Retry::Probe { replacement_due, .. } = slot.poll_retry(now) else {
                    panic!("expected an overdue replacement");
                };
                assert_eq!(replacement_due, Some(due + offset));
                slot.on_retry_busy(now, due, replacement_due);
                let expected = long.saturating_sub(lag).max(VIDEO_RETRY_DELAY);
                let next = now + offset;
                assert_eq!(busy(&mut slot, next), expected);

                // A successful retry after either miss must not lend its
                // delay to a new burst across a single direct write.
                slot.on_retry_written(next + expected);
                direct(&mut slot);
                assert_eq!(busy(&mut slot, next + expected + offset), VIDEO_RETRY_DELAY);
            }
        }
    }
}

#[test]
fn one_nanosecond_above_the_short_wait_still_counts_as_a_long_probe() {
    let start = Instant::now();
    let tick = Duration::from_millis(40);
    let ns = Duration::from_nanos(1);
    let next_lag = Duration::from_micros(750);
    for fps in [30, 47, 60] {
        let late = Duration::from_micros(750_000 / u64::from(fps));
        let cutoff = late - VIDEO_RETRY_DELAY;
        for lag in [cutoff - ns, cutoff, cutoff + ns] {
            let mut slot = VideoRetry::new(fps);
            assert_eq!(missed_probe(&mut slot, start, lag), VIDEO_RETRY_DELAY);
            let second = missed_probe(&mut slot, start + tick, next_lag);
            // Only a long miss resets to the short wait. A short miss must
            // compensate for its own dispatch lag on the following probe.
            let third = busy(&mut slot, start + tick * 2);
            if lag < cutoff {
                assert_eq!((second, third), (VIDEO_RETRY_DELAY + ns, VIDEO_RETRY_DELAY));
            } else {
                assert_eq!((second, third), (VIDEO_RETRY_DELAY, late - next_lag));
            }
        }
    }
}

#[test]
fn alternating_stalls_recover_in_either_phase_with_dispatch_lag() {
    for (fps, stall) in [(30, 24), (60, 12)] {
        for phase in [0, 1] {
            let mut slot = VideoRetry::new(fps);
            let start = Instant::now();
            let period = Duration::from_secs(1) / fps;
            let lag = Duration::from_millis(2);
            for id in 0..128 {
                let at = start + period * id;
                let delay = busy(&mut slot, at);
                let ready = id % 2 == phase && delay + lag >= Duration::from_millis(stall);
                assert_eq!(ready, id % 2 == phase && (id == 1 || id >= 10));
                let due = at + delay;
                if ready {
                    slot.on_retry_written(due + lag);
                } else {
                    slot.on_retry_busy(due + lag, due, None);
                }
            }
        }
    }
}

#[test]
fn failed_trial_uses_current_dispatch_lag_for_the_regular_wait() {
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    for (lag_ms, expected_us) in [(0, 12_500), (2, 10_500), (5, 8_000)] {
        let mut slot = VideoRetry::new(60);
        for id in 0..10 {
            missed_probe(&mut slot, start + period * id, Duration::from_millis(1));
        }
        let trial = missed_probe(&mut slot, start + period * 10, Duration::from_millis(lag_ms));
        assert_eq!(trial, Duration::from_micros(11_500));
        let next = missed_probe(&mut slot, start + period * 11, Duration::ZERO);
        assert_eq!(next, Duration::from_micros(expected_us));
        let after = busy(&mut slot, start + period * 12);
        assert_eq!(after == VIDEO_RETRY_DELAY, next > VIDEO_RETRY_DELAY);
    }
}

#[test]
fn direct_write_resets_partial_full_and_successful_trials() {
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    for count in [8, 10, 11] {
        let mut slot = VideoRetry::new(60);
        for id in 0..count {
            let at = start + period * id;
            if id == 10 {
                let delay = busy(&mut slot, at);
                slot.on_retry_written(at + delay);
            } else {
                missed_probe(&mut slot, at, Duration::ZERO);
            }
        }
        direct(&mut slot);
        for id in 0..10 {
            let delay = missed_probe(&mut slot, start + period * (count + 1 + id), Duration::ZERO);
            assert_eq!(delay == VIDEO_RETRY_DELAY, id % 2 == 0);
        }
    }
}

#[test]
fn ordinary_retry_success_clears_prior_long_misses() {
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    for index in [8, 9] {
        let mut slot = VideoRetry::new(60);
        for id in 0..index {
            missed_probe(&mut slot, start + period * id, Duration::ZERO);
        }
        let at = start + period * index;
        let delay = busy(&mut slot, at);
        slot.on_retry_written(at + delay);
        for id in 1..=8 {
            let next = missed_probe(&mut slot, at + period * id, Duration::ZERO);
            assert_eq!(next == VIDEO_RETRY_DELAY, (index + id) % 2 == 1);
        }
    }
}

#[test]
fn another_prolonged_stall_after_recovery_returns_to_alternating() {
    let start = Instant::now();
    let period = Duration::from_secs(1) / 60;
    let mut slot = VideoRetry::new(60);
    for id in 0..10 {
        missed_probe(&mut slot, start + period * id, Duration::ZERO);
    }
    for id in 10..14 {
        let at = start + period * id;
        let delay = busy(&mut slot, at);
        assert_eq!(delay, Duration::from_micros(12_500));
        slot.on_retry_written(at + delay);
    }
    for id in 14..22 {
        let delay = missed_probe(&mut slot, start + period * id, Duration::ZERO);
        assert_eq!(delay == VIDEO_RETRY_DELAY, id >= 17 && id % 2 == 1);
    }
}
