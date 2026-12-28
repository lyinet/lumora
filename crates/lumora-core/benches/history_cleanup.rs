//! Synthetic history cleanup. No file probes, Trash calls, index I/O or UI.
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use lumora_core::history::{
    expired_count_sorted, selected_for_trash, FileMeta, HistoryIndex, HistoryItem, ItemKind, Retention,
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
                changed |= copy.remove(path);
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
    println!("metric\trows\tcount\tpair\tstrategy\trepeats\tsamples\tp50_ns");
    selected(&fixture(120), 120);
    let index = fixture(1024);
    for count in [1, 4, 1024] {
        selected(&index, count);
    }
    banner(&index);
}
