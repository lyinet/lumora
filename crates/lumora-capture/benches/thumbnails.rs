//! cargo bench --locked -j 1 -p lumora-capture --bench thumbnails [-- --baseline]
//! Synthetic data only. Keep setup, file removal and verification out of the clock.
use std::collections::HashMap;
use std::hint::black_box;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use lumora_core::history::{self, FileMeta, Filter, HistoryItem, HistorySearch, ItemKind, ThumbnailCache};
use lumora_core::lumora_doc;

#[path = "../src/image/fast_png.rs"]
mod fast_png;

const WIDTH: usize = history::THUMB_MAX_PX as usize;
const HEIGHT: usize = WIDTH * 9 / 16;
const BATCH: usize = 16;
const SAMPLES: usize = 9;

fn report(name: &str, times: &mut [Duration]) {
    times.sort_unstable();
    let ms = |i: usize| times[i].as_secs_f64() * 1000.0;
    println!("{name}\t{SAMPLES}\t{:.6}\t{:.6}", ms(SAMPLES / 2), ms((SAMPLES * 95).div_ceil(100) - 1));
}

// A grid rebuild with decoded images already resident. Include key lookup
// and the map preserving displayed images, but no AppKit buttons.
fn memory(baseline: bool, warm: bool) {
    let meta = FileMeta { len: 35612, created: 4, modified: 5 };
    let items = Rc::new(
        (0..120)
            .map(|i| {
                let path = format!("Pictures/Lumora/History/Capture 2026-12-01 12-00-{i:03}.png");
                HistoryItem::new(path.into(), ItemKind::Screenshot, meta)
            })
            .collect::<Vec<_>>(),
    );
    let mut cache = ThumbnailCache::default();
    for (i, item) in items.iter().enumerate() {
        cache.insert(item.thumb_key(), i);
    }
    let mut samples = Vec::new();
    let mut search = HistorySearch::new(items.clone(), Filter::All, "");
    for n in 0..=SAMPLES {
        if !warm {
            search = HistorySearch::new(items.clone(), Filter::All, "");
        }
        let start = Instant::now();
        let mut displayed = HashMap::with_capacity(items.len());
        if baseline {
            for item in search.iter() {
                let key = item.thumb_key();
                displayed.insert(key.clone(), *cache.get(&key).unwrap());
            }
        } else {
            for (_, key) in search.thumbnail_rows(items.len()) {
                let image = *cache.get(&key).unwrap();
                displayed.insert(key, image);
            }
        }
        let elapsed = start.elapsed();
        assert_eq!(displayed.len(), items.len());
        for (i, item) in items.iter().enumerate() {
            assert_eq!(displayed[&item.thumb_key()], i);
        }
        if n > 0 {
            samples.push(elapsed);
        }
    }
    report(if warm { "memory_repeat_120" } else { "memory_first_120" }, &mut samples);
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let prefix = std::env::temp_dir().join("lumora-thumbnails");
        loop {
            let dir = lumora_doc::temp_path_for(&prefix);
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn raster(w: usize, h: usize) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let panel = x < w / 5 || y < h / 9;
            let text = x % 7 < 5 && y % 19 < 7 && x < w * 3 / 4;
            pixels.extend_from_slice(if panel {
                &[95, 61, 35, 255]
            } else if text {
                &[54, 45, 39, 255]
            } else {
                &[248, 246, 245, 255]
            });
        }
    }
    pixels
}

fn decode(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
    let mut pixels = vec![0; WIDTH * HEIGHT * 3];
    let info = reader.next_frame(&mut pixels).ok()?;
    assert_eq!((info.width, info.height, info.color_type), (WIDTH as u32, HEIGHT as u32, png::ColorType::Rgb));
    Some(pixels)
}

// One miss measures generation and publication. The mixed group also
// records when all 12 existing images have been delivered to the caller.
fn disk<T>(
    dir: &Path,
    baseline: bool,
    prefix: &str,
    seed: &[u8],
    read: impl Fn(&Path) -> Option<T>,
    generate: impl Fn() -> Vec<u8>,
) {
    let paths: Vec<_> = (0..BATCH).map(|i| dir.join(format!("{i:016x}.png"))).collect();
    for path in &paths {
        lumora_doc::write_atomic(path, seed).unwrap();
    }
    for (name, count, misses) in [("generate_1", 1, 1u16), ("hit_16", BATCH, 0), ("mixed_16", BATCH, 0x1111)] {
        let mut totals = Vec::new();
        let mut last_hits = Vec::new();
        for n in 0..=SAMPLES {
            for (i, path) in paths.iter().enumerate() {
                if misses & (1 << i) != 0 {
                    std::fs::remove_file(path).unwrap();
                }
            }
            let mut seen = 0u16;
            let mut generated = 0u16;
            let mut last_hit = Duration::ZERO;
            let start = Instant::now();
            let mut visit = |i: usize, cached: Option<T>| {
                assert_eq!(seen & (1 << i), 0);
                seen |= 1 << i;
                if let Some(image) = cached {
                    black_box(&image);
                    last_hit = start.elapsed();
                } else {
                    generated |= 1 << i;
                    let bytes = generate();
                    if baseline {
                        lumora_doc::write_atomic(&paths[i], &bytes).unwrap();
                    } else {
                        history::write_thumbnail(&paths[i], &bytes).unwrap();
                    }
                }
            };
            if baseline {
                for (i, path) in paths.iter().take(count).enumerate() {
                    visit(i, read(path));
                }
            } else {
                history::visit_thumbnails(0..count, || true, |&i| read(&paths[i]), visit);
            }
            let elapsed = start.elapsed();
            assert_eq!(generated, misses);
            assert_eq!(seen.count_ones() as usize, count);
            for (i, path) in paths.iter().enumerate() {
                if misses & (1 << i) != 0 {
                    assert!(read(path).is_some());
                }
            }
            if n > 0 {
                totals.push(elapsed);
                last_hits.push(last_hit);
            }
        }
        report(&format!("{prefix}_{name}"), &mut totals);
        if name == "mixed_16" {
            report(&format!("{prefix}_mixed_last_hit"), &mut last_hits);
        }
    }
}

#[cfg(target_os = "macos")]
fn native(dir: &Path, baseline: bool) {
    use lumora_capture::image;
    let path = dir.join("source.png");
    let (w, h) = (WIDTH * 4, HEIGHT * 4);
    let full = fast_png::encode(w, h, raster(w, h), 2.0).unwrap();
    lumora_doc::write_atomic(&path, &full).unwrap();
    let decoder = image::Thumbnailer::new(history::THUMB_MAX_PX);
    let read = |path: &Path| {
        let image = if baseline { image::thumbnail_file(path, history::THUMB_MAX_PX) } else { decoder.file(path) }?;
        assert_eq!(image::pixel_size(&image), (WIDTH, HEIGHT));
        Some(image)
    };
    let generate = || image::png_bytes(&read(&path).unwrap(), 1.0).unwrap();
    disk(dir, baseline, "imageio", &generate(), read, generate);
}

fn main() {
    let baseline = std::env::args().any(|arg| arg == "--baseline");
    println!("metric\tsamples\tp50_ms\tp95_ms");
    memory(baseline, false);
    memory(baseline, true);
    let dir = Fixture::new();
    let pixels = raster(WIDTH, HEIGHT);
    let generate = || fast_png::encode(WIDTH, HEIGHT, black_box(pixels.clone()), 1.0).unwrap();
    let seed = generate();
    disk(&dir.0, baseline, "png", &seed, decode, generate);
    for i in 0..BATCH {
        let rgb = decode(&dir.0.join(format!("{i:016x}.png"))).unwrap();
        for (decoded, source) in rgb.chunks_exact(3).zip(pixels.chunks_exact(4)) {
            assert_eq!(decoded, [source[2], source[1], source[0]]);
        }
    }
    #[cfg(target_os = "macos")]
    native(&dir.0, baseline);
}
