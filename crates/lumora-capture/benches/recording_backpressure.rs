//! Deterministic writer-readiness replay. Counts only, no native timing.
//! cargo bench --locked -j 1 -p lumora-capture --bench recording_backpressure

#[path = "../src/recorder/video_retry.rs"]
mod video_retry;

use video_retry::{VideoRetry, VIDEO_RETRY_DELAY};

const FRAMES: usize = 4_096;

fn main() {
    println!("case\tpolicy\tframes\tprobes\trecovered\twritten\tdropped\tpeak_pending");
    // Replay a four-frame pattern at 60 fps. Each entry is the number
    // of milliseconds until the input is ready, relative to frame arrival.
    // The b350cc7 callback returns immediately on a busy input.
    let period = std::time::Duration::from_secs(1) / 60;
    assert!(VIDEO_RETRY_DELAY < period);
    for (name, stalls, direct, rescued) in [
        ("ready", [0, 0, 0, 0], 4096, 0),
        ("burst", [2, 6, 12, 0], 1024, 2048),
        ("sustained", [12, 12, 12, 0], 1024, 0),
        ("blocked", [17, 17, 17, 17], 0, 0),
    ] {
        for retry in [false, true] {
            let mut slot = VideoRetry::new();
            let mut written = Vec::new();
            let mut probes = 0;
            let mut recovered = 0;
            for id in 0..FRAMES {
                let stall = std::time::Duration::from_millis(stalls[id % 4]);
                let busy = !stall.is_zero();
                if !busy {
                    written.push(id);
                }
                if retry && slot.on_frame(busy, || id) {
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
