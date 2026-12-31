//! Short, paired comparison within this build. No real captures are read.
//! Use --queue-4 through --queue-12 on both revisions for selection only, optionally with --reverse.
use std::collections::HashSet;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumora_core::export::{selected_sources, ExportQueue, ExportSource};
use lumora_core::history::{FileMeta, HistoryItem, ItemKind};

const ROWS: usize = 1024;
const SAMPLES: usize = 5;

fn measure(metric: &str, mut run: impl FnMut(bool) -> u128) {
    for pair in 1..=3 {
        // Interleave at the sample level as well as flipping the initial
        // order across pairs. This limits drift from storage sync latency.
        let mut samples = [[0; SAMPLES]; 2];
        for iteration in 0..=SAMPLES {
            let first = (iteration + pair) % 2 == 0;
            for batch in [first, !first] {
                let elapsed = run(batch);
                if iteration > 0 {
                    samples[usize::from(batch)][iteration - 1] = elapsed;
                }
            }
        }
        for (mode, mut times) in ["single", "batch"].into_iter().zip(samples) {
            times.sort_unstable();
            let micros = |index: usize| times[index] as f64 / 1000.0;
            println!("{pair}\t{mode}\t{metric}\t{SAMPLES}\t{:.3}\t{:.3}", micros(SAMPLES / 2), micros(SAMPLES - 1));
        }
    }
}

fn history(unique: bool) -> Vec<HistoryItem> {
    (0..ROWS)
        .map(|i| {
            let path = if unique {
                PathBuf::from(format!("Captures/截圖 {i:05}.PNG"))
            } else {
                PathBuf::from(format!("Captures/{i:05}/Screenshot.png"))
            };
            HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: 8192, modified: 2, created: 1 })
        })
        .collect()
}

fn selection(count: usize) {
    let items = history(false);
    let paths: Vec<_> = items.iter().skip(ROWS / count - 1).step_by(ROWS / count).map(|i| i.path.clone()).collect();
    let expected: Vec<_> =
        items.iter().skip(ROWS / count - 1).step_by(ROWS / count).filter_map(ExportSource::from_item).collect();
    measure(&format!("select_{count}_of_{ROWS}"), |batch| {
        // The history view already holds the set. Prepare equivalent inputs
        // before the timer, and compare the full output in history order.
        let selected: HashSet<_> = paths.iter().cloned().collect();
        let start = Instant::now();
        let actual = if batch {
            selected_sources(black_box(&items), black_box(selected))
        } else {
            black_box(&paths)
                .iter()
                .filter_map(|path| items.iter().find(|item| &item.path == path).and_then(ExportSource::from_item))
                .collect()
        };
        let ns = start.elapsed().as_nanos();
        assert_eq!(actual, expected);
        ns
    });
}

// Time the History action directly. The view already owns its selection.
// Keep setup and full snapshot comparisons outside the timed interval.
fn selection_cases(rounds: usize, reverse: bool) {
    const N: usize = 21;
    let repeated = history(false);
    let unique = history(true);
    // Same file name, but most directories are longer than the selected one.
    let mut mixed = repeated.clone();
    for (i, item) in mixed.iter_mut().enumerate() {
        item.path = format!("Captures/{i:0width$}/Screenshot.png", width = 5 + i % 11).into();
    }
    let mut cases = vec![
        ("first", &repeated, 1, 1),
        ("last", &repeated, ROWS, 1),
        ("mixed_last", &mixed, ROWS, 1),
        ("sparse", &repeated, ROWS, 16),
        ("partial", &repeated, ROWS, 128),
        ("all", &repeated, ROWS, ROWS),
        ("unique_last", &unique, ROWS, 1),
        ("unique_partial", &unique, ROWS, 128),
        ("unique_all", &unique, ROWS, ROWS),
    ];
    let mut collisions;
    if rounds >= 5 {
        collisions = repeated.clone();
        for (i, item) in collisions.iter_mut().enumerate() {
            item.path = format!("Captures/{i:05}/Shared/Screenshot.png").into();
        }
        cases.extend([
            ("pair", &repeated, ROWS, 2),
            ("prefix", &repeated, 128, 128),
            ("quarter", &repeated, ROWS, ROWS / 4),
            ("half", &repeated, ROWS, ROWS / 2),
            ("mixed_partial", &mixed, ROWS, 128),
            ("unique_sparse", &unique, ROWS, 16),
            ("collision", &collisions, ROWS, 128),
        ]);
        if rounds >= 6 {
            cases.push(("nested_sparse", &collisions, ROWS, 16));
        }
    }
    let (mut grouped_alias, mut grouped_width, mut grouped_collision);
    let (mut width_alias, mut width_collision);
    let (mut trailing, mut dotted, mut parents);
    let (mut daily, mut aliases, mut template, mut deep, mut varied);
    let (mut archive, mut deep_alias, mut short_folder, mut deep_mixed, mut deep_collision);
    let (mut crowded, mut groups, mut masked, small, edge, medium);
    if rounds >= 6 {
        daily = repeated.clone();
        template = repeated.clone();
        deep = repeated.clone();
        varied = repeated.clone();
        for i in 0..ROWS {
            // Same capture time each day, with 28 days per synthetic month.
            let (year, month, day) = (2024 + i / 336, i / 28 % 12 + 1, i % 28 + 1);
            daily[i].path = format!("Captures/Lumora {year}-{month:02}-{day:02} at 12.00.00.png").into();
            template[i].path = format!("Captures/{i:04}-Screenshot.png").into();
            deep[i].path = format!("Captures/{i:05}/Shared/Images/Screenshot.png").into();
            if i % 8 != 7 {
                varied[i].path = format!("Other/{i:04}/Capture-{i}.png").into();
            }
        }
        aliases = daily.clone();
        for item in aliases.iter_mut().step_by(5) {
            item.path.push(".");
        }
        cases.extend([
            ("daily_sparse", &daily, ROWS, 16),
            ("daily_partial", &daily, ROWS, 128),
            ("daily_alias", &aliases, ROWS, 128),
            ("template", &template, ROWS, 128),
            ("deep", &deep, ROWS, 128),
            ("varied", &varied, ROWS, 128),
        ]);
        if rounds >= 7 {
            archive = repeated.clone();
            deep_alias = repeated.clone();
            short_folder = repeated.clone();
            deep_mixed = deep.clone();
            deep_collision = deep.clone();
            for i in 0..ROWS {
                archive[i].path = format!("Captures/{i:05}/Archive/Media/Raw/Images/Screenshot.png").into();
                deep_alias[i].path = format!("Captures/{i:05}//Shared/./Images//Screenshot.png/.").into();
                short_folder[i].path = format!("Captures/{i:03x}/Shared/Images/Screenshot.png").into();
                deep_collision[i].path = format!("Captures/{i:05}-processed/Shared/Images/Screenshot.png").into();
                if i % 8 != 7 {
                    deep_mixed[i].path = format!("Other/{i:04}/Capture-{i}.png").into();
                }
            }
            cases.extend([
                ("deep_pair", &deep, ROWS, 2),
                ("deep_sparse", &deep, ROWS, 16),
                ("deep_alias", &deep_alias, ROWS, 128),
                ("deep_mixed", &deep_mixed, ROWS, 128),
                ("archive", &archive, ROWS, 128),
                ("short_folder", &short_folder, ROWS, 128),
                ("deep_collision", &deep_collision, ROWS, 128),
            ]);
            if rounds >= 8 {
                small = repeated[..16].to_vec();
                edge = repeated[..32].to_vec();
                medium = repeated[..64].to_vec();
                crowded = repeated.clone();
                groups = repeated.clone();
                masked = repeated.clone();
                // Every other row yields two or eight directory names. In
                // masked_half the names differ, but their eight-byte tails repeat.
                for (i, item) in crowded.iter_mut().enumerate() {
                    item.path = format!("Captures/{i:05}/{:02}/Shared/Images/Screenshot.png", i % 4).into();
                    masked[i].path = format!("Captures/{i:05}-station-{:02}/Screenshot.png", i % 8).into();
                    groups[i].path = format!("Captures/{i:05}/{:02}/Screenshot.png", i % 16).into();
                }
                cases.extend([
                    ("small_half", &small, 16, 8),
                    ("edge_half", &edge, 32, 16),
                    ("medium_half", &medium, 64, 32),
                    ("above_quarter", &repeated, 3 * (ROWS / 4 + 1), ROWS / 4 + 1),
                    ("third", &repeated, ROWS - 1, ROWS / 3),
                    ("unique_half", &unique, ROWS, ROWS / 2),
                    ("mixed_half", &mixed, ROWS, ROWS / 2),
                    ("daily_half", &daily, ROWS, ROWS / 2),
                    ("deep_half", &deep, ROWS, ROWS / 2),
                    ("alias_half", &deep_alias, ROWS, ROWS / 2),
                    ("shifted_half", &deep_collision, ROWS, ROWS / 2),
                    ("masked_half", &masked, ROWS, ROWS / 2),
                    ("groups_half", &groups, ROWS, ROWS / 2),
                    ("crowded_half", &crowded, ROWS, ROWS / 2),
                    ("prefix_half", &repeated, ROWS / 2, ROWS / 2),
                    ("offset_half", &repeated, ROWS / 2 + 1, ROWS / 2),
                    ("tail_half", &repeated, ROWS, ROWS / 2),
                    ("above_half", &repeated, ROWS, ROWS / 2 + 1),
                ]);
                if rounds >= 9 {
                    const DENSE: usize = ROWS * 3 / 4;
                    cases.extend([
                        ("three_quarters", &repeated, ROWS, DENSE),
                        ("spread_dense", &repeated, ROWS, DENSE),
                        ("offset_dense", &repeated, DENSE + 1, DENSE),
                        ("prefix_dense", &repeated, DENSE, DENSE),
                        ("seven_eighths", &repeated, ROWS, ROWS * 7 / 8),
                        ("except_first", &repeated, ROWS, ROWS - 1),
                        ("late_gap", &repeated, ROWS, ROWS - 1),
                        ("unique_dense", &unique, ROWS, DENSE),
                        ("mixed_dense", &mixed, ROWS, DENSE),
                        ("mixed_except_first", &mixed, ROWS, ROWS - 1),
                        ("daily_dense", &daily, ROWS, DENSE),
                        ("deep_dense", &deep, ROWS, DENSE),
                        ("alias_dense", &deep_alias, ROWS, DENSE),
                        ("groups_dense", &groups, ROWS, DENSE),
                        ("crowded_dense", &crowded, ROWS, DENSE),
                        ("medium_dense", &medium, 64, 48),
                        ("short_dense", &short_folder, ROWS, DENSE),
                        ("shifted_dense", &deep_collision, ROWS, DENSE),
                    ]);
                    if rounds >= 10 {
                        cases.extend([
                            ("prefix_64", &repeated, 64, 64),
                            ("prefix_65", &repeated, 65, 65),
                            ("prefix_quarter", &repeated, ROWS / 4, ROWS / 4),
                            ("middle_gap", &repeated, ROWS, ROWS - 1),
                            ("unique_prefix", &unique, ROWS / 2, ROWS / 2),
                            ("mixed_all", &mixed, ROWS, ROWS),
                            ("daily_all", &daily, ROWS, ROWS),
                            ("deep_all", &deep, ROWS, ROWS),
                            ("alias_all", &deep_alias, ROWS, ROWS),
                            ("short_all", &short_folder, ROWS, ROWS),
                            ("shifted_all", &deep_collision, ROWS, ROWS),
                            ("groups_all", &groups, ROWS, ROWS),
                            ("crowded_all", &crowded, ROWS, ROWS),
                        ]);
                    }
                }
                if rounds >= 11 {
                    trailing = unique.clone();
                    dotted = deep.clone();
                    parents = deep.clone();
                    for i in 0..ROWS {
                        trailing[i].path.push(".");
                        // An unselected row shares the directory key with the next
                        // request. A leading dot or a parent must keep them distinct.
                        let prefix = if i % 2 == 0 { "./" } else { "" };
                        let middle = if i % 2 == 0 { "skip/../" } else { "" };
                        dotted[i].path = format!("{prefix}Captures/{:05}/Shared/Images/Screenshot.png", i / 2).into();
                        parents[i].path = format!("Captures/{middle}{:05}/Shared/Images/Screenshot.png", i / 2).into();
                    }
                    cases.extend([
                        ("filename_alias", &trailing, ROWS, ROWS),
                        ("date_alias", &aliases, ROWS, ROWS),
                        ("request_alias", &deep, ROWS, ROWS),
                        ("both_alias", &deep_alias, ROWS, ROWS),
                        ("leading_dot_miss", &dotted, ROWS, ROWS / 2),
                        ("parent_miss", &parents, ROWS, ROWS / 2),
                    ]);
                }
                if rounds >= 12 {
                    grouped_alias = repeated.clone();
                    grouped_width = repeated.clone();
                    grouped_collision = repeated.clone();
                    for i in 0..ROWS {
                        let group = i % 4;
                        grouped_alias[i].path =
                            format!("Captures/{i:05}//{group:02}/./Shared//Screenshot.png/.").into();
                        let width = 2 + i % 3;
                        grouped_width[i].path = format!("Captures/{i:05}/{group:0width$}/Screenshot.png").into();
                        grouped_collision[i].path = format!("Captures/{i:05}/Fixed/{group:02}/Screenshot.png").into();
                    }
                    cases.extend([
                        ("groups_alias", &grouped_alias, ROWS, ROWS),
                        ("groups_width", &grouped_width, ROWS, ROWS),
                        ("groups_collision", &grouped_collision, ROWS, ROWS),
                        ("groups_quarter", &groups, ROWS, ROWS / 4),
                    ]);
                    if rounds == 13 {
                        width_alias = repeated.clone();
                        width_collision = repeated.clone();
                        for i in 0..ROWS {
                            let group = format!("{:0width$}", i % 4, width = 2 + i % 3);
                            width_alias[i].path = format!("Captures/{i:05}//{group}/./Shared//Screenshot.png/.").into();
                            width_collision[i].path = format!("Captures/{i:05}/Fixed/{group}/Screenshot.png").into();
                        }
                        // Keep the short pass focused on varying group widths and controls.
                        cases.retain(|c| {
                            matches!(
                                c.0,
                                "sparse"
                                    | "all"
                                    | "mixed_all"
                                    | "unique_all"
                                    | "daily_all"
                                    | "deep_all"
                                    | "masked_half"
                                    | "crowded_half"
                                    | "groups_half"
                                    | "groups_all"
                                    | "groups_alias"
                                    | "groups_width"
                                    | "groups_collision"
                            )
                        });
                        cases.extend([
                            ("groups_width_half", &grouped_width, ROWS, ROWS / 2),
                            ("groups_width_alias", &width_alias, ROWS, ROWS),
                            ("groups_width_collision", &width_collision, ROWS, ROWS),
                        ]);
                    }
                }
            }
        }
    }
    if reverse {
        cases.reverse();
    }
    println!("round\tmetric\tselected\tsamples\tp50_us\tp95_us");
    for round in 1..=rounds {
        for &(metric, items, end, count) in &cases {
            // At exactly half density, tail_half takes a contiguous
            // block while half takes alternate rows.
            let stride = if metric == "tail_half" { 1 } else { end / count };
            let start = end - count * stride;
            let expected: Vec<_> = items[..end]
                .iter()
                .enumerate()
                .filter(|(i, _)| match metric {
                    "spread_dense" => i % 4 != 0,
                    "middle_gap" => *i != end / 2,
                    "late_gap" => *i != end - 2,
                    _ => *i >= start && (end - i - 1) % stride == 0,
                })
                .filter_map(|(_, item)| ExportSource::from_item(item))
                .collect();
            assert_eq!(expected.len(), count);
            let requests: Vec<PathBuf> = expected
                .iter()
                .map(|s| match metric {
                    "daily_alias" | "deep_alias" | "alias_half" | "alias_dense" | "alias_all" | "filename_alias"
                    | "date_alias" | "groups_alias" | "groups_width_alias" => s.path().components().collect(),
                    "request_alias" | "both_alias" => s.path().components().collect::<PathBuf>().join("."),
                    _ => s.path().to_owned(),
                })
                .collect();
            let sample = || {
                let selected: HashSet<_> = requests.iter().cloned().collect();
                assert_eq!(selected.len(), count);
                let start = Instant::now();
                let actual = selected_sources(black_box(items), black_box(selected));
                let ns = start.elapsed().as_nanos();
                assert_eq!(actual, expected);
                for (source, row) in actual.iter().zip(&expected) {
                    assert_eq!(source.path().as_os_str(), row.path().as_os_str());
                }
                ns
            };
            for _ in 0..3 {
                sample();
            }
            let mut times: [_; N] = std::array::from_fn(|_| sample());
            times.sort_unstable();
            let us = |i: usize| times[i] as f64 / 1000.0;
            println!("{round}\t{metric}\t{count}\t{N}\t{:.3}\t{:.3}", us(N / 2), us((N * 95).div_ceil(100) - 1));
        }
    }
}

fn copies(root: &Path, collide: bool, files: usize, size: usize, metric: &str) {
    let mut sources = Vec::new();
    let mut outputs = Vec::new();
    let out = root.join("out");
    for i in 0..files {
        let parent = root.join(i.to_string());
        fs::create_dir_all(&parent).unwrap();
        let name = if collide { "Screenshot.png".to_owned() } else { format!("Screenshot-{i}.png") };
        let path = parent.join(&name);
        let data = vec![i as u8; size];
        fs::write(&path, &data).unwrap();
        let meta = FileMeta::of(&path).unwrap();
        sources.push(ExportSource::from_item(&HistoryItem::new(path, ItemKind::Screenshot, meta)).unwrap());
        let output = if collide && i > 0 { format!("Screenshot ({}).png", i + 1) } else { name };
        outputs.push((out.join(output), data));
    }
    measure(metric, |batch| {
        fs::create_dir(&out).unwrap();
        let mut queue = ExportQueue::default();
        let inputs = sources.clone();
        let start = Instant::now();
        if batch {
            queue.enqueue(out.clone(), inputs);
        } else {
            for source in inputs {
                queue.enqueue(out.clone(), vec![source]);
            }
        }
        while let Some(work) = queue.start_next() {
            queue.finish(work.run(|| {}));
        }
        let ns = start.elapsed().as_nanos();
        assert_eq!(queue.saved(), files);
        let manifests = if batch { 1 } else { files };
        assert_eq!(fs::read_dir(&out).unwrap().count(), files + manifests);
        for (path, data) in &outputs {
            assert_eq!(&fs::read(path).unwrap(), data);
        }
        fs::remove_dir_all(&out).unwrap();
        ns
    });
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    for rounds in (4..=13).rev() {
        let flag = format!("--queue-{rounds}");
        if args.contains(&flag) {
            return selection_cases(rounds, args.iter().any(|arg| arg == "--reverse"));
        }
    }
    let root = std::env::temp_dir().join(format!("lumora-export-bench-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    println!("pair\tmode\tmetric\tsamples\tp50_us\tmax_us");
    for count in [1, 128, ROWS] {
        selection(count);
    }
    copies(&root, false, 8, 8192, "copy_8_unique");
    copies(&root, true, 8, 8192, "copy_8_same_name");
    copies(&root, false, 32, 256, "copy_32_tiny");
    fs::remove_dir_all(root).unwrap();
}
