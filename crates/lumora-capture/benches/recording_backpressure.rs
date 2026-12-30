//! Deterministic writer-readiness replay. Counts only, no native timing.
//! cargo bench --locked -j 1 -p lumora-capture --bench recording_backpressure
//! Add `-- --frames` to compare the fixed and adaptive policies (S).
//! Add `-- --encoding` to compare adaptive retries with recovery feedback (AH).
//! Use `-- --encoding-mixed` for short non-periodic clips (AH).
//! Add `-- --frames-2` or `-- --frames-2-mixed` for intermittent stalls (AS).
//! Add `-- --encoding-2` or `-- --encoding-2-mixed` for prolonged stalls (AV).
//! Use `-- --encoding-2-dense` for sustained backpressure with jitter (AV).
//! Use `-- --encoding-3` for a short three-round hot replay (AW).
//! Use `-- --encoding-4` for four rounds including blocked input, optionally with `--reverse`.
//! Use `-- --encoding-5` for five rounds with dispatch lag and overdue replacements.
//! Use `-- --encoding-6` for six short rounds including paired stalls, optionally with `--reverse`.
//! Use `-- --encoding-7` for seven short rounds including paired stalls.
//! Use `-- --encoding-8` for eight short rounds of the same cases, optionally with `--reverse`.
//! Use `-- --encoding-9` for nine short rounds including direct writes, optionally with `--reverse`.
//! Use `-- --encoding-10` for ten short rounds including delay cutoffs, replacements and recovery.
//! Use `-- --encoding-11` for eleven short rounds including hint resets and callback reuse.
//! Use `-- --encoding-12` for twelve short rounds including discarded hints and superseded timers.
//! Use `-- --frames-4` for a short four-round frame-drop replay.
//! Use `-- --frames-5` for five rounds with overdue replacements, or
//! `-- --frames-5-mixed` for short non-periodic clips with dispatch spikes.
//! Use `-- --frames-6` for one short paired-stall pass or `-- --frames-6-mixed` for seeded clips.
//! Use `-- --frames-7` for seven short paired-policy rounds.
//! Use `-- --frames-8` for eight short paired-policy rounds.
//! Use `-- --frames-9` through `-- --frames-15` for short paired-policy rounds.
//! Add `--reverse` to start with the latest policy in these replays.

#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use std::rc::Rc;
use std::time::{Duration, Instant};
use video_retry::{capture_queue_depth, Retry, VideoRetry, VIDEO_RETRY_DELAY};

const FRAMES: usize = 4_096;

fn main() {
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--frames" => return frames(false),
            "--encoding" => return frames(true),
            "--encoding-mixed" => return mixed([Policy::Adaptive, Policy::Recovery]),
            "--frames-2" => return drops(),
            "--frames-2-mixed" => return mixed([Policy::Recovery, Policy::Intermittent]),
            "--frames-3" => return timer_lag(),
            "--frames-4" => return frame_drop_round4(),
            "--frames-5" => return frame_drop_round5(),
            "--frames-5-mixed" => return mixed([Policy::Shifted, Policy::Latest]),
            "--frames-6" => return frame_drop_round6(false),
            "--frames-6-mixed" => return frame_drop_round6(true),
            "--frames-7" => return frame_drop_rounds(7),
            "--frames-8" => return frame_drop_rounds(8),
            "--frames-9" => return frame_drop_rounds(9),
            "--frames-10" => return frame_drop_rounds(10),
            "--frames-11" => return frame_drop_rounds(11),
            "--frames-12" => return frame_drop_rounds(12),
            "--frames-13" => return frame_drop_rounds(13),
            "--frames-14" => return frame_drop_rounds(14),
            "--frames-15" => return frame_drop_rounds(15),
            "--encoding-2" => return encoding_pressure(),
            "--encoding-2-mixed" => return mixed([Policy::Intermittent, Policy::Shifted]),
            "--encoding-2-dense" => return clips([Policy::Intermittent, Policy::Shifted], true),
            "--encoding-3" => return encoding_rounds(3),
            "--encoding-4" => return encoding_rounds(4),
            "--encoding-5" => return encoding_rounds(5),
            "--encoding-6" => return encoding_rounds(6),
            "--encoding-7" => return encoding_rounds(7),
            "--encoding-8" => return encoding_rounds(8),
            "--encoding-9" => return encoding_rounds(9),
            "--encoding-10" => return encoding_rounds(10),
            "--encoding-11" => return encoding_rounds(11),
            "--encoding-12" => return encoding_rounds(12),
            _ => {}
        }
    }
    println!("case\tpolicy\tframes\tprobes\trecovered\twritten\tdropped\tpeak_pending");
    // Replay a four-frame pattern at 60 fps. Each entry is the number
    // of milliseconds until the input is ready, relative to frame arrival.
    // The b350cc7 callback returns immediately on a busy input.
    let period = Duration::from_secs(1) / 60;
    assert!(VIDEO_RETRY_DELAY < period);
    for (name, stalls, direct, rescued) in [
        ("ready", [0, 0, 0, 0], 4096, 0),
        ("burst", [2, 6, 12, 0], 1024, 2048),
        ("sustained", [12, 12, 12, 0], 1024, 0),
        ("blocked", [17, 17, 17, 17], 0, 0),
    ] {
        for retry in [false, true] {
            let mut slot = VideoRetry::new(60);
            let mut written = Vec::new();
            let mut probes = 0;
            let mut recovered = 0;
            for id in 0..FRAMES {
                let stall = Duration::from_millis(stalls[id % 4]);
                let busy = !stall.is_zero();
                if !busy {
                    written.push(id);
                }
                // Historical M replay keeps a fixed delay (no busy feedback).
                if retry && slot.on_frame(busy, Instant::now, || id).is_some() {
                    probes += 1;
                    let pending = slot.take().unwrap();
                    if stall <= VIDEO_RETRY_DELAY {
                        written.push(pending);
                        recovered += 1;
                    }
                }
            }
            let expected = (0..FRAMES).filter(|i| stalls[i % 4] == 0 || (retry && stalls[i % 4] <= 8));
            assert!(written.iter().copied().eq(expected));
            assert_eq!(probes, if retry { FRAMES - direct } else { 0 });
            assert_eq!(recovered, if retry { rescued } else { 0 });
            assert!(slot.take().is_none());
            let policy = if retry { "retry" } else { "b350cc7" };
            let count = written.len();
            assert_eq!(count, direct + recovered);
            let lost = FRAMES - count;
            let peak = usize::from(probes > 0);
            println!("{name}\t{policy}\t{FRAMES}\t{probes}\t{recovered}\t{count}\t{lost}\t{peak}");
        }
    }
}

// AS3: a timer callback arrives after the next frame. The current frame must
// receive the short wait before it is probed, even when the old timer was
// already armed.
fn timer_lag() {
    println!("case\tpolicy\tfps\tframes\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    for (mode, label) in [(Policy::Recovery, "recovery"), (Policy::Intermittent, "intermittent")] {
        let (written, probes, deferred, peak, held) =
            replay(mode, 60, [8, 8, 8, 0], [12, 0, 0, 0].map(Duration::from_millis), FRAMES);
        let count = written.len();
        assert!(written.windows(2).all(|pair| pair[0] < pair[1]));
        println!(
            "timer_lag\t{label}\t60\t{FRAMES}\t{probes}\t{deferred}\t{count}\t{}\t{peak}\t{}",
            FRAMES - count,
            held.as_micros()
        );
    }
}

// AS4 keeps the frame-drop check short while covering direct, burst, sustained
// and dispatch-jitter paths in four internal rounds.
fn frame_drop_round4() {
    println!("round\tcase\tpolicy\tfps\tframes\telapsed_us\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    let cases = [
        ("ready", 60, [0, 0, 0, 0], [0, 0, 0, 0]),
        ("burst", 60, [2, 6, 12, 0], [0, 0, 0, 0]),
        ("sustained", 60, [12, 12, 12, 0], [0, 0, 0, 0]),
        ("jitter", 60, [12, 10, 10, 0], [0, 5, 0, 0]),
    ];
    for round in 1..=4 {
        for (case, fps, stalls, lag) in cases {
            for (mode, policy) in [(Policy::Fixed, "9d1c809"), (Policy::Adaptive, "adaptive")] {
                let start = Instant::now();
                let (written, probes, deferred, peak, held) =
                    replay(mode, fps, stalls, lag.map(Duration::from_millis), FRAMES);
                let elapsed_us = start.elapsed().as_micros();
                let count = written.len();
                assert!(written.windows(2).all(|pair| pair[0] < pair[1]));
                std::hint::black_box((elapsed_us, count, probes, deferred, peak, held));
                println!(
                    "{round}\t{case}\t{policy}\t{fps}\t{FRAMES}\t{elapsed_us}\t{probes}\t{deferred}\t{count}\t{}\t{peak}\t{}",
                    FRAMES - count,
                    held.as_micros()
                );
            }
        }
    }
}

// AS5 keeps the full busy and success feedback in both arms. Alternate
// their order and check each frame ID outside the measured interval.
fn frame_drop_round5() {
    println!("round\tcase\tpolicy\tfps\tframes\telapsed_us\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    let mut policies = [(Policy::Shifted, "d8acb38"), (Policy::Latest, "latest")];
    let twice = |[a, b, c, d]: [u64; 4]| [a, b, c, d, a, b, c, d];
    for round in 1..=5 {
        for (fps, busy, late, extra) in [(30, 24, 34, 10), (60, 12, 17, 5)] {
            let slow = [busy, busy, busy, 0];
            let late_first = twice([late, 0, 0, 0]);
            for (case, stalls, lag) in [
                ("ready", [0; 8], [0; 8]),
                ("burst", twice([2, 6, busy, 0]), [0; 8]),
                ("sustained", twice(slow), [0; 8]),
                ("blocked", [40; 8], [0; 8]),
                ("defer", twice([8, 8, 8, 0]), twice([late - 5, 0, 0, 0])),
                ("overdue", twice(slow), late_first),
                ("overrun", twice([busy, busy, 2, 0]), twice([late, 0, extra, 0])),
                ("blocked_lag", [40; 8], late_first),
                ("switch", [busy, busy, busy, 0, busy, busy, 2, 0], [late, 0, 0, 0, late, 0, extra, 0]),
            ] {
                let lag = lag.map(Duration::from_millis);
                for (mode, policy) in policies {
                    let start = Instant::now();
                    let (ids, probes, deferred, peak, held) = replay(mode, fps, stalls, lag, FRAMES);
                    let elapsed_us = start.elapsed().as_micros();
                    let latest = mode == Policy::Latest;
                    let expected = (0..FRAMES as u32).filter(|&id| match case {
                        "ready" => true,
                        "burst" => id % 4 != 2,
                        "sustained" => id >= 8 || id % 4 != 0,
                        "blocked" | "blocked_lag" => false,
                        "defer" => id % 4 != 0,
                        // Two groups establish the pattern. The first corrected
                        // probe writes frame 10, then recovery bridges each direct write.
                        "overdue" => id % 4 == 3 || (latest && id >= 10 && id % 4 != 0),
                        "overrun" => id % 4 >= 2,
                        // The first speculative long wait is overtaken. Repeated
                        // phase changes must not keep losing the fast frame.
                        "switch" => id % 4 == 3 || (id % 8 == 6 && (!latest || id != 14)),
                        _ => unreachable!(),
                    });
                    assert!(ids.iter().copied().eq(expected), "{case} {fps} {policy}");
                    assert_eq!(peak, usize::from(case != "ready"));
                    assert_eq!(deferred, if case == "defer" { 1024 } else { 0 });
                    let expected_probes = match case {
                        "ready" => 0,
                        "blocked" => 4096,
                        "burst" | "sustained" | "blocked_lag" => 3072,
                        "switch" if latest => 2047,
                        _ => 2048,
                    };
                    assert_eq!(probes, expected_probes, "{case} {fps} {policy}");
                    let count = ids.len();
                    println!(
                        "{round}\t{case}\t{policy}\t{fps}\t{FRAMES}\t{elapsed_us}\t{probes}\t{deferred}\t{count}\t{}\t{peak}\t{}",
                        FRAMES - count,
                        held.as_micros()
                    );
                }
            }
        }
        policies.reverse();
    }
}

// Run this driver against both video_retry.rs revisions. Keep the old policy
// out of the live recorder. --baseline selects only the expected results.
fn frame_drop_round6(mixed: bool) {
    let baseline = std::env::args().any(|arg| arg == "--baseline");
    const CLIP: usize = 120;
    let (frames, clips) = if mixed { (CLIP, 128) } else { (3072, 1) };
    let mut seed = 42u32;
    println!("case\tfps\tclip\tframes\telapsed_us\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    for (fps, busy, late, extra) in [(30, 24, 34, 10), (60, 12, 17, 5)] {
        for case in ["pair", "varying", "blocked_pair", "early", "fast", "switch_pair", "late_again", "mixed"] {
            if (case == "mixed") != mixed {
                continue;
            }
            for clip in 1..=clips {
                // Each pair shares a timer, followed by a directly writable frame.
                // A 12-frame cycle includes four pairs. Mixed clips use 40 pairs.
                let mut stalls = [0; CLIP];
                let mut lag = [0; CLIP];
                for i in (0..CLIP).step_by(3) {
                    stalls[i] = busy;
                    stalls[i + 1] = busy;
                    lag[i] = late;
                    match case {
                        "varying" => {
                            stalls[i + 1] -= 2;
                            lag[i] += (i / 3 % 2) as u64;
                        }
                        "blocked_pair" => stalls[i + 1] = 40,
                        "early" => lag[i] -= 2,
                        "fast" => stalls[i + 1] = 2,
                        "switch_pair" | "late_again" if i % 12 == 9 => {
                            stalls[i + 1] = 2;
                            // The extra lag affects either the original or the deferred callback.
                            let callback = if case == "late_again" { i + 1 } else { i };
                            lag[callback] += extra;
                        }
                        "mixed" => {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            if seed < u32::MAX / 3 {
                                stalls[i + 1] = 2;
                                lag[i] += extra;
                            }
                        }
                        _ => {}
                    }
                }
                let lag = lag.map(Duration::from_millis);
                let start = Instant::now();
                let (ids, probes, deferred, peak, held) = replay(Policy::Latest, fps, stalls, lag, frames);
                let elapsed_us = start.elapsed().as_micros();
                let count = ids.len();
                if mixed {
                    // The old slot wrote only direct frames and fast replacements.
                    let expected = (0..frames as u32).filter(|&id| matches!(stalls[id as usize], 0 | 2));
                    if baseline {
                        assert!(ids.iter().copied().eq(expected));
                    } else {
                        assert!(count >= expected.count(), "{fps} clip {clip}");
                        assert!((2..frames as u32).step_by(3).all(|id| ids.binary_search(&id).is_ok()));
                    }
                } else {
                    let expected = (0..frames as u32).filter(|&id| {
                        id % 3 == 2
                            || match case {
                                "pair" | "varying" => !baseline && id >= 10 && id % 3 == 1,
                                "early" => id >= 10 && id % 3 == 1,
                                "blocked_pair" => false,
                                "fast" => id % 3 == 1,
                                // The first successful trial saves 19, then its borrowed wait loses 22.
                                "switch_pair" if !baseline => id == 19 || (id % 12 == 10 && id != 22),
                                "switch_pair" => id % 12 == 10,
                                "late_again" => id % 12 == 10 && (baseline || id != 10),
                                _ => unreachable!(),
                            }
                    });
                    assert!(ids.iter().copied().eq(expected), "{case} {fps} {count}");
                    assert_eq!(probes, 1024 - u32::from(!baseline && matches!(case, "switch_pair" | "late_again")));
                    let deferrals = match case {
                        "early" => 1024,
                        "fast" => 0,
                        _ => u32::from(!baseline),
                    };
                    assert_eq!(deferred, deferrals, "{case} {fps}");
                }
                assert_eq!(peak, 1);
                println!(
                    "{case}\t{fps}\t{clip}\t{frames}\t{elapsed_us}\t{probes}\t{deferred}\t{count}\t{}\t{peak}\t{}",
                    frames - count,
                    held.as_micros()
                );
            }
        }
    }
}

// AS7 and AS8 keep the replay short and compare the historical direct-drop
// control with the current retry path. Each round reverses process order. The
// exact frame sequence is checked before the timed clips so host timing cannot
// hide a policy regression.
fn frame_drop_rounds(rounds: usize) {
    const CLIPS: usize = 128;
    const FRAMES: usize = 255;
    let reverse = rounds >= 9 && std::env::args().any(|arg| arg == "--reverse");
    println!(
        "round\tpolicy\tcase\tfps\tclips\tframes\telapsed_us\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us"
    );
    for round in 1..=rounds {
        let policies = if (round % 2 == 0) != reverse {
            [(Policy::Latest, "latest"), (Policy::Fixed, "fixed")]
        } else {
            [(Policy::Fixed, "fixed"), (Policy::Latest, "latest")]
        };
        for (fps, busy, late) in [(30, 24, 34), (60, 12, 17)] {
            for (case, stalls, lag) in [
                ("ready", [0, 0, 0], [0, 0, 0]),
                ("pair", [busy, busy, 0], [late, 0, 0]),
                ("fast", [busy, 2, 0], [late, 0, 0]),
                ("blocked_pair", [busy, 40, 0], [late, 0, 0]),
            ] {
                let lag = lag.map(Duration::from_millis);
                for (mode, policy) in policies {
                    let (ids, probes, deferred, peak, held) = replay(mode, fps, stalls, lag, FRAMES);
                    let expected = (0..FRAMES as u32).filter(|&id| {
                        case == "ready"
                            || id % 3 == 2
                            || (case == "fast" && id % 3 == 1)
                            || (mode == Policy::Latest && case == "pair" && id >= 10 && id % 3 == 1)
                    });
                    assert!(ids.iter().copied().eq(expected), "{case} {fps} {policy}");
                    let expected_probes = if case == "ready" { 0 } else { FRAMES.div_ceil(3) };
                    assert_eq!(probes as usize, expected_probes, "{case} {fps} {policy}");
                    let expected_deferred =
                        u32::from(mode == Policy::Latest && matches!(case, "pair" | "blocked_pair"));
                    assert_eq!(deferred, expected_deferred, "{case} {fps} {policy}");
                    let expected_peak = if case == "ready" {
                        0
                    } else if mode == Policy::Fixed {
                        2
                    } else {
                        1
                    };
                    assert_eq!(peak, expected_peak, "{case} {fps} {policy}");

                    let start = Instant::now();
                    let mut written = 0usize;
                    let mut timed_probes = 0u64;
                    let mut timed_deferred = 0u64;
                    let mut timed_peak = 0usize;
                    let mut held_us = 0u128;
                    for _ in 0..CLIPS {
                        let (ids, attempts, deferrals, retained, held) = replay(mode, fps, stalls, lag, FRAMES);
                        written += ids.len();
                        timed_probes += u64::from(attempts);
                        timed_deferred += u64::from(deferrals);
                        timed_peak = timed_peak.max(retained);
                        held_us += held.as_micros();
                    }
                    let elapsed_us = start.elapsed().as_micros();
                    assert_eq!(written, ids.len() * CLIPS);
                    assert_eq!(timed_probes, u64::from(probes) * CLIPS as u64);
                    assert_eq!(timed_deferred, u64::from(deferred) * CLIPS as u64);
                    assert_eq!(timed_peak, peak);
                    assert_eq!(held_us, held.as_micros() * CLIPS as u128);
                    let dropped = CLIPS * FRAMES - written;
                    println!(
                        "{round}\t{policy}\t{case}\t{fps}\t{CLIPS}\t{FRAMES}\t{elapsed_us}\t{timed_probes}\t{timed_deferred}\t{written}\t{dropped}\t{timed_peak}\t{held_us}"
                    );
                }
            }
        }
    }
}

// S, AH, AS and AV drive the actual slot with a virtual clock, including timers that
// arrive after a newer frame. A handle models one explicit retry retain.
struct Frame {
    id: u32,
    ready: Duration,
    _handle: Rc<()>,
}

#[derive(Clone, Copy, PartialEq)]
enum Policy {
    Fixed,
    Adaptive,
    Recovery,
    Intermittent,
    Shifted,
    Latest,
}

fn frames(encoding: bool) {
    use Policy::{Adaptive, Fixed, Recovery};
    let adaptive = (Adaptive, "adaptive", 1);
    let policies = if encoding { [adaptive, (Recovery, "recovery", 2)] } else { [(Fixed, "9d1c809", 0), adaptive] };
    println!("case\tpolicy\tfps\twidth\theight\tdepth\tpacked_bytes\tframes\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    // Busy ms and timer lateness in ms for each of four frames, then
    // expected writes (low bit first) for fixed, adaptive and recovery.
    let original = [
        ("ready", 60, (1920, 1080), [0; 4], [0; 4], [0b1111, 0b1111, 0b1111]),
        ("burst", 60, (2560, 1440), [2, 6, 12, 0], [0; 4], [0b1011, 0b1011, 0b1011]),
        ("sustained", 60, (3840, 2160), [12, 12, 12, 0], [0; 4], [0b1000, 0b1110, 0b1111]),
        ("sustained", 30, (3840, 2160), [24, 24, 24, 0], [0; 4], [0b1000, 0b1110, 0b1111]),
        ("blocked", 60, (5120, 2880), [40; 4], [0; 4], [0, 0, 0]),
        ("blocked", 30, (5120, 2880), [40; 4], [0; 4], [0, 0, 0]),
        ("coalesced", 60, (3840, 2160), [40; 4], [12; 4], [0, 0, 0]),
        ("late", 60, (3840, 2160), [15, 10, 10, 0], [5; 4], [0b1110, 0b1110, 0b1110]),
        ("jitter", 60, (3840, 2160), [12, 10, 10, 0], [0, 5, 0, 0], [0b1010, 0b1100, 0b1101]),
        ("tail", 60, (3840, 2160), [17, 0, 17, 12], [0; 4], [0b0010, 0b1010, 0b1010]),
    ];
    let extra = [
        ("gap", 60, (3840, 2160), [12, 12, 0, 0], [0; 4], [0b1100, 0b1110, 0b1110]),
        ("slower", 60, (3840, 2160), [19, 12, 12, 0], [0; 4], [0b1000, 0b1110, 0b1110]),
        ("uneven", 60, (3840, 2160), [19, 12, 0, 14], [0, 0, 0, 6], [0b1100, 0b1110, 0b1110]),
        ("adjusted", 60, (3840, 2160), [12, 10, 10, 0], [2, 0, 0, 0], [0b1000, 0b1110, 0b1111]),
    ];
    let extra = extra.into_iter().filter(|_| encoding);
    for (name, fps, size, stalls, lag, masks) in original.into_iter().chain(extra) {
        for (mode, policy, index) in policies {
            let (width, height) = size;
            let mask = masks[index];
            let depth = if mode == Fixed { 6 } else { capture_queue_depth(width, height) };
            let bytes = u64::from(width) * u64::from(height) * 4 * u64::from(depth);
            let lag = lag.map(Duration::from_millis);
            let (written, probes, deferred, peak, held) = replay(mode, fps, stalls, lag, FRAMES);
            let expected = (0..FRAMES as u32).filter(|&id| {
                // One startup cycle, then one learning cycle after a direct write.
                let bits = if mode == Recovery && id < 8 { masks[1] } else { mask };
                bits & (1 << (id % 4)) != 0
            });
            assert!(written.iter().copied().eq(expected), "{name} {fps} {policy}");
            let count = written.len();
            let lost = FRAMES - count;
            let micros = held.as_micros();
            println!("{name}\t{policy}\t{fps}\t{width}\t{height}\t{depth}\t{bytes}\t{FRAMES}\t{probes}\t{deferred}\t{count}\t{lost}\t{peak}\t{micros}");
        }
    }
}

// AS: compare against 1e7b988. Each bit is a written frame, earliest at
// the low end. Include the last timer, even when it fires after capture.
fn drops() {
    println!("case\tpolicy\tfps\tframes\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    // Name, fps, busy ms, late ms, old mask, new first and subsequent masks.
    let cases = [
        ("ready", 60, [0; 8], [0; 8], 0xff, 0xff, 0xff),
        ("alternating", 60, [0, 12, 0, 12, 0, 12, 0, 12], [0; 8], 0x55, 0xf5, 0xff),
        ("alternating", 30, [0, 24, 0, 24, 0, 24, 0, 24], [0; 8], 0x55, 0xf5, 0xff),
        ("adjusted", 60, [0, 10, 0, 11, 0, 10, 0, 11], [0, 0, 0, 2, 0, 0, 0, 2], 0x55, 0xf5, 0xff),
        ("gap", 60, [0, 12, 0, 0, 0, 12, 0, 0], [0; 8], 0xdd, 0xdd, 0xdd),
        ("fast", 60, [0, 2, 0, 12, 0, 2, 0, 12], [0, 5, 0, 0, 0, 5, 0, 0], 0x77, 0x77, 0x77),
        ("overrun", 60, [0, 12, 0, 12, 0, 2, 0, 0], [0, 0, 0, 0, 0, 5, 0, 0], 0xf5, 0xd5, 0xf5),
        ("unreachable", 30, [0, 40, 0, 40, 0, 40, 0, 40], [0; 8], 0x55, 0x55, 0x55),
        ("blocked", 60, [40; 8], [0; 8], 0, 0, 0),
    ];
    for (name, fps, stalls, lag, old, first, next) in cases {
        // The overrun trial recurs every eight cycles after a one-second
        // cooldown and two fresh misses. Other cases only warm up once.
        let cycle = if name == "overrun" { 64 } else { FRAMES as u32 };
        for (mode, label) in [(Policy::Recovery, "1e7b988"), (Policy::Intermittent, "intermittent")] {
            let (written, probes, deferred, peak, held) =
                replay(mode, fps, stalls, lag.map(Duration::from_millis), FRAMES);
            let expected = (0..FRAMES as u32).filter(|&id| {
                let mask = if mode == Policy::Recovery {
                    old
                } else if id % cycle < 8 {
                    first
                } else {
                    next
                };
                mask & (1 << (id % 8)) != 0
            });
            assert!(written.iter().copied().eq(expected), "{name} {fps} {label}");
            let count = written.len();
            let lost = FRAMES - count;
            let micros = held.as_micros();
            println!("{name}\t{label}\t{fps}\t{FRAMES}\t{probes}\t{deferred}\t{count}\t{lost}\t{peak}\t{micros}");
        }
    }
}

// AV replays consecutive stalls. Validate every written id, including a final
// pending frame when no later callback arrives.
fn encoding_pressure() {
    const LEN: usize = 128;
    println!("case\tpolicy\tfps\tframes\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    for (fps, busy) in [(30, 24), (60, 12)] {
        pressure_pair("ready", fps, [0], [0], LEN, |_, _| true);
        pressure_pair("steady", fps, [busy], [0], LEN, |id, _| id > 0);
        pressure_pair("blocked", fps, [40], [0], LEN, |_, _| false);
        for (case, lag) in [("alternating", 0), ("adjusted", 2)] {
            pressure_pair(case, fps, [busy, 40], [lag; 2], LEN, |id, shifted| shifted && id >= 10 && id % 2 == 0);
        }
        pressure_pair("reverse", fps, [40, busy], [0; 2], LEN, |id, shifted| {
            id == 1 || (shifted && id >= 11 && id % 2 == 1)
        });
        // A failed trial must not displace the regular long wait that
        // rescues the last frame when the screen becomes static.
        let mut tail = [40; 12];
        tail[11] = busy;
        pressure_pair("tail", fps, tail, [0; 12], tail.len(), |id, _| id == 11);

        // Unexpected dispatch lag can let a direct write overtake a trial
        // even though the old short timer would have written both frames.
        let mut stalls = [40; 12];
        stalls[10] = 2;
        stalls[11] = 0;
        let mut lag = [0; 12];
        lag[10] = if fps == 30 { 12 } else { 5 };
        pressure_pair("late_trial", fps, stalls, lag, stalls.len(), |id, shifted| id == 11 || (id == 10 && !shifted));
    }
    pressure_pair("coalesced", 60, [40], [12], LEN, |_, _| false);
    pressure_pair("overrun", 60, [0, 12, 0, 12, 0, 2, 0, 0], [0, 0, 0, 0, 0, 5, 0, 0], LEN, |id, _| {
        let mask = if id % 64 < 8 { 0xd5 } else { 0xf5 };
        mask & (1 << (id % 8)) != 0
    });
}

// Keep the two-frame replays for AW3/4. AW5 also exercises the current
// replacement policy with dispatch lag and a four-frame recovery pattern.
fn encoding_rounds(rounds: u8) {
    let mut cases = [
        ("steady", [12, 12], [0, 0]),
        ("alternating", [12, 40], [0, 0]),
        ("jitter", [12, 10], [0, 5]),
        ("blocked", [40, 40], [0, 0]),
    ];
    let cases = if rounds == 3 { &mut cases[..3] } else { &mut cases[..] };
    let mut extra = [
        ("blocked_lag", [40; 4], [1, 2, 1, 2]),
        ("overdue", [12, 12, 12, 0], [17, 0, 0, 0]),
        ("direct", [0; 4], [0; 4]),
        // Three writable frames after a miss, or before the delayed callback drains.
        ("resume", [12, 0, 0, 0], [0; 4]),
        ("drain", [12, 0, 0, 0], [45, 0, 0, 0]),
        // At 60 fps, 4 ms of lag leaves an 8.5 ms wait, 5 ms leaves just the short wait.
        ("cutoff", [40; 4], [4, 4, 5, 5]),
        // Three replacements before the first callback, then one deferral per group.
        ("burst", [40; 4], [45, 0, 0, 0]),
        // Two isolated short misses prime a compensated wait across direct writes.
        ("recovery", [0, 10, 0, 10], [0, 1, 0, 1]),
        // Normal long backoff consumes the short-miss hint without a direct write.
        ("unclaimed", [0, 12, 40, 0], [0; 4]),
        // A direct write clears two replacements before the callback drains.
        ("cancel", [40, 40, 40, 0], [48, 0, 0, 0]),
    ];
    let extra = match rounds {
        12.. => &mut extra[..],
        10..=11 => &mut extra[..8],
        9 => &mut extra[..5],
        _ => &mut extra[..2],
    };
    let mut pairs = [("pair", [12, 12, 0], [17, 0, 0]), ("blocked_pair", [12, 40, 0], [17, 0, 0])];
    let mut transitions = [
        // Two isolated misses earn a longer wait, then direct writes cancel it.
        ("reset", [0, 12, 0, 12, 0, 0], [0; 6]),
        // The direct write at index 4 releases frame 3. Frame 5 reuses its
        // delayed callback and defers once to complete the short wait.
        ("reuse", [0, 40, 0, 40, 0, 40], [0, 0, 0, 26, 0, 0]),
        // Five replacements before the callback. The final two frames
        // share a late callback that fires after capture stops.
        ("coalesce", [100; 6], [78, 0, 0, 0, 0, 0]),
    ];
    let transitions = if rounds >= 12 { &mut transitions[..] } else { &mut transitions[..2] };
    let mut policies = if rounds >= 5 {
        [(Policy::Shifted, "shifted"), (Policy::Latest, "latest")]
    } else {
        [(Policy::Intermittent, "4c52b1d"), (Policy::Shifted, "shifted")]
    };
    let reverse = rounds >= 4 && std::env::args().any(|arg| arg == "--reverse");
    if reverse {
        cases.reverse();
        extra.reverse();
        pairs.reverse();
        transitions.reverse();
        policies.reverse();
    }
    println!("round\tcase\tpolicy\tfps\tclips\tframes\telapsed_us\twritten\tprobes\theld_us");
    if rounds >= 11 && reverse {
        encoding_cases(rounds, transitions, policies);
    }
    if rounds >= 6 && reverse {
        encoding_cases(rounds, &pairs, policies);
    }
    if rounds >= 5 && reverse {
        encoding_cases(rounds, extra, policies);
    }
    encoding_cases(rounds, cases, policies);
    if rounds >= 5 && !reverse {
        encoding_cases(rounds, extra, policies);
    }
    if rounds >= 6 && !reverse {
        encoding_cases(rounds, &pairs, policies);
    }
    if rounds >= 11 && !reverse {
        encoding_cases(rounds, transitions, policies);
    }
}

fn encoding_cases<const N: usize>(rounds: u8, cases: &[(&str, [u64; N], [u64; N])], policies: [(Policy, &str); 2]) {
    let clips: usize = if rounds == 6 {
        512
    } else if rounds >= 7 {
        128
    } else {
        1_024
    };
    const FRAMES: usize = 128;
    for &(case, stalls, lag) in cases {
        let lag = lag.map(Duration::from_millis);
        // Check the exact sequence outside the timed loop, including the
        // last timer after capture stops.
        for (mode, policy) in policies {
            let (ids, probes, deferred, peak, _) = replay(mode, 60, stalls, lag, FRAMES);
            let expected = (0..FRAMES as u32).filter(|&id| match case {
                "direct" => true,
                "resume" | "drain" => id % 4 != 0,
                "recovery" => id % 2 == 0 || id >= 5,
                "reset" => !matches!(id % 6, 1 | 3),
                "reuse" => id % 2 == 0,
                "unclaimed" => matches!(id % 4, 0 | 3),
                "cancel" => id % 4 == 3,
                "steady" => id > 0,
                "alternating" => mode != Policy::Intermittent && id >= 10 && id % 2 == 0,
                "jitter" => (id > 0 && id % 2 == 0) || id == FRAMES as u32 - 1,
                "blocked" | "blocked_lag" | "cutoff" | "burst" | "coalesce" => false,
                "overdue" => id % 4 == 3 || (mode == Policy::Latest && id >= 10 && id % 4 != 0),
                "pair" => id % 3 == 2 || (mode == Policy::Latest && id >= 10 && id % 3 == 1),
                "blocked_pair" => id % 3 == 2,
                _ => unreachable!(),
            });
            assert!(ids.iter().copied().eq(expected), "{case} {policy}");
            let counts = match case {
                "direct" | "drain" | "cancel" => (0, 0),
                "resume" => (32, 0),
                "burst" => (32, 32),
                "recovery" | "unclaimed" => (64, 0),
                "coalesce" => (22, 21),
                "reset" => (43, 0),
                "reuse" => (43, 21),
                "jitter" => (65, 63),
                "overdue" => (64, 0),
                // The final two frames share a timer that fires after capture stops.
                "pair" | "blocked_pair" => (43, u32::from(mode == Policy::Latest)),
                _ => (FRAMES as u32, 0),
            };
            assert_eq!((probes, deferred), counts, "{case} {policy}");
            assert_eq!(peak, usize::from(case != "direct"), "{case} {policy}");
        }
        for round in 1..=rounds {
            for (mode, policy) in policies {
                let start = Instant::now();
                let mut written = 0usize;
                let mut probes = 0u64;
                let mut held_us = 0u128;
                for _ in 0..clips {
                    let (ids, attempts, _, _, held) = replay(mode, 60, stalls, lag, FRAMES);
                    written += ids.len();
                    probes += u64::from(attempts);
                    held_us += held.as_micros();
                }
                let elapsed_us = start.elapsed().as_micros();
                std::hint::black_box((written, probes, held_us, elapsed_us));
                println!(
                    "{round}\t{case}\t{policy}\t60\t{clips}\t{FRAMES}\t{elapsed_us}\t{written}\t{probes}\t{held_us}"
                );
            }
        }
    }
}

fn pressure_pair<const N: usize>(
    case: &str,
    fps: u32,
    stalls: [u64; N],
    lag: [u64; N],
    frames: usize,
    expected: impl Fn(u32, bool) -> bool,
) {
    for (mode, policy) in [(Policy::Intermittent, "4c52b1d"), (Policy::Shifted, "shifted")] {
        let (written, probes, deferred, peak, held) = replay(mode, fps, stalls, lag.map(Duration::from_millis), frames);
        let ids = (0..frames as u32).filter(|&id| expected(id, mode == Policy::Shifted));
        assert!(written.iter().copied().eq(ids), "{case} {fps} {policy}");
        let count = written.len();
        let lost = frames - count;
        let micros = held.as_micros();
        println!("{case}\t{policy}\t{fps}\t{frames}\t{probes}\t{deferred}\t{count}\t{lost}\t{peak}\t{micros}");
    }
}

// Synthetic variable stalls and dispatch jitter. Replay each clip twice
// from a cold start, and count regressions as well as total throughput.
fn mixed(policies: [Policy; 2]) {
    clips(policies, false);
}

fn clips(policies: [Policy; 2], dense: bool) {
    const LEN: usize = 128;
    let spikes = policies.contains(&Policy::Latest);
    let clips = if spikes { 256 } else { 4096 };
    let mut seed = 42u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        if dense || spikes {
            // Scale the full word. Using the low bits with eight levels
            // would repeat a handful of clips across the entire run.
            ((u64::from(seed) * n as u64) >> 32) as usize
        } else {
            (seed >> 8) as usize % n
        }
    };
    println!("fps\tclips\tframes_per_clip\tbetter\tequal\tworse\twritten_before\twritten_after\tprobes_before\tprobes_after\theld_us_before\theld_us_after");
    for (fps, levels) in [(30, [0, 0, 0, 0, 2, 6, 15, 24, 24, 30, 40]), (60, [0, 0, 0, 0, 2, 6, 10, 12, 12, 16, 20])] {
        let levels: &[u64] = match (dense, fps) {
            (false, _) => &levels,
            (true, 30) => &[15, 24, 30, 40, 40, 40, 40, 40],
            (true, _) => &[10, 12, 16, 20, 20, 20, 20, 20],
        };
        let (mut better, mut worse) = (0, 0);
        let (mut writes, mut probes, mut held) = ([0; 2], [0; 2], [0; 2]);
        for _ in 0..clips {
            let stalls: [_; LEN] = std::array::from_fn(|_| levels[next(levels.len())]);
            let lag = std::array::from_fn(|_| {
                let ms = if spikes && next(4) == 0 { next(41) as u64 } else { [0, 0, 0, 0, 1, 2, 5, 12][next(8)] };
                Duration::from_millis(ms)
            });
            let mut counts = [0; 2];
            for (i, mode) in policies.into_iter().enumerate() {
                let (ids, attempts, _, _, duration) = replay(mode, fps, stalls, lag, LEN);
                counts[i] = ids.len();
                writes[i] += ids.len();
                probes[i] += attempts;
                held[i] += duration.as_micros();
            }
            better += usize::from(counts[1] > counts[0]);
            worse += usize::from(counts[1] < counts[0]);
        }
        let equal = clips - better - worse;
        let [old, new] = writes;
        let [p0, p1] = probes;
        let [h0, h1] = held;
        println!("{fps}\t{clips}\t{LEN}\t{better}\t{equal}\t{worse}\t{old}\t{new}\t{p0}\t{p1}\t{h0}\t{h1}");
    }
}

fn replay<const N: usize>(
    mode: Policy,
    fps: u32,
    stalls: [u64; N],
    lag: [Duration; N],
    frames: usize,
) -> (Vec<u32>, u32, u32, usize, Duration) {
    let adaptive = mode != Policy::Fixed;
    let period = Duration::from_secs(1) / fps;
    let start = Instant::now();
    let mut deferred = 0;
    let mut fixed: Option<Frame> = None;
    let mut slot = VideoRetry::new(fps);
    let mut due = None;
    let mut written = Vec::new();
    let marker = Rc::new(());
    let (mut probes, mut peak, mut held) = (0, 0, Duration::ZERO);

    for id in 0..=frames as u32 {
        let now = period * id;
        // Drain the last timer even if the screen becomes static.
        while let Some((at, lateness)) = due.filter(|&(at, _)| at <= now || id == frames as u32) {
            due = None;
            let (frame, replacement_due) = if adaptive {
                match slot.poll_retry(start + at) {
                    Retry::Empty => continue,
                    Retry::Defer(remaining) => {
                        let extra = lag[(id - 1) as usize % N];
                        due = Some((at + remaining + extra, extra));
                        deferred += 1;
                        continue;
                    }
                    Retry::Probe { sample, replacement_due } => (sample, replacement_due),
                }
            } else {
                let Some(frame) = fixed.take() else { continue };
                (frame, None)
            };
            probes += 1;
            held += at - period * frame.id;
            if at >= frame.ready {
                written.push(frame.id);
                // 980ed80 only fed back busy probes.
                if matches!(mode, Policy::Recovery | Policy::Intermittent | Policy::Shifted | Policy::Latest) {
                    slot.on_retry_written(start + at);
                }
            } else if matches!(mode, Policy::Shifted | Policy::Latest) {
                // d8acb38 charged every replacement for the original timer's lag.
                let latest = if mode == Policy::Latest { replacement_due } else { None };
                slot.on_retry_busy(start + at, start + (at - lateness), latest);
            } else if mode == Policy::Intermittent {
                // 4c52b1d had isolated-miss feedback but no phase shift.
                slot.backoff_after_miss(start + at, start + (at - lateness), None);
            } else if adaptive {
                // S and AH applied backoff without tracking isolated misses.
                slot.backoff(lateness);
            }
        }
        if id == frames as u32 {
            break;
        }
        // Each complete callback supersedes a pending frame from the last tick.
        if Rc::strong_count(&marker) > 1 {
            held += period;
        }
        let stall = Duration::from_millis(stalls[id as usize % N]);
        let busy = !stall.is_zero();
        if !busy {
            written.push(id);
        }
        let retain = || {
            let frame = Frame { id, ready: now + stall, _handle: marker.clone() };
            peak = peak.max(Rc::strong_count(&marker) - 1);
            frame
        };
        let delay = if adaptive {
            slot.on_frame(busy, || start + now, retain)
        } else {
            // 9d1c809 assigns before releasing the old handle.
            fixed = busy.then(retain);
            (busy && due.is_none()).then_some(Duration::from_millis(8))
        };
        if let Some(delay) = delay {
            let lateness = lag[id as usize % N];
            assert!(due.replace((now + delay + lateness, lateness)).is_none());
        }
    }
    assert!(written.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(Rc::strong_count(&marker), 1);
    assert!(peak <= if adaptive { 1 } else { 2 });
    (written, probes, deferred, peak, held)
}
