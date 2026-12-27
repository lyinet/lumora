//! Short scrolling-capture peak-memory benchmark.
//!
//! `cargo bench --locked -j 1 -p lumora-capture --bench scroll_memory`
//! reports live Rust allocation bytes above the prepared fixture. It keeps
//! the frame stream one frame at a time and checks the final pixels, so the
//! result covers stitcher working memory and final export assembly.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};

use lumora_core::scroll_capture::{Frame, ScrollStitcher, MAX_HEIGHT};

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

const WIDTH: usize = 256;
const HEIGHT: usize = 120;
const STEP: usize = 37;
const COUNT: usize = 8;
const PAGE_HEIGHT: usize = HEIGHT + (COUNT - 1) * STEP;

struct Fixture {
    page: Vec<u8>,
}

impl Fixture {
    fn new() -> Fixture {
        let mut page = Vec::with_capacity(PAGE_HEIGHT * WIDTH * 4);
        for y in 0..PAGE_HEIGHT {
            for x in 0..WIDTH {
                let v = ((y * 31 + x / 8 * 7 + (y * x) % 13) % 251) as u8;
                page.extend_from_slice(&[v, v / 2, v.saturating_add(32), 255]);
            }
        }
        Fixture { page }
    }

    fn frame(&self, y: usize) -> Frame {
        let row = WIDTH * 4;
        Frame::new(WIDTH, HEIGHT, 4, self.page[y * row..(y + HEIGHT) * row].to_vec()).unwrap()
    }
}

fn begin_peak() -> usize {
    let live = LIVE_BYTES.load(Ordering::SeqCst);
    PEAK_BYTES.store(live, Ordering::SeqCst);
    live
}

fn end_peak(base: usize) -> usize {
    PEAK_BYTES.load(Ordering::SeqCst).saturating_sub(base)
}

fn sample(fixture: &Fixture, upward: bool) -> usize {
    let base = begin_peak();
    let first = if upward { STEP * (COUNT - 1) } else { 0 };
    let mut stitcher = ScrollStitcher::new(MAX_HEIGHT);
    for i in 0..COUNT {
        let y = if upward { first - i * STEP } else { i * STEP };
        let push = stitcher.push(fixture.frame(y));
        if i == 0 {
            assert_eq!(push, lumora_core::scroll_capture::Push::Started);
        } else {
            assert!(matches!(
                push,
                lumora_core::scroll_capture::Push::Appended(_) | lumora_core::scroll_capture::Push::Prepended(_)
            ));
        }
    }
    let output = black_box(stitcher.into_image_checked().unwrap());
    assert_eq!((output.0, output.1), (WIDTH, PAGE_HEIGHT));
    assert_eq!(output.2, fixture.page);
    let peak = end_peak(base);
    drop(output);
    peak
}

fn report(name: &str, upward: bool) {
    const SAMPLES: usize = 9;
    let mut values = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let fixture = Fixture::new();
        values.push(sample(&fixture, upward));
    }
    values.sort_unstable();
    let p95 = values[(SAMPLES * 95).div_ceil(100) - 1];
    println!("{name}\t{SAMPLES}\t{}\t{p95}", values[SAMPLES / 2]);
}

fn main() {
    report("scroll_peak_down_bytes", false);
    report("scroll_peak_up_bytes", true);
}
