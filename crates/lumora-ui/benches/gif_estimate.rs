//! cargo bench --locked -j 1 -p lumora-ui --bench gif_estimate
//! Add -- --baseline for the e6487d9 calculation and unconditional label formatting.
//! Set LUMORA_GIF_RUNTIME_SIZE=1 at build time to hide dimensions from the optimizer.
//! Build separately to preserve the original single-size inlining decisions.

#[allow(unused_imports)]
#[path = "../src/trim_estimate.rs"]
mod trim_estimate;

use std::hint::black_box;
use std::time::Instant;

use lumora_core::clip::{GifEstimate, GifPlan, TrimRange, GIF_FPS, MAX_GIF_FRAMES};
use lumora_core::format::{dimensions, file_size};
use lumora_core::i18n::{language, trf, Msg};
use trim_estimate::{EstimateCache, EstimateLabel};

const SIZE: (u32, u32) = (640, 360);
const COUNT: usize = 128;
const RUNTIME_SIZE: bool = option_env!("LUMORA_GIF_RUNTIME_SIZE").is_some();

// Keep the old arithmetic independent of the shared estimate/export helper.
fn baseline(range: TrimRange, fps: u32, size: (u32, u32)) -> GifEstimate {
    let wanted = (range.len() * fps.clamp(1, 50) as f64).round().max(1.0) as usize;
    let frames = wanted.min(MAX_GIF_FRAMES);
    let px = size.0 as f64 * size.1 as f64;
    let bytes = (frames as f64 * (px * 0.35 + 800.0) + 1024.0) as u64;
    GifEstimate { frames, capped: wanted > MAX_GIF_FRAMES, bytes }
}

fn old_text(e: GifEstimate, (w, h): (u32, u32)) -> String {
    let text = trf(Msg::GifEstimate, &[&file_size(e.bytes), &e.frames, &dimensions(w, h)]);
    if e.capped {
        format!("{text} · {}", trf(Msg::GifCapped, &[&e.frames]))
    } else {
        text
    }
}

fn measure<T>(name: &str, run: impl Fn(&mut Vec<T>), check: impl Fn(&[T])) {
    let (warmup, samples) = if std::env::args().any(|arg| arg == "--bench") { (3, 41) } else { (0, 1) };
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let mut results = Vec::with_capacity(COUNT);
        let start = Instant::now();
        run(black_box(&mut results));
        black_box(&results);
        let elapsed = start.elapsed();
        assert_eq!(results.len(), COUNT);
        check(&results);
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p50 = times[samples / 2];
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    let suffix = if RUNTIME_SIZE { "_runtime" } else { "" };
    println!("{name}{suffix}\t{samples}\t{p50:.6}\t{p95:.6}");
}

fn run<const BASELINE: bool>() {
    let size = if RUNTIME_SIZE { black_box(SIZE) } else { SIZE };
    let estimate = |range, fps| {
        if BASELINE {
            baseline(range, fps, size)
        } else {
            GifEstimate::new(range, fps, size)
        }
    };
    // Match the 128 mixed ranges from the recording benchmark.
    let ranges: Vec<_> =
        (0..COUNT).map(|i| (TrimRange { start: 0.125, end: i as f64 + 0.625 }, GIF_FPS[i % GIF_FPS.len()])).collect();
    let plans: Vec<_> = ranges.iter().map(|&(r, fps)| GifPlan::new(r, fps, size)).collect();
    measure(
        "gif_estimate",
        |out| {
            for &(r, fps) in black_box(&ranges) {
                out.push(estimate(r, fps));
            }
        },
        |out| {
            for ((e, p), &(r, fps)) in out.iter().zip(&plans).zip(&ranges) {
                assert_eq!(*e, baseline(r, fps, size));
                assert_eq!((e.frames, e.capped, e.bytes), (p.frames(), p.capped, p.estimated_bytes()));
            }
        },
    );

    for (name, start, step) in
        [("gif_drag_window", 1.0, 0.005), ("gif_capped_window", 90.0, 0.05), ("gif_changed_window", 1.0, 0.1)]
    {
        let ranges: Vec<_> = (0..COUNT).map(|i| TrimRange::full(start + i as f64 * step)).collect();
        let expected: Vec<_> = ranges.iter().map(|&r| old_text(baseline(r, 15, size), size)).collect();
        // Check every byte outside timing, including suppressed updates.
        let mut cache = EstimateCache::default();
        let mut lengths = Vec::with_capacity(COUNT);
        for (i, &r) in ranges.iter().enumerate() {
            let changed = i == 0 || expected[i] != expected[i - 1];
            let label = EstimateLabel::new(r, 15, size, language());
            let actual = label.changed_text(&mut cache);
            assert_eq!(actual.is_some(), changed);
            if let Some(text) = actual {
                assert_eq!(text, expected[i]);
            }
            lengths.push((BASELINE || changed).then_some(expected[i].len()));
        }
        // Like NSString::from_str, consume the UTF-8 before the next update.
        // Keep only lengths so the Rust buffers can be released or reused.
        measure(
            name,
            |out| {
                let mut cache = EstimateCache::default();
                for &r in black_box(&ranges) {
                    out.push(if BASELINE {
                        Some(black_box(old_text(estimate(r, 15), size).as_bytes()).len())
                    } else {
                        EstimateLabel::new(r, 15, size, language())
                            .changed_text(&mut cache)
                            .map(|text| black_box(text.as_bytes()).len())
                    });
                }
            },
            |out| assert_eq!(out, lengths),
        );
    }
}

fn main() {
    println!("metric\tsamples\tp50_ms\tp95_ms");
    if std::env::args().any(|arg| arg == "--baseline") {
        run::<true>();
    } else {
        run::<false>();
    }
}
