//! Deterministic writer-readiness replay. Counts only, no native timing.
//! cargo bench --locked -j 1 -p lumora-capture --bench recording_backpressure
//! Add `-- --frames` to compare the fixed and adaptive policies (S).

#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use std::rc::Rc;
use std::time::{Duration, Instant};
use video_retry::{capture_queue_depth, VideoRetry, VIDEO_RETRY_DELAY};

const FRAMES: usize = 4_096;

fn main() {
    if std::env::args().any(|arg| arg == "--frames") {
        return frames();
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

// S: drive the actual slot with a virtual clock, including timers that
// arrive after a newer frame. A handle models one explicit retry retain.
struct Frame {
    id: u32,
    ready: Duration,
    _handle: Rc<()>,
}

fn frames() {
    println!("case\tpolicy\tfps\twidth\theight\tdepth\tpacked_bytes\tframes\tprobes\tdeferred\twritten\tdropped\tpeak_retains\theld_us");
    // Busy ms and timer lateness in ms for each of four frames, then
    // expected writes (bit zero = first frame) for fixed and adaptive.
    for (name, fps, size, stalls, lag, masks) in [
        ("ready", 60, (1920, 1080), [0; 4], [0; 4], [0b1111, 0b1111]),
        ("burst", 60, (2560, 1440), [2, 6, 12, 0], [0; 4], [0b1011, 0b1011]),
        ("sustained", 60, (3840, 2160), [12, 12, 12, 0], [0; 4], [0b1000, 0b1110]),
        ("sustained", 30, (3840, 2160), [24, 24, 24, 0], [0; 4], [0b1000, 0b1110]),
        ("blocked", 60, (5120, 2880), [40; 4], [0; 4], [0, 0]),
        ("blocked", 30, (5120, 2880), [40; 4], [0; 4], [0, 0]),
        ("coalesced", 60, (3840, 2160), [40; 4], [12; 4], [0, 0]),
        ("late", 60, (3840, 2160), [15, 10, 10, 0], [5; 4], [0b1110, 0b1110]),
        ("jitter", 60, (3840, 2160), [12, 10, 10, 0], [0, 5, 0, 0], [0b1010, 0b1100]),
        ("tail", 60, (3840, 2160), [17, 0, 17, 12], [0; 4], [0b0010, 0b1010]),
    ] {
        for adaptive in [false, true] {
            let (width, height) = size;
            let policy = if adaptive { "adaptive" } else { "9d1c809" };
            let depth = if adaptive { capture_queue_depth(width, height) } else { 6 };
            let bytes = u64::from(width) * u64::from(height) * 4 * u64::from(depth);
            let lag = lag.map(Duration::from_millis);
            let (written, probes, deferred, peak, held) = replay(adaptive, fps, stalls, lag);
            let mask = masks[usize::from(adaptive)];
            let expected = (0..FRAMES as u32).filter(|id| mask & (1 << (id % 4)) != 0);
            assert!(written.iter().copied().eq(expected), "{name} {fps} {policy}");
            let count = written.len();
            let lost = FRAMES - count;
            let micros = held.as_micros();
            println!("{name}\t{policy}\t{fps}\t{width}\t{height}\t{depth}\t{bytes}\t{FRAMES}\t{probes}\t{deferred}\t{count}\t{lost}\t{peak}\t{micros}");
        }
    }
}

fn replay(adaptive: bool, fps: u32, stalls: [u64; 4], lag: [Duration; 4]) -> (Vec<u32>, u32, u32, usize, Duration) {
    let period = Duration::from_secs(1) / fps;
    let start = Instant::now();
    let mut deferred = 0;
    let mut fixed: Option<Frame> = None;
    let mut slot = VideoRetry::new(fps);
    let mut due = None;
    let mut written = Vec::new();
    let marker = Rc::new(());
    let (mut probes, mut peak, mut held) = (0, 0, Duration::ZERO);

    for id in 0..=FRAMES as u32 {
        let now = period * id;
        // Drain the last timer even if the screen becomes static.
        while let Some((at, lateness)) = due.filter(|&(at, _)| at <= now || id == FRAMES as u32) {
            due = None;
            if adaptive {
                if let Some(remaining) = slot.defer_replacement(start + at) {
                    let extra = lag[(id - 1) as usize % 4];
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
                } else if adaptive {
                    slot.on_retry_busy(lateness);
                }
            }
        }
        if id == FRAMES as u32 {
            break;
        }
        // Each complete callback supersedes a pending frame from the last tick.
        if Rc::strong_count(&marker) > 1 {
            held += period;
        }
        let stall = Duration::from_millis(stalls[id as usize % 4]);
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
            let lateness = lag[id as usize % 4];
            assert!(due.replace((now + delay + lateness, lateness)).is_none());
        }
    }
    assert_eq!(Rc::strong_count(&marker), 1);
    assert!(peak <= if adaptive { 1 } else { 2 });
    (written, probes, deferred, peak, held)
}
