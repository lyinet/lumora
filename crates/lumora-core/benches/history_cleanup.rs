//! Synthetic history cleanup. No file probes, Trash calls, index I/O or UI.
//! Pass `--single` to compare one-path requests with the second pass.
//! Pass `--batch` on both revisions to time the public multi-path operations.
//! `--batch-5` also covers larger batches, aliases and repeated requests.
//! `--batch-6` is a short run for shared filename endings and controls.
//! `--batch-7` adds cross-month dates, folder aliases and a deeper fallback.
//! `--batch-8` adds shared directory endings, aliases and a collision control.
//! `--batch-9` adds repeated subfolders under distinct and colliding ancestors.
//! `--batch-10` adds two repeated levels, short chains and a third collision.
//! `--batch-11` adds three repeated levels and a fourth collision control.
//! `--batch-12` adds four repeated levels and a fifth collision control.
//! `--batch-13` adds five repeated levels and a sixth collision control.
//! `--batch-14` adds a short sixth collision and a seventh collision control.
//! `--batch-15` adds an eighth collision to measure the cost of an unsuccessful retry.
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumora_core::history::{
    expired_count_sorted, find_primary, selected_for_trash, FileMeta, HistoryIndex, HistoryItem, ItemKind, Retention,
};

const SAMPLES: usize = 5;
const NOW: u64 = 100 * 86_400;

fn fixture(rows: usize) -> HistoryIndex {
    let mut index = HistoryIndex::default();
    for i in 0..rows {
        let created = NOW - if i < rows / 2 { 30 * 86_400 } else { 31 * 86_400 };
        let path = format!("Captures/Screen-{i:04}.png").into();
        let meta = FileMeta { created, modified: NOW, len: 8192 };
        let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
        item.ocr_text = Some("text".repeat(128));
        index.items.push(item);
    }
    index.sort();
    index
}

fn paired(metric: &str, rows: usize, count: usize, repeats: usize, mut measure: impl FnMut(bool) -> u128) {
    for pair in 1..=3 {
        let mut times = [[0u128; SAMPLES]; 2];
        for sample in 0..=SAMPLES {
            let first = (pair + sample) % 2 == 0;
            for current in [first, !first] {
                let elapsed = measure(current);
                if sample > 0 {
                    times[current as usize][sample - 1] = elapsed;
                }
            }
        }
        for (name, mut samples) in ["previous", "current"].into_iter().zip(times) {
            samples.sort_unstable();
            let p50 = samples[SAMPLES / 2] as f64 / repeats as f64;
            println!("{metric}\t{rows}\t{count}\t{pair}\t{name}\t{repeats}\t{SAMPLES}\t{p50:.3}");
        }
    }
}

// Keep both baselines independent of changes to HistoryIndex::remove.
fn previous_remove(index: &mut HistoryIndex, path: &Path) -> bool {
    let before = index.items.len();
    index.items.retain(|item| item.path != path);
    index.items.len() != before
}

fn selected(index: &HistoryIndex, count: usize) {
    let rows = &index.items;
    let paths: Vec<PathBuf> = rows[rows.len() - count..].iter().map(|i| i.path.clone()).collect();
    paired("select", rows.len(), count, 1, |current| {
        let start = Instant::now();
        if current {
            let found = black_box(selected_for_trash(black_box(rows), black_box(&paths)));
            let elapsed = start.elapsed().as_nanos();
            assert!(found.into_iter().eq(&rows[rows.len() - count..]));
            elapsed
        } else {
            let items = black_box(rows);
            let found: Vec<_> =
                black_box(&paths).iter().filter_map(|p| items.iter().find(|i| &i.path == p).cloned()).collect();
            black_box(&found);
            let elapsed_ns = start.elapsed().as_nanos();
            assert_eq!(found, rows[rows.len() - count..]);
            elapsed_ns
        }
    });
    paired("remove", rows.len(), count, 1, |current| {
        let mut copy = index.clone();
        let start = Instant::now();
        let changed = if current {
            copy.remove_many(black_box(&paths))
        } else {
            let mut changed = false;
            for path in black_box(&paths) {
                changed |= previous_remove(&mut copy, path);
            }
            changed
        };
        black_box((&copy, changed));
        let elapsed = start.elapsed().as_nanos();
        assert!(changed);
        assert_eq!(copy.items, rows[..rows.len() - count]);
        elapsed
    });
}

// Compare the actual single-delete lookup, without a selection Vec on either side.
fn previous_lookup<'a>(rows: &'a [HistoryItem], path: &Path) -> Option<&'a HistoryItem> {
    rows.iter().find(|item| item.path == path)
}

fn single(index: &HistoryIndex, case: &str, path: &Path) {
    let repeats = if case == "first" { 4096 } else { 32 };
    let rows = &index.items;
    let paths = [path.to_path_buf()];
    let path = paths[0].as_path();
    let expected = previous_lookup(rows, path);
    assert_eq!(find_primary(rows, path), expected);
    assert_eq!(selected_for_trash(rows, &paths), expected.as_slice());
    paired(&format!("lookup_{case}"), rows.len(), 1, repeats, |current| {
        let lookup = if current { find_primary } else { previous_lookup };
        let start = Instant::now();
        for _ in 0..repeats {
            black_box(lookup(black_box(rows), black_box(path)));
        }
        start.elapsed().as_nanos()
    });

    let mut remaining = index.clone();
    let changed = previous_remove(&mut remaining, path);
    paired(&format!("remove_{case}"), rows.len(), 1, 1, |current| {
        let mut copy = index.clone();
        let start = Instant::now();
        let actual =
            if current { copy.remove_many(black_box(&paths)) } else { previous_remove(&mut copy, black_box(path)) };
        black_box((&copy, actual));
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(actual, changed);
        assert_eq!(copy, remaining);
        elapsed
    });
}

fn single_cases() {
    let mut index = fixture(1024);
    let rows = &index.items;
    single(&index, "first", &rows[0].path);
    single(&index, "middle", &rows[rows.len() / 2].path);
    single(&index, "last", &rows.last().unwrap().path);
    single(&index, "missing", Path::new("Captures/Screen-9999.png"));
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/Screen.png").into();
    }
    single(&index, "same_name", &index.items.last().unwrap().path);
}

// Time only the linked implementation. Compare separate builds of the
// same harness so a local copy of the baseline gets no inlining advantage.
fn batch(index: &HistoryIndex, case: &str, paths: &[PathBuf]) {
    let rows = &index.items;
    let count = paths.len();
    // Resolve each distinct request independently, including Path aliases.
    let mut seen = std::collections::HashSet::new();
    let expected: Vec<_> = paths
        .iter()
        .filter(|path| seen.insert(path.as_path()))
        .filter_map(|path| previous_lookup(rows, path))
        .collect();
    let actual = selected_for_trash(rows, paths);
    assert!(actual.iter().zip(&expected).all(|(a, b)| std::ptr::eq(*a, *b)));
    assert_eq!(actual.len(), expected.len());
    let remaining: Vec<_> = rows.iter().filter(|row| !paths.contains(&row.path)).collect();
    let measure = |op: &str, repeats: usize, run: &mut dyn FnMut() -> u128| {
        run();
        let mut times: [_; SAMPLES] = std::array::from_fn(|_| run());
        times.sort_unstable();
        let p50 = times[SAMPLES / 2] as f64 / repeats as f64;
        println!("{op}_{case}\t{}\t{count}\t{repeats}\t{SAMPLES}\t{p50:.3}", rows.len());
    };
    let repeats = if case == "first" { 128 } else { 4 };
    measure("select", repeats, &mut || {
        let start = Instant::now();
        for _ in 0..repeats {
            black_box(selected_for_trash(black_box(rows), black_box(paths)));
        }
        start.elapsed().as_nanos()
    });
    measure("remove", 1, &mut || {
        let mut copy = index.clone();
        let start = Instant::now();
        let changed = copy.remove_many(black_box(paths));
        black_box((&copy, changed));
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(changed, !expected.is_empty());
        assert!(copy.items.iter().eq(remaining.iter().copied()));
        elapsed
    });
}

fn reverse_batch(index: &HistoryIndex, case: &str, rows: &[HistoryItem]) {
    let paths: Vec<_> = rows.iter().rev().map(|row| row.path.clone()).collect();
    batch(index, case, &paths);
}

fn batch_cases(extended: bool) {
    println!("metric\trows\tcount\trepeats\tsamples\tp50_ns");
    let small = fixture(120);
    reverse_batch(&small, "last", &small.items[116..]);
    let mut index = fixture(1024);
    let rows = &index.items;
    reverse_batch(&index, "first", &rows[..4]);
    for count in [2, 4, 16, 32, 64, 65] {
        reverse_batch(&index, "last", &rows[rows.len() - count..]);
    }
    if extended {
        for count in [128, 256, 257, 512] {
            reverse_batch(&index, "last", &rows[rows.len() - count..]);
        }
        let mut mixed: Vec<_> = rows.iter().rev().take(65).map(|row| row.path.clone()).collect();
        mixed.push(mixed[0].clone());
        mixed.push("Captures/Missing.png".into());
        for path in mixed.iter_mut().step_by(3) {
            *path = Path::new("Captures//./").join(path.file_name().unwrap()).join(".");
        }
        let mut aliases = index.clone();
        for row in aliases.items.iter_mut().rev().step_by(5) {
            row.path.push("");
        }
        batch(&aliases, "aliases", &mixed);
    }
    let missing: Vec<_> = (9000..9004).map(|i| format!("Captures/Screen-{i}.png").into()).collect();
    batch(&index, "missing", &missing);
    reverse_batch(&index, "all", rows);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/Lumora 2026-11-15 at 04.{:02}.{:02}.png", i / 60, i % 60).into();
    }
    let spread = [37, 915, 637, 255].map(|i| index.items[i].path.clone());
    batch(&index, "spread", &spread);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/Screen.png").into();
    }
    reverse_batch(&index, "same_name", &index.items[1020..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}").into();
    }
    reverse_batch(&index, "short", &index.items[1020..]);
}

fn shared_endings(pass: u8) {
    println!("metric\trows\tcount\trepeats\tsamples\tp50_ns");
    let mut index = fixture(1024);
    reverse_batch(&index, "first", &index.items[..4]);
    reverse_batch(&index, "last", &index.items[1020..]);
    reverse_batch(&index, "last", &index.items[960..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        // Same time each day, with 28 days per synthetic month.
        let (year, month, day) = (2024 + i / 336, i / 28 % 12 + 1, i % 28 + 1);
        row.path = format!("Captures/Lumora {year}-{month:02}-{day:02} at 12.00.00.png").into();
    }
    for count in [4, 64, 256] {
        reverse_batch(&index, "daily", &index.items[1024 - count..]);
    }
    if pass >= 7 {
        // The first two requests share the day of the month, the rest do not.
        let mut dates: Vec<_> = index.items[960..].iter().map(|row| row.path.clone()).collect();
        dates.swap(1, 28);
        batch(&index, "cross_month", &dates);
    }
    let mut paths: Vec<_> = index.items.iter().step_by(16).map(|row| row.path.join(".")).collect();
    paths.push(paths[0].clone());
    paths.push("Captures/Lumora 2020-01-01 at 12.00.00.png".into());
    for row in index.items.iter_mut().step_by(5) {
        row.path.push("");
    }
    batch(&index, "daily_alias", &paths);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}-Screenshot.png").into();
    }
    reverse_batch(&index, "template", &index.items[960..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/Screen.png").into();
    }
    reverse_batch(&index, "same_name", &index.items[1020..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/Shared/Screen.png").into();
    }
    reverse_batch(&index, "fallback", &index.items[960..]);
    if pass >= 7 {
        let mut paths: Vec<_> = index.items.iter().rev().step_by(16).map(|row| row.path.clone()).collect();
        paths.push(paths[0].join("."));
        paths.push("Captures/9999/Shared/Screen.png".into());
        for row in index.items.iter_mut().step_by(5) {
            row.path = row.path.parent().unwrap().join("./Screen.png/");
        }
        batch(&index, "folder_alias", &paths);
        for (i, row) in index.items.iter_mut().enumerate() {
            row.path = format!("Captures/{i:04}/Shared/Images/Screen.png").into();
        }
        reverse_batch(&index, "deep", &index.items[960..]);
    }
    if pass >= 8 {
        folder_endings(&mut index);
    }
    if pass >= 9 {
        grouped_folders(index, pass);
    }
}

fn folder_endings(index: &mut HistoryIndex) {
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}-processed/Screen.png").into();
    }
    for count in [4, 64] {
        reverse_batch(index, "processed", &index.items[1024 - count..]);
    }
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}-processed/Shared/Images/Screen.png").into();
    }
    reverse_batch(index, "deep_processed", &index.items[960..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(16).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999-processed/Shared/Images/Screen.png".into());
    for (i, row) in index.items.iter_mut().enumerate().step_by(5) {
        row.path = format!("Captures/{i:04}-processed//Shared/./Images//Screen.png/.").into();
    }
    batch(index, "processed_alias", &paths);

    // The first two directories share the same day, the others do not.
    for (i, row) in index.items.iter_mut().enumerate() {
        let (year, month, day) = (2024 + i / 336, i / 28 % 12 + 1, i % 28 + 1);
        row.path = format!("Captures/{year}-{month:02}-{day:02}-processed/Screen.png").into();
    }
    let mut dates: Vec<_> = index.items[960..].iter().map(|row| row.path.clone()).collect();
    dates.swap(1, 28);
    batch(index, "folder_month", &dates);

    // Sixteen distinct requests per key share a folder but have distinct ancestors.
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/{:02}-processed/Shared/Screen.png", i % 4).into();
    }
    reverse_batch(index, "folder_collision", &index.items[960..]);
}

fn grouped_folders(mut index: HistoryIndex, pass: u8) {
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/set-{:02}/Screen.png", i % 4).into();
    }
    for count in [64, 256] {
        reverse_batch(&index, "grouped", &index.items[1024 - count..]);
    }
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}-processed/Archive/{:02}-export/Shared/Images/Screen.png", i % 4).into();
    }
    reverse_batch(&index, "grouped_deep", &index.items[960..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(17).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999-processed/Archive/03-export/Shared/Images/Screen.png".into());
    for (i, row) in index.items.iter_mut().enumerate().step_by(5) {
        row.path =
            format!("Captures/{i:04}-processed//Archive/./{:02}-export//Shared/Images/./Screen.png/.", i % 4).into();
    }
    batch(&index, "grouped_alias", &paths);

    // Unequal group widths and a second crowded layer exercise the limits.
    for (i, row) in index.items.iter_mut().enumerate() {
        let group = ["East", "West", "North", "South"][i % 4];
        row.path = format!("Captures/{i:04}/{group}/Screen.png").into();
    }
    reverse_batch(&index, "grouped_mixed", &index.items[960..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!("Captures/{i:04}/set-{:02}/day-{:02}/Screen.png", i / 4 % 4, i % 4).into();
    }
    reverse_batch(&index, "grouped_collision", &index.items[960..]);
    if pass >= 10 {
        nested_folders(index, pass);
    }
}

fn nested_folders(mut index: HistoryIndex, pass: u8) {
    // Reuse grouped_collision's paths. Five requests fit in the original
    // chains, while 256 exceed the limit in both repeated directories.
    for count in [5, 256] {
        reverse_batch(&index, "nested", &index.items[1024 - count..]);
    }
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}-processed/Archive/{:02}-processed/Shared/{:02}-processed/Images/Screen.png",
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "nested_deep", &index.items[960..]);

    for (i, row) in index.items.iter_mut().enumerate() {
        let region = ["East", "North", "South", "West"][i / 4 % 4];
        let group = ["May", "June", "July", "March"][i % 4];
        row.path = format!("Captures/{i:04}/{region}/Shared/{group}/Screen.png").into();
    }
    reverse_batch(&index, "nested_mixed", &index.items[960..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(17).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999/East/Shared/May/Screen.png".into());
    for row in index.items.iter_mut().step_by(5) {
        row.path = row.path.parent().unwrap().join("./Screen.png/");
    }
    batch(&index, "nested_alias", &paths);

    // Three crowded levels with a distinct fourth directory.
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path =
            format!("Captures/{i:04}/run-{:02}/set-{:02}/day-{:02}/Screen.png", i / 16 % 4, i / 4 % 4, i % 4).into();
    }
    reverse_batch(&index, "nested_collision", &index.items[960..]);
    if pass >= 11 {
        repeated_folders(index, pass);
    }
}

fn repeated_folders(mut index: HistoryIndex, pass: u8) {
    // Stride across runs so even the short selection varies at all three levels.
    let short: Vec<_> = index.items.iter().rev().step_by(17).take(5).map(|row| row.path.clone()).collect();
    batch(&index, "repeated", &short);
    reverse_batch(&index, "repeated", &index.items[768..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}-processed/Archive/{:02}-processed/Shared/{:02}-processed/{:02}-processed/Images/Screen.png",
            i / 16 % 4,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "repeated_deep", &index.items[960..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        let region = ["East", "North", "South", "West"][i / 16 % 4];
        let group = ["May", "June", "July", "March"][i / 4 % 4];
        row.path = format!("Captures/{i:04}/{region}/Shared/{group}/day-{:02}/Screen.png", i % 4).into();
    }
    reverse_batch(&index, "repeated_mixed", &index.items[960..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(17).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999/East/Shared/May/day-00/Screen.png".into());
    for row in index.items.iter_mut().step_by(5) {
        row.path = row.path.parent().unwrap().join("./Screen.png/");
    }
    batch(&index, "repeated_alias", &paths);
    // Four crowded levels with a distinct fifth directory.
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}/zone-{:02}/run-{:02}/set-{:02}/day-{:02}/Screen.png",
            i / 64 % 4,
            i / 16 % 4,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "repeated_collision", &index.items[768..]);
    if pass >= 12 {
        layered_folders(index, pass);
    }
}

fn layered_folders(mut index: HistoryIndex, pass: u8) {
    // Stride across zones so all four levels vary even for small selections.
    for (count, stride) in [(5, 85), (64, 13)] {
        let paths: Vec<_> = index.items.iter().rev().step_by(stride).take(count).map(|row| row.path.clone()).collect();
        batch(&index, "layered", &paths);
    }
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}-processed/Archive/{:02}-processed/{:02}-processed/Shared/{:02}-processed/{:02}-processed/Images/Screen.png",
            i / 64 % 4,
            i / 16 % 4,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "layered_deep", &index.items[768..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        let region = ["East", "North", "South", "West"][i / 16 % 4];
        let group = ["May", "June", "July", "March"][i % 4];
        row.path =
            format!("Captures/{i:04}/zone-{:02}/{region}/Shared/set-{:02}/{group}/Screen.png", i / 64 % 4, i / 4 % 4)
                .into();
    }
    reverse_batch(&index, "layered_mixed", &index.items[768..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(17).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999/zone-00/East/Shared/set-00/May/Screen.png".into());
    for row in index.items.iter_mut().step_by(5) {
        row.path = row.path.parent().unwrap().join("./Screen.png/");
    }
    batch(&index, "layered_alias", &paths);
    // The distinct sixth directory was beyond the AF12 retry budget.
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}/zone-{:02}/part-{:02}/run-{:02}/set-{:02}/day-{:02}/Screen.png",
            i / 128 % 2,
            i / 64 % 2,
            i / 16 % 4,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "layered_collision", &index.items[768..]);
    if pass >= 13 {
        tiered_folders(index, pass);
    }
}

fn tiered_folders(mut index: HistoryIndex, pass: u8) {
    // Keep every repeated level in play even for the five-request batch.
    for (count, stride) in [(5, 51), (64, 13)] {
        let paths: Vec<_> = index.items.iter().rev().step_by(stride).take(count).map(|row| row.path.clone()).collect();
        batch(&index, "tiered", &paths);
    }
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}-processed/Archive/{:02}-processed/{:02}-processed/Shared/{:02}-processed/{:02}-processed/{:02}-processed/Images/Screen.png",
            i / 128 % 2,
            i / 64 % 2,
            i / 16 % 4,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "tiered_deep", &index.items[768..]);
    for (i, row) in index.items.iter_mut().enumerate() {
        let region = ["East", "North"][i / 64 % 2];
        let group = ["May", "June", "July", "March"][i % 4];
        row.path = format!(
            "Captures/{i:04}/zone-{:02}/{region}/Shared/run-{:02}/set-{:02}/{group}/Screen.png",
            i / 128 % 2,
            i / 16 % 4,
            i / 4 % 4
        )
        .into();
    }
    reverse_batch(&index, "tiered_mixed", &index.items[768..]);
    let mut paths: Vec<_> = index.items.iter().rev().step_by(17).map(|row| row.path.clone()).collect();
    paths.push(paths[0].join("."));
    paths.push("Captures/9999/zone-00/East/Shared/run-00/set-00/May/Screen.png".into());
    for row in index.items.iter_mut().step_by(5) {
        row.path = row.path.parent().unwrap().join("./Screen.png/");
    }
    batch(&index, "tiered_alias", &paths);
    // The distinct seventh directory was beyond the AF13 retry budget.
    for (i, row) in index.items.iter_mut().enumerate() {
        row.path = format!(
            "Captures/{i:04}/area-{:02}/zone-{:02}/part-{:02}/run-{:02}/set-{:02}/day-{:02}/Screen.png",
            i / 128 % 2,
            i / 64 % 2,
            i / 32 % 2,
            i / 16 % 2,
            i / 4 % 4,
            i % 4
        )
        .into();
    }
    reverse_batch(&index, "tiered_collision", &index.items[768..]);
    if pass >= 14 {
        let paths: Vec<_> = index.items.iter().rev().step_by(51).take(5).map(|row| row.path.clone()).collect();
        batch(&index, "tiered_collision", &paths);
        // The seventh collision exhausts the AF14 retry budget.
        for (i, row) in index.items.iter_mut().enumerate() {
            let suffix = row.path.strip_prefix(format!("Captures/{i:04}")).unwrap();
            row.path = PathBuf::from(format!("Captures/{i:04}/region-{:02}", i % 3)).join(suffix);
        }
        reverse_batch(&index, "tiered_limit", &index.items[768..]);
    }
    if pass >= 15 {
        // The distinct directory is now ninth. Both builds must fall back.
        for (i, row) in index.items.iter_mut().enumerate() {
            let suffix = row.path.strip_prefix(format!("Captures/{i:04}")).unwrap();
            row.path = PathBuf::from(format!("Captures/{i:04}/band-{:02}", i / 3 % 2)).join(suffix);
        }
        reverse_batch(&index, "tiered_overflow", &index.items[768..]);
    }
}

// Keep the old age predicate here too, independent of the current cutoff.
fn previous_count(rows: &[HistoryItem], now: u64, retention: Retention) -> usize {
    let Some(days) = retention.days() else { return 0 };
    let max_age = days * 86_400;
    let expired: Vec<_> = rows.iter().filter(|i| now.saturating_sub(i.created_at) > max_age).collect();
    expired.len()
}

fn banner(index: &HistoryIndex) {
    const REPEATS: usize = 256;
    let rows = &index.items;
    paired("count", rows.len(), rows.len() / 2, REPEATS, |current| {
        let mut sum = 0;
        let start = Instant::now();
        for _ in 0..REPEATS {
            let (items, now, retention) = (black_box(rows), black_box(NOW), black_box(Retention::Days30));
            sum += black_box(if current {
                expired_count_sorted(items, now, retention)
            } else {
                previous_count(items, now, retention)
            });
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(sum, REPEATS * rows.len() / 2);
        elapsed
    });
}

fn main() {
    for pass in (6..=15).rev() {
        let flag = format!("--batch-{pass}");
        if std::env::args().any(|arg| arg == flag) {
            return shared_endings(pass);
        }
    }
    let extended = std::env::args().any(|arg| arg == "--batch-5");
    if extended || std::env::args().any(|arg| arg == "--batch") {
        return batch_cases(extended);
    }
    println!("metric\trows\tcount\tpair\tstrategy\trepeats\tsamples\tp50_ns");
    if std::env::args().any(|arg| arg == "--single") {
        return single_cases();
    }
    selected(&fixture(120), 120);
    let index = fixture(1024);
    for count in [1, 4, 1024] {
        selected(&index, count);
    }
    banner(&index);
}
