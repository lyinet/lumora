//! Short scrolling-capture peak-memory benchmark.
//!
//! `cargo bench --locked -j 1 -p lumora-capture --bench scroll_memory`
//! reports live Rust allocation bytes above the prepared fixture. It keeps
//! the frame stream one frame at a time and checks the final pixels, so the
//! result covers stitcher working memory and final export assembly.
//! Add `-- --stitch` for timed runs with sticky bands and hints. Columns
//! are case, sample count, P50/P95 peak bytes, P50/P95 stitch nanoseconds.
//! `-- --stitch-6` also times upward scrolling with a fixed left sidebar.
//! `-- --stitch-10` adds 1920 and 1919 px frames (uniform and uneven cells).
//! `-- --stitch-11` also covers 2303, 2560 and 2559 px frames.
//! `-- --stitch-12` runs a short set with and without a fixed divider.
//! It prints one row per case with peak bytes and five raw times in ns.
//! `-- --stitch-13` adds short steps in both directions with a changing overlap.
//! `-- --stitch-15` adds an eight-cell change to exercise the tolerant retry.
//! `-- --memory-2` also covers short captures, small steps and reversals.
//! `-- --memory-3` repeats the short peak-memory set after the first-growth
//! reservation change.
//! `-- --memory-4` keeps those cases for the two-part export comparison.
//! `-- --memory-5` adds fine steps and a variable-step reversal, using
//! five measured samples per case.
//! `-- --memory-6` also covers large jumps in both directions and
//! crossing the starting point after a large jump.
//! `-- --memory-7` adds near-limit jumps and long reversals that
//! grow either buffer during export.
//! `-- --memory-8` adds sustained fine steps and captures that slow
//! from large jumps to short strips at either end.
//! `-- --memory-9` adds seven- and ten-frame runs in both directions
//! and two captures with the same steps in opposite size order.
//! `-- --memory-10` also covers short fine steps and slower finishes
//! after large jumps, longer scrolls and a reversal.
//! `-- --memory-11` adds neighbouring fine-step lengths, sustained
//! scrolling and deceleration at both ends.
//! `-- --memory-12` runs eight short reversal cases, including large
//! final jumps that force the export to grow either bitmap in chunks.
//! `-- --memory-13` compares short and sustained fine steps after large jumps.
//! `-- --memory-14` adds more stops within a reservation and a step change.
//! `-- --memory-15` repeats the eight export cases from pass 12 and
//! compares the same long reversals at widths of 641 and 640 pixels.
//! Add `--reverse` to repeat these cases in the opposite order.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use lumora_core::scroll_capture::{Frame, Push, ScrollHint, ScrollStitcher, CELLS, MAX_HEIGHT};

struct TrackingAllocator;

static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

fn add_live(bytes: usize) {
    let live = LIVE_BYTES.fetch_add(bytes, Ordering::SeqCst).saturating_add(bytes);
    let mut peak = PEAK_BYTES.load(Ordering::SeqCst);
    while live > peak {
        match PEAK_BYTES.compare_exchange(peak, live, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => break,
            Err(next) => peak = next,
        }
    }
}

unsafe fn subtract_live(bytes: usize) {
    LIVE_BYTES.fetch_sub(bytes, Ordering::SeqCst);
}

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            add_live(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            add_live(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        subtract_live(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let next = unsafe { System.realloc(ptr, layout, new_size) };
        if !next.is_null() {
            if new_size >= layout.size() {
                add_live(new_size - layout.size());
            } else {
                subtract_live(layout.size() - new_size);
            }
        }
        next
    }
}

#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

const DEFAULT_SAMPLES: usize = 9;

fn page(width: usize, height: usize, sidebar: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(height * width * 4);
    for y in 0..height {
        for x in 0..width {
            let row = if x < sidebar { 0 } else { y };
            let v = ((row * 31 + x / 8 * 7 + (row * x) % 13) % 251) as u8;
            data.extend_from_slice(&[v, v / 2, v.saturating_add(32), 255]);
        }
    }
    data
}

fn begin_peak() -> usize {
    let live = LIVE_BYTES.load(Ordering::SeqCst);
    PEAK_BYTES.store(live, Ordering::SeqCst);
    live
}

fn end_peak(base: usize) -> usize {
    PEAK_BYTES.load(Ordering::SeqCst).saturating_sub(base)
}

#[derive(Clone, Copy)]
struct Case {
    width: usize,
    height: usize,
    header: usize,
    footer: usize,
    sidebar: usize,
    step: usize,
    positions: &'static [usize],
}

impl Case {
    fn frame(&self, page: &[u8], y: usize) -> Frame {
        let row = self.width * 4;
        let mut data = Vec::with_capacity(row * self.height);
        data.extend_from_slice(&page[..self.header * row]);
        data.extend_from_slice(&page[(y + self.header) * row..(y + self.height - self.footer) * row]);
        data.extend_from_slice(&page[page.len() - self.footer * row..]);
        Frame::new(self.width, self.height, 4, data).unwrap()
    }

    fn sample(&self, page: &[u8], hinted: bool) -> (usize, u128) {
        let fixed = (self.sidebar != 0).then_some(self.sidebar * CELLS / self.width);
        self.sample_checked(page, hinted, fixed, 0)
    }

    fn sample_checked(&self, page: &[u8], hinted: bool, fixed: Option<usize>, mark_cells: usize) -> (usize, u128) {
        let base = begin_peak();
        let mut ns = 0;
        let mut stitcher = ScrollStitcher::new(MAX_HEIGHT);
        let mut low = self.positions[0];
        let mut high = low;
        for (i, &pos) in self.positions.iter().enumerate() {
            let hint = (hinted && i > 1).then(|| ScrollHint {
                dy: (pos as f64 - self.positions[i - 1] as f64) * self.step as f64,
                precise: true,
            });
            let expected = if i == 0 {
                Push::Started
            } else if pos < low {
                let rows = (low - pos) * self.step;
                low = pos;
                Push::Prepended(rows)
            } else if pos > high {
                let rows = (pos - high) * self.step;
                high = pos;
                Push::Appended(rows)
            } else {
                Push::Moved
            };
            // The live peak includes one input frame. Only charge the
            // stitcher for pushing it and assembling the final image.
            let mut frame = self.frame(page, pos * self.step);
            if mark_cells != 0 && i > 0 {
                // White cells at mid-height change the overlap but never
                // the appended rows. The synthetic page has no white cells.
                let mid = self.height / 2 * self.width;
                let cell = |x| (mid + self.width * x / CELLS) * 4;
                frame.data[cell(10)..cell(10 + mark_cells)].fill(255);
            }
            let start = Instant::now();
            let push = stitcher.push_hinted(frame, hint);
            ns += start.elapsed().as_nanos();
            assert_eq!(push, expected);
            if let Some(count) = fixed.filter(|_| i > 0) {
                let info = stitcher.last_match().unwrap();
                assert_eq!(info.fixed_cells, count);
                if mark_cells != 0 {
                    assert!(info.mismatch.unwrap() > 0.0);
                }
            }
        }
        let start = Instant::now();
        let output = black_box(stitcher.into_image_checked().unwrap());
        ns += start.elapsed().as_nanos();
        let peak = end_peak(base);
        assert_eq!((output.0, output.1), (self.width, self.height + (high - low) * self.step));
        assert!(output.2 == page, "stitched pixels differ from the page");
        drop(output);
        assert_eq!(LIVE_BYTES.load(Ordering::SeqCst), base, "live bytes after export");
        (peak, ns)
    }

    fn report<const SAMPLES: usize>(&self, name: &str, timed: bool) {
        let page = page(self.width, self.height + self.positions.iter().max().unwrap() * self.step, self.sidebar);
        if timed {
            self.sample(&page, true);
        }
        let mut peaks = [0; SAMPLES];
        let mut times = [0; SAMPLES];
        for i in 0..SAMPLES {
            (peaks[i], times[i]) = self.sample(&page, timed);
        }
        peaks.sort_unstable();
        times.sort_unstable();
        let tail = (SAMPLES * 95).div_ceil(100) - 1;
        let (peak, peak95) = (peaks[SAMPLES / 2], peaks[tail]);
        if timed {
            println!("{name}\t{SAMPLES}\t{peak}\t{peak95}\t{}\t{}", times[SAMPLES / 2], times[tail]);
        } else {
            println!("scroll_peak_{name}_bytes\t{SAMPLES}\t{peak}\t{peak95}");
        }
    }
}

fn report_cases<const SAMPLES: usize>(cases: impl DoubleEndedIterator<Item = (&'static str, Case)>) {
    let report = |(name, case): (_, Case)| case.report::<SAMPLES>(name, true);
    if std::env::args().any(|arg| arg == "--reverse") {
        cases.rev().for_each(report);
    } else {
        cases.for_each(report);
    }
}

fn short_stitch_cases(fine_steps: bool, retry: bool) {
    // Width, signed step, fixed centre divider, marked cells, scroll hints.
    let mut cases = vec![
        ("split", 1280, 240isize, true, 1, false),
        ("split_1366", 1366, 240, true, 1, false),
        ("split_2560", 2560, 240, true, 1, false),
        ("split_clean", 1280, 240, true, 0, true),
        ("dense_marked", 1280, 240, false, 1, false),
        ("down", 1280, 240, false, 0, true),
        ("uneven", 1366, 240, false, 0, true),
        ("w2560", 2560, 240, false, 0, true),
    ];
    if fine_steps {
        cases.extend([("split_fine", 1280, 32, true, 1, false), ("split_fine_up", 1280, -32, true, 1, false)]);
    }
    if retry {
        cases.push(("split_retry", 1280, 240, true, 8, false));
    }
    if std::env::args().any(|arg| arg == "--reverse") {
        cases.reverse();
    }
    for (name, width, step, divider, mark, hinted) in cases {
        let case = Case {
            width,
            height: 800,
            header: 32,
            footer: 16,
            sidebar: 0,
            step: step.unsigned_abs(),
            positions: if step > 0 { &[0, 1, 2, 3, 4, 5, 6, 7] } else { &[7, 6, 5, 4, 3, 2, 1, 0] },
        };
        let mut data = page(width, case.height + 7 * case.step, 0);
        if divider {
            for row in data.chunks_exact_mut(width * 4) {
                row[width * 30 / CELLS * 4..width * 34 / CELLS * 4].fill(255);
            }
        }
        let run = || case.sample_checked(&data, hinted, Some(if divider { 4 } else { 0 }), mark);
        let peak = run().0;
        let times = std::array::from_fn::<_, 5, _>(|_| {
            let (bytes, ns) = run();
            assert_eq!(bytes, peak);
            ns
        });
        println!("{name}\t{peak}\t{}\t{}\t{}\t{}\t{}", times[0], times[1], times[2], times[3], times[4]);
    }
}

fn main() {
    let retry = std::env::args().any(|arg| arg == "--stitch-15");
    let fine_stitch = retry || std::env::args().any(|arg| arg == "--stitch-13" || arg == "--stitch-14");
    if fine_stitch || std::env::args().any(|arg| arg == "--stitch-12") {
        short_stitch_cases(fine_stitch, retry);
        return;
    }
    let extended = std::env::args().any(|arg| arg == "--stitch-11");
    let wide = extended || std::env::args().any(|arg| arg == "--stitch-10");
    let sidebar = wide || std::env::args().any(|arg| arg == "--stitch-6");
    let split_tails = std::env::args().any(|arg| arg == "--memory-14");
    let short_tails = split_tails || std::env::args().any(|arg| arg == "--memory-13");
    let fine_tails = short_tails || std::env::args().any(|arg| arg == "--memory-11");
    let finer_steps = fine_tails || std::env::args().any(|arg| arg == "--memory-10");
    let strip_boundaries = finer_steps || std::env::args().any(|arg| arg == "--memory-9");
    let slow_finish = strip_boundaries || std::env::args().any(|arg| arg == "--memory-8");
    let long_reversals = slow_finish || std::env::args().any(|arg| arg == "--memory-7");
    let large_jumps = long_reversals || std::env::args().any(|arg| arg == "--memory-6");
    let fine_steps = large_jumps || std::env::args().any(|arg| arg == "--memory-5");
    let memory =
        fine_steps || std::env::args().any(|arg| matches!(arg.as_str(), "--memory-2" | "--memory-3" | "--memory-4"));
    let paired_widths = std::env::args().any(|arg| arg == "--memory-15");
    let export = paired_widths || std::env::args().any(|arg| arg == "--memory-12");
    let timed = export || memory || sidebar || std::env::args().any(|arg| arg == "--stitch");
    let (width, height, header, footer, step) = if timed { (1280, 800, 32, 16, 240) } else { (256, 120, 0, 0, 37) };
    let down = Case { width, height, header, footer, sidebar: 0, step, positions: &[0, 1, 2, 3, 4, 5, 6, 7] };
    let up = Case { positions: &[7, 6, 5, 4, 3, 2, 1, 0], ..down };
    let mixed = Case { positions: &[2, 1, 0, 1, 2, 3, 4, 5], ..down };
    // Unequal signature cells span two neighbouring widths.
    let uneven = Case { width: 1366, ..down };
    let both_ends = Case { positions: &[4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6, 7, 8], ..down };
    let deep_down = Case { step: 480, ..both_ends };
    let deep_up = Case { step: 480, positions: &[5, 6, 7, 6, 5, 4, 3, 2, 1, 0], ..down };
    if export {
        // A 280-row jump leaves 120 rows for the next export allocation.
        let jump = Case { width: 640, height: 400, header: 16, footer: 8, step: 280, ..down };
        let far = Case { width: 641, ..jump };
        let far_down: &[usize] = &[8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        let far_up: &[usize] = &[9, 10, 11, 12, 13, 14, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];
        let even =
            [("even_down", Case { positions: far_down, ..jump }), ("even_up", Case { positions: far_up, ..jump })];
        report_cases::<5>(
            [
                ("mixed", mixed),
                ("both_ends", both_ends),
                ("deep_down", deep_down),
                ("deep_up", deep_up),
                ("turn_down", Case { positions: deep_down.positions, ..jump }),
                ("turn_up", Case { positions: deep_up.positions, ..jump }),
                ("far_down", Case { positions: far_down, ..far }),
                ("far_up", Case { positions: far_up, ..far }),
            ]
            .into_iter()
            .chain(even.into_iter().filter(|_| paired_widths)),
        );
        return;
    }
    if memory {
        let cases = [
            ("two_down", Case { positions: &[0, 1], ..down }),
            ("two_up", Case { positions: &[1, 0], ..down }),
            ("three_down", Case { positions: &[0, 1, 2], ..down }),
            ("six_down", Case { positions: &[0, 1, 2, 3, 4, 5], ..down }),
            ("small_steps", Case { step: 64, ..down }),
            ("ten_small", Case { step: 72, positions: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], ..down }),
            ("both_ends", both_ends),
            ("down", down),
            ("up", up),
            ("mixed", mixed),
            ("uneven", uneven),
        ];
        if fine_steps {
            let extra = [
                ("fine_down", Case { step: 32, positions: &[0, 1, 2, 3], ..down }),
                (
                    "fine_up",
                    Case {
                        step: 32,
                        positions: &[17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0],
                        ..down
                    },
                ),
                ("varied", Case { step: 16, positions: &[2, 3, 5, 8, 6, 4, 2, 0], ..down }),
            ];
            let jumps = [
                ("jump_down", Case { step: 520, positions: &[0, 1], ..down }),
                ("jump_up", Case { step: 520, positions: &[1, 0], ..down }),
                ("long_down", Case { step: 480, positions: &[0, 1, 2, 3, 4], ..down }),
                ("long_up", Case { step: 480, positions: &[4, 3, 2, 1, 0], ..down }),
                ("jump_both", Case { step: 544, positions: &[1, 0, 1, 2], ..down }),
            ];
            let reversals = [
                ("edge_down", Case { step: 560, positions: &[0, 1, 2], ..down }),
                ("edge_up", Case { step: 560, positions: &[2, 1, 0], ..down }),
                ("deep_down", deep_down),
                ("deep_up", deep_up),
            ];
            let fine_finishes = [
                ("slow_down", Case { step: 16, positions: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], ..down }),
                ("settle_down", Case { step: 8, positions: &[0, 40, 80, 120, 121, 122, 123], ..down }),
                ("settle_up", Case { step: 8, positions: &[123, 83, 43, 3, 2, 1, 0], ..down }),
                (
                    "settle_both",
                    Case { step: 8, positions: &[80, 40, 0, 40, 80, 120, 160, 200, 201, 202, 203], ..down },
                ),
            ];
            let boundaries = [
                ("seven_down", Case { positions: &[0, 1, 2, 3, 4, 5, 6], ..down }),
                ("seven_up", Case { positions: &[6, 5, 4, 3, 2, 1, 0], ..down }),
                ("ten_down", Case { positions: &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], ..down }),
                ("ten_up", Case { positions: &[9, 8, 7, 6, 5, 4, 3, 2, 1, 0], ..down }),
                ("accelerate", Case { step: 16, positions: &[0, 1, 3, 7, 15, 31, 51], ..down }),
                ("decelerate", Case { step: 16, positions: &[0, 20, 36, 44, 48, 50, 51], ..down }),
            ];
            let finishes = [
                ("four_fine", Case { step: 16, positions: &[0, 1, 2, 3], ..down }),
                ("eight_fine", Case { step: 8, ..down }),
                ("coast_down", Case { step: 8, positions: &[0, 50, 100, 150, 151, 152], ..down }),
                ("coast_up", Case { step: 8, positions: &[152, 102, 52, 2, 1, 0], ..down }),
                (
                    "coast_long",
                    Case { step: 40, positions: &[0, 6, 12, 18, 24, 30, 36, 42, 48, 54, 60, 66, 72, 73, 74], ..down },
                ),
                ("coast_reverse", Case { step: 8, positions: &[50, 0, 50, 100, 150, 200, 201, 202], ..down }),
            ];
            const POSITIONS: &[usize] = &[
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
                28, 29, 30, 31,
            ];
            let fine = |frames| Case { step: 8, positions: &POSITIONS[..frames], ..down };
            const GLIDE: &[usize] = &[
                0, 100, 200, 300, 301, 302, 303, 304, 305, 306, 307, 308, 309, 310, 311, 312, 313, 314, 315, 316, 317,
                318, 319, 320, 321, 322, 323, 324, 325, 326, 327, 328, 329, 330, 331, 332,
            ];
            let glide = |steps: usize| Case { step: 4, positions: &GLIDE[..4 + steps], ..down };
            let glide_up = Case { step: 4, positions: &[304, 204, 104, 4, 3, 2, 1, 0], ..down };
            let glide_reverse = Case { step: 4, positions: &[100, 0, 100, 200, 300, 400, 401, 402, 403, 404], ..down };
            if short_tails {
                let extra = [
                    ("tail_7", glide(7)),
                    ("tail_10", glide(10)),
                    ("tail_24", glide(24)),
                    ("tail_32", glide(32)),
                    ("skip", Case { step: 4, positions: &[0, 100, 200, 300, 301, 302, 305, 306], ..down }),
                ];
                report_cases::<5>(
                    [
                        ("down", down),
                        ("steady_fine", fine(32)),
                        ("tail_3", glide(3)),
                        ("glide_down", glide(4)),
                        ("tail_5", glide(5)),
                        ("tail_6", glide(6)),
                        ("tail_8", glide(8)),
                        ("tail_16", glide(16)),
                        ("glide_up", glide_up),
                        ("rise_4", Case { positions: &[504, 404, 304, 204, 104, 4, 3, 2, 1, 0], ..glide_up }),
                        ("rise_5", Case { positions: &[505, 405, 305, 205, 105, 5, 4, 3, 2, 1, 0], ..glide_up }),
                        ("glide_reverse", glide_reverse),
                    ]
                    .into_iter()
                    .chain(extra.into_iter().filter(|_| split_tails)),
                );
                return;
            }
            let tails = [
                ("six_fine", fine(6)),
                ("seven_fine", fine(7)),
                ("nine_fine", fine(9)),
                ("ten_fine", fine(10)),
                ("steady_fine", fine(32)),
                ("glide_down", glide(4)),
                ("glide_up", glide_up),
                ("glide_reverse", glide_reverse),
            ];
            let tails = tails.into_iter().filter(|_| fine_tails);
            let finishes = finishes.into_iter().filter(|_| finer_steps);
            let boundaries = boundaries.into_iter().filter(|_| strip_boundaries);
            let jumps = jumps.into_iter().filter(|_| large_jumps);
            let reversals = reversals.into_iter().filter(|_| long_reversals);
            let fine_finishes = fine_finishes.into_iter().filter(|_| slow_finish);
            report_cases::<5>(
                cases
                    .into_iter()
                    .chain(extra)
                    .chain(jumps)
                    .chain(reversals)
                    .chain(fine_finishes)
                    .chain(boundaries)
                    .chain(finishes)
                    .chain(tails),
            );
        } else {
            report_cases::<DEFAULT_SAMPLES>(cases.into_iter());
        }
        return;
    }
    if !timed {
        down.report::<DEFAULT_SAMPLES>("down", false);
        up.report::<DEFAULT_SAMPLES>("up", false);
        return;
    }
    let cases = [("down", down), ("up", up), ("mixed", mixed), ("uneven", uneven)];
    let side = ("sidebar", Case { sidebar: width / 4, ..up });
    let wider = [("wide", Case { width: 1920, ..down }), ("wide_uneven", Case { width: 1919, ..down })];
    let extra = [
        ("w2303", Case { width: 2303, ..down }),
        ("w2560", Case { width: 2560, ..down }),
        ("w2559", Case { width: 2559, ..down }),
    ];
    report_cases::<DEFAULT_SAMPLES>(
        cases
            .into_iter()
            .chain(sidebar.then_some(side))
            .chain(wider.into_iter().filter(|_| wide))
            .chain(extra.into_iter().filter(|_| extended)),
    );
}
