//! cargo bench --locked -j 1 -p lumora-capture --bench thumbnails [-- --baseline]
//! Use --cache for the short in-memory comparison across revisions.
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
const PAGE: usize = 120;
const SAMPLES: usize = 9;

fn report(name: &str, times: &mut [Duration]) {
    times.sort_unstable();
    let ms = |i: usize| times[i].as_secs_f64() * 1000.0;
    println!("{name}\t{SAMPLES}\t{:.6}\t{:.6}", ms(SAMPLES / 2), ms((SAMPLES * 95).div_ceil(100) - 1));
}

enum Grid {
    First,
    Repeat,
    Filtered,
    Narrow,
    Clear,
    Partial,
    Refine,
    RefineAll,
    Broaden,
    ClearSparse,
}

// A grid rebuild with decoded images already resident. Include key lookup
// and the map preserving displayed images, but no AppKit buttons.
fn memory(baseline: bool, grid: Grid) {
    let (metric, stride, query) = match grid {
        Grid::First => ("memory_first_120", 1, ""),
        Grid::Repeat => ("memory_repeat_120", 1, ""),
        Grid::Filtered => ("memory_filtered_120", 5, "截图"),
        Grid::Narrow => ("memory_narrow_120", 5, "截图"),
        Grid::Clear => ("memory_clear_120", 5, "截图"),
        Grid::Partial => ("memory_partial_120", 5, "截图"),
        Grid::Refine => ("memory_refine_120", 5, "截图"),
        Grid::RefineAll => ("memory_refine_all_120", 5, "截图"),
        Grid::Broaden => ("memory_broaden_120", 5, "截图"),
        Grid::ClearSparse => ("memory_clear_sparse_120", 5, "截图"),
    };
    let refine = matches!(grid, Grid::Refine | Grid::RefineAll);
    let broaden = matches!(grid, Grid::Broaden);
    let meta = FileMeta { len: 35612, created: 4, modified: 5 };
    let items = Rc::new(
        (0..PAGE * stride)
            .map(|i| {
                let name = if stride > 1 && i % stride == 0 {
                    query
                } else if (refine || broaden) && i % 20 == 1 {
                    "截屏"
                } else {
                    "Capture"
                };
                let path = format!("Pictures/Lumora/History/{name} 2026-12-01 12-00-{i:03}.png");
                HistoryItem::new(path.into(), ItemKind::Screenshot, meta)
            })
            .collect::<Vec<_>>(),
    );
    let mut cache = ThumbnailCache::default();
    let mut samples = Vec::new();
    let mut search = HistorySearch::new(items.clone(), Filter::All, query);
    for n in 0..=SAMPLES {
        // Restore original recency before each non-contiguous hit sequence.
        if n == 0 || stride > 1 {
            cache = ThumbnailCache::default();
            for (i, item) in items.iter().enumerate() {
                cache.insert(item.thumb_key(), i);
            }
        }
        // Retain the previous grid's references until the rebuild finishes.
        // Narrow/clear start from five pages. Partial starts from just one.
        let mut previous = Vec::new();
        if matches!(grid, Grid::Broaden | Grid::ClearSparse) {
            // Start with only the packed "截图" page. Backspacing keeps 96
            // of its keys on screen, clearing the query keeps 24.
            search = HistorySearch::new(items.clone(), Filter::All, query);
            previous.extend(search.thumbnail_rows(PAGE).map(|(_, key)| key));
            assert_eq!(previous.len(), PAGE);
            assert!(search.set_query(if broaden { "截" } else { "" }));
        } else if refine || matches!(grid, Grid::Narrow | Grid::Clear | Grid::Partial) {
            // "截" matches 150 sparse rows. Its first page includes 96 of the
            // 120 rows still visible after typing "图". Two pages include all.
            search = HistorySearch::new(items.clone(), Filter::All, if refine { "截" } else { "" });
            let limit = if matches!(grid, Grid::Partial | Grid::Refine) { PAGE } else { search.len() };
            previous.extend(search.thumbnail_rows(limit).map(|(_, key)| key));
            assert_eq!(previous.len(), limit);
            assert!(search.set_query(query));
            if matches!(grid, Grid::Clear) {
                previous.clear();
                previous.extend(search.thumbnail_rows(PAGE).map(|(_, key)| key));
                assert_eq!(previous.len(), PAGE);
                assert!(search.set_query(""));
            }
        } else if !matches!(grid, Grid::Repeat) {
            search = HistorySearch::new(items.clone(), Filter::All, query);
        }
        let step = if matches!(grid, Grid::Clear | Grid::ClearSparse) { 1 } else { stride };
        assert_eq!(search.len(), items.len() / step + if broaden { items.len() / 20 } else { 0 });
        let start = Instant::now();
        let mut displayed: HashMap<Rc<str>, usize> = HashMap::with_capacity(PAGE);
        if baseline {
            for item in search.iter().take(PAGE) {
                let key: Rc<str> = item.thumb_key().into();
                let image = *cache.get(key.as_ref()).unwrap();
                displayed.insert(key, image);
            }
        } else {
            for (_, key) in search.thumbnail_rows(PAGE) {
                let image = *cache.get(key.as_ref()).unwrap();
                displayed.insert(key, image);
            }
        }
        let elapsed = start.elapsed();
        drop(previous);
        assert_eq!(displayed.len(), PAGE);
        let expected = items.iter().enumerate().filter(|(i, _)| i % step == 0 || (broaden && i % 20 == 1));
        for (i, item) in expected.take(PAGE) {
            assert_eq!(displayed[item.thumb_key().as_str()], i);
        }
        if n > 0 {
            samples.push(elapsed);
        }
    }
    report(metric, &mut samples);
}

// Include replacing the snapshot, even when unchanged cells skip the
// rebuild. Keep the previous grid alive and all decoded images resident.
fn refresh() {
    let meta = FileMeta { len: 35612, created: 4, modified: 5 };
    let capture = |i: usize| {
        let path = format!("Pictures/Lumora/History/Capture 2026-12-01 12-00-{i:03}.png");
        HistoryItem::new(path.into(), ItemKind::Screenshot, meta)
    };
    let before = Rc::new((1..=PAGE + 1).map(capture).collect::<Vec<_>>());
    let mut added = before.as_ref().clone();
    added.insert(0, capture(0));
    let mut edited = before.as_ref().clone();
    edited[PAGE / 2].modified_at += 1;
    let mut middle = before.as_ref().clone();
    middle.remove(PAGE / 2);
    let middle = Rc::new(middle);
    let tail = Rc::new(before[..PAGE].to_vec());
    // Run the same sorted snapshots in both directions. Each smaller
    // snapshot still fills a page after the missing rows are taken out.
    let batch = Rc::new((1..=PAGE + 8).map(capture).collect::<Vec<_>>());
    let mut block = batch.as_ref().clone();
    block.drain(PAGE / 2..PAGE / 2 + 8);
    let block = Rc::new(block);
    let scattered = Rc::new(batch.iter().enumerate().filter(|(i, _)| i % 16 != 0).map(|(_, x)| x.clone()).collect());
    let disjoint = Rc::new((200..=200 + PAGE).map(capture).collect());
    // An equal number of arrivals and removals leaves the hit count unchanged.
    let offset_one = Rc::new(batch[1..PAGE + 1].to_vec());
    let offset_eight = Rc::new(batch[8..].to_vec());
    let unfiltered = [
        ("memory_prepend_120", &before, &Rc::new(added), true),
        ("memory_remove_120", &before, &Rc::new(before[1..].to_vec()), true),
        ("memory_edit_120", &before, &Rc::new(edited), true),
        ("memory_disjoint_120", &before, &disjoint, true),
        ("memory_unchanged_120", &before, &Rc::new(before.as_ref().clone()), false),
        ("memory_remove_middle_120", &before, &middle, true),
        ("memory_remove_block_120", &batch, &block, true),
        ("memory_remove_scattered_120", &batch, &scattered, true),
        ("memory_remove_tail_120", &before, &tail, true),
        ("memory_insert_middle_120", &middle, &before, true),
        ("memory_insert_block_120", &block, &batch, true),
        ("memory_insert_scattered_120", &scattered, &batch, true),
        ("memory_insert_tail_120", &tail, &before, true),
        ("memory_shift_right_120", &offset_one, &tail, true),
        ("memory_shift_right_eight_120", &offset_eight, &tail, true),
        ("memory_shift_left_120", &tail, &offset_one, true),
        ("memory_shift_left_eight_120", &tail, &offset_eight, true),
        // The same 121 captures minus either the first or the middle one.
        // Only the first half of the page changes position.
        ("memory_front_in_120", &offset_one, &middle, true),
        ("memory_front_out_120", &middle, &offset_one, true),
    ];
    // One screenshot per five captures. Compare the same edit after
    // browsing all five pages and after opening the filtered grid directly.
    let mixed = Rc::new(
        (1..=PAGE * 5)
            .map(|i| {
                let mut item = capture(i);
                if i % 5 != 0 {
                    item.kind = ItemKind::Recording;
                    item.path.set_extension("mov");
                }
                item
            })
            .collect::<Vec<_>>(),
    );
    let mut changed = mixed.as_ref().clone();
    changed[PAGE / 2 * 5 + 4].modified_at += 1;
    let changed = Rc::new(changed);
    let unchanged = Rc::new(mixed.as_ref().clone());
    let filtered = [
        ("memory_filter_edit_120", &mixed, &changed, true, Filter::Screenshots, true),
        ("memory_packed_edit_120", &mixed, &changed, true, Filter::Screenshots, false),
        ("memory_filter_unchanged_120", &mixed, &unchanged, false, Filter::Screenshots, true),
    ];
    let cases = unfiltered.into_iter().map(|(m, a, b, redraw)| (m, a, b, redraw, Filter::All, false));
    for (metric, prior, after, redraw, filter, preload) in cases.chain(filtered) {
        let mut times = Vec::new();
        for n in 0..=SAMPLES {
            let mut search = HistorySearch::new(prior.clone(), filter, "");
            if preload {
                search.set_filter(Filter::All);
                assert_eq!(search.thumbnail_rows(prior.len()).count(), prior.len());
                search.set_filter(filter);
            }
            let previous: Vec<_> = search.thumbnail_rows(PAGE).map(|(_, k)| k).collect();
            let mut cache = ThumbnailCache::default();
            for (i, item) in after.iter().enumerate() {
                cache.insert(item.thumb_key(), i);
            }
            let start = Instant::now();
            let changed = search.replace_items(after.clone(), PAGE);
            let mut displayed = HashMap::new();
            if changed {
                displayed.reserve(PAGE);
                for (_, key) in search.thumbnail_rows(PAGE) {
                    let image = *cache.get(&key).unwrap();
                    displayed.insert(key, image);
                }
            }
            let elapsed = start.elapsed();
            drop(previous);
            assert_eq!(changed, redraw);
            assert_eq!(search.len(), after.iter().filter(|item| filter.accepts(item)).count());
            if changed {
                assert_eq!(displayed.len(), PAGE);
                for (i, item) in after.iter().enumerate().filter(|(_, item)| filter.accepts(item)).take(PAGE) {
                    assert_eq!(displayed[item.thumb_key().as_str()], i);
                }
            }
            if n > 0 {
                times.push(elapsed);
            }
        }
        report(metric, &mut times);
    }
}

// One page of borrowed request keys as in HistoryWindow::set_thumbnail.
// Only cache insertion is timed, excluding decoding and native controls.
fn arrivals() {
    let cap = ThumbnailCache::<usize>::CAPACITY;
    let keys: Vec<_> = (0..cap + PAGE).map(|i| format!("{i:016x}")).collect();
    for (metric, resident, first) in
        [("memory_fill_120", 0, 0), ("memory_replace_120", cap, 0), ("memory_evict_120", cap, cap)]
    {
        let mut times = Vec::new();
        for n in 0..=SAMPLES {
            let mut cache = ThumbnailCache::default();
            for (i, key) in keys[..resident].iter().enumerate() {
                cache.insert(key.clone(), i);
            }
            let start = Instant::now();
            for (i, key) in keys[first..first + PAGE].iter().enumerate() {
                cache.insert_borrowed(key, cap + i);
            }
            let elapsed = start.elapsed();
            for (i, key) in keys.iter().enumerate() {
                let expected = if (first..first + PAGE).contains(&i) {
                    Some(cap + i - first)
                } else if i < resident && (first != cap || i >= PAGE) {
                    Some(i)
                } else {
                    None
                };
                assert_eq!(cache.get(key).copied(), expected);
            }
            if n > 0 {
                times.push(elapsed);
            }
        }
        report(metric, &mut times);
    }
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
    let cache_only = std::env::args().any(|arg| arg == "--cache");
    assert!(!(baseline && cache_only), "--baseline / --cache · choose one · 二选一 · 二選一");
    memory(baseline, Grid::First);
    memory(baseline, Grid::Repeat);
    if cache_only {
        memory(false, Grid::Filtered);
        memory(false, Grid::Narrow);
        memory(false, Grid::Clear);
        memory(false, Grid::Partial);
        memory(false, Grid::Refine);
        memory(false, Grid::RefineAll);
        memory(false, Grid::Broaden);
        memory(false, Grid::ClearSparse);
        refresh();
        arrivals();
        return;
    }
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
