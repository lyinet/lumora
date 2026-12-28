//! Deterministic writer-readiness replay. Counts only, no native timing.
//! cargo bench --locked -j 1 -p lumora-capture --bench recording_backpressure
//! Add `-- --frames` to compare the fixed and adaptive policies (S).
//! Add `-- --encoding` to compare adaptive retries with recovery feedback (AH).
//! Use `-- --encoding-mixed` for short non-periodic clips (AH).
//! Add `-- --frames-2` or `-- --frames-2-mixed` for intermittent stalls (AS).

#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use std::rc::Rc;
use std::time::{Duration, Instant};
use video_retry::{capture_queue_depth, VideoRetry, VIDEO_RETRY_DELAY};

const FRAMES: usize = 4_096;

fn main() {
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--frames" => return frames(false),
            "--encoding" => return frames(true),
            "--encoding-mixed" => return mixed([Policy::Adaptive, Policy::Recovery]),
            "--frames-2" => return drops(),
            "--frames-2-mixed" => return mixed([Policy::Recovery, Policy::Intermittent]),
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

// S, AH and AS drive the actual slot with a virtual clock, including timers that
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

// Synthetic variable stalls and dispatch jitter. Replay each clip twice
// from a cold start, and count regressions as well as total throughput.
fn mixed(policies: [Policy; 2]) {
    const LEN: usize = 128;
    const CLIPS: usize = 4096;
    let mut seed = 42u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize % n
    };
    println!("fps\tclips\tframes_per_clip\tbetter\tequal\tworse\twritten_before\twritten_after\tprobes_before\tprobes_after\theld_us_before\theld_us_after");
    for (fps, levels) in [(30, [0, 0, 0, 0, 2, 6, 15, 24, 24, 30, 40]), (60, [0, 0, 0, 0, 2, 6, 10, 12, 12, 16, 20])] {
        let (mut better, mut worse) = (0, 0);
        let (mut writes, mut probes, mut held) = ([0; 2], [0; 2], [0; 2]);
        for _ in 0..CLIPS {
            let stalls: [_; LEN] = std::array::from_fn(|_| levels[next(levels.len())]);
            let lag = std::array::from_fn(|_| Duration::from_millis([0, 0, 0, 0, 1, 2, 5, 12][next(8)]));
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
        let equal = CLIPS - better - worse;
        let [old, new] = writes;
        let [p0, p1] = probes;
        let [h0, h1] = held;
        println!("{fps}\t{CLIPS}\t{LEN}\t{better}\t{equal}\t{worse}\t{old}\t{new}\t{p0}\t{p1}\t{h0}\t{h1}");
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
            if adaptive {
                if let Some(remaining) = slot.defer_replacement(start + at) {
                    let extra = lag[(id - 1) as usize % N];
                    due = Some((at + remaining + extra, extra));
                    deferred += 1;
                    continue;
                }
            }
            if let Some(frame) = if adaptive { slot.take() } else { fixed.take() } {
                probes += 1;
                held += at - period * frame.id;
                if at >= frame.ready {
                    written.push(frame.id);
                    // 980ed80 only fed back busy probes.
                    if matches!(mode, Policy::Recovery | Policy::Intermittent) {
                        slot.on_retry_written(start + at);
                    }
                } else if mode == Policy::Intermittent {
                    slot.on_retry_busy(start + at, start + (at - lateness));
                } else if adaptive {
                    // S and AH applied backoff without tracking isolated misses.
                    slot.backoff(lateness);
                }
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
