//! Per-key selection bookkeeping on synthetic history rows, without AppKit.
use std::collections::HashSet;
use std::hint::black_box;
use std::rc::Rc;
use std::time::Instant;

use lumora_core::history::{FileMeta, Filter, HistoryItem, HistorySearch, ItemKind};

const SAMPLES: usize = 7;
const PRESSES: usize = 64;

fn run(rows: usize, index: usize, metric: &str) {
    let items = (0..rows)
        .map(|i| {
            HistoryItem::new(
                format!("Captures/Screen-{i:04}.png").into(),
                ItemKind::Screenshot,
                FileMeta { len: 8192, created: 1, modified: 2 },
            )
        })
        .collect();
    let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
    let sparse = metric == "sparse";
    if sparse {
        search.set_selected(index, true);
    } else {
        search.set_all_selected(true);
    }
    let mut previous: HashSet<_> = search.selected().clone();
    let path = search.get(index).unwrap().path.clone();

    for pair in 1..=3 {
        let mut times = [[0u128; SAMPLES]; 2];
        for sample in 0..=SAMPLES {
            let first = (pair + sample) % 2 == 0;
            for counted in [first, !first] {
                let mut answers = [false; PRESSES];
                let start = Instant::now();
                for (press, result) in answers.iter_mut().enumerate() {
                    let checked = press % 2 != 0;
                    *result = if counted {
                        search.set_selected(black_box(index), checked);
                        black_box(&search).all_selected()
                    } else {
                        // Previous checkbox target cloned its path on both
                        // transitions, then checked every row up to the first miss.
                        let path = black_box(&path).clone();
                        if checked {
                            previous.insert(path);
                        } else {
                            previous.remove(&path);
                        }
                        !search.is_empty()
                            && !previous.is_empty()
                            && black_box(&search).iter().all(|item| previous.contains(&item.path))
                    };
                }
                let elapsed = start.elapsed().as_nanos();
                for (press, answer) in answers.iter().enumerate() {
                    assert_eq!(*answer, !sparse && press % 2 != 0);
                }
                assert_eq!(search.selected(), &previous);
                assert_eq!(previous.len(), if sparse { 1 } else { rows });
                if sample > 0 {
                    times[usize::from(counted)][sample - 1] = elapsed;
                }
            }
        }
        for (mode, mut samples) in ["scan", "count"].into_iter().zip(times) {
            samples.sort_unstable();
            let ns = |i: usize| samples[i] as f64 / PRESSES as f64;
            println!(
                "{pair}\t{mode}\t{metric}\t{rows}\t{PRESSES}\t{SAMPLES}\t{:.3}\t{:.3}",
                ns(SAMPLES / 2),
                ns(SAMPLES - 1)
            );
        }
    }
}

fn main() {
    println!("pair\tmode\tmetric\trows\tpresses\tsamples\tp50_ns_per_press\tmax_ns_per_press");
    run(1024, 1023, "sparse");
    run(120, 0, "first");
    run(120, 119, "last");
    run(1024, 1023, "last");
}
