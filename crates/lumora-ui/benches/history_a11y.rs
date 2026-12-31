//! cargo bench --locked -j 1 -p lumora-ui --bench history_a11y
//! Model the native thumbnail and open button strings with Box<str>.
//! The built-in A is the uncached third pass. See docs/performance.md for BC4 vs BC5.
//! Include initial copies and the first selection in the two page cases.
//! The warm cases measure preparing text for the accessibility setter.
// This benchmark uses a subset of thumbnail and action labels, excluding tile metadata.
#[allow(dead_code, unused_imports)]
#[path = "../src/history_labels.rs"]
mod history_labels;

use std::hint::black_box;
use std::time::Instant;

use history_labels::{HistoryLabels, HistoryTip, HistoryTips, ThumbnailLabels};
use lumora_core::history::{FileMeta, HistoryItem, ItemKind};
use lumora_core::i18n::{language, set_language, tr, Language, Msg};

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Page,
    FirstSelectAll,
    SelectAll,
    Toggle,
}

type Tile = ThumbnailLabels<Box<str>>;

fn open_tip(item: &HistoryItem) -> &'static str {
    tr(if item.is_editable() { Msg::HistoryReopen } else { Msg::HistoryPlay })
}

fn page<const CACHED: bool>(rows: &[HistoryItem], first_select_all: bool, mut emit: impl FnMut(&str)) -> Vec<Tile> {
    let lang = language();
    let mut labels = HistoryLabels::new(lang);
    let mut tips = CACHED.then(|| HistoryTips::new(lang));
    let mut previous = Vec::with_capacity(if CACHED { 0 } else { rows.len() });
    let mut tiles = Vec::with_capacity(if CACHED { rows.len() } else { 0 });
    for (i, item) in rows.iter().enumerate() {
        let name = item.file_name_lossy();
        let selected = !first_select_all && i % 2 == 0;
        if let Some(tips) = &mut tips {
            let open = if item.is_editable() { &mut tips.reopen } else { &mut tips.play };
            emit(labels.plain(&mut tips.select, &name));
            let tile = Tile::new(lang, Box::<str>::from(labels.plain(open, &name)));
            emit(&tile.for_state(lang, selected, || labels.action(open.text, &name, selected).into()));
            emit(&tile.plain);
            tiles.push(tile);
        } else {
            let open = open_tip(item);
            emit(labels.action(tr(Msg::HistorySelectItem), &name, false));
            // BC prepared the current state and an independent plain label.
            let thumb = Box::<str>::from(labels.action(open, &name, selected));
            let button = Box::<str>::from(labels.action(open, &name, false));
            emit(&thumb);
            emit(&button);
            previous.push((thumb, button));
        }
        let mut button = |msg, tip: fn(&mut HistoryTips) -> &mut HistoryTip| {
            emit(match &mut tips {
                Some(tips) => labels.plain(tip(tips), &name),
                None => labels.action(tr(msg), &name, false),
            });
        };
        button(Msg::Copy, |t| &mut t.copy);
        if item.kind != ItemKind::Document {
            button(Msg::ShareLocal, |t| &mut t.share);
        }
        button(Msg::HistoryShowInFinder, |t| &mut t.show);
        if item.kind == ItemKind::Recording {
            button(Msg::HistoryTrim, |t| &mut t.trim);
        }
        button(Msg::HistoryMoveToTrash, |t| &mut t.trash);
    }
    if first_select_all {
        // Start with an unselected grid and charge each side for the first
        // new owned label. The warm cases below reuse the resulting tiles.
        let lang = language();
        let mut labels = HistoryLabels::new(lang);
        for (i, item) in rows.iter().enumerate() {
            if CACHED {
                emit(&tiles[i].for_state(lang, true, || labels.thumbnail(item, true).into()));
            } else {
                previous[i].0 = labels.action(open_tip(item), &item.file_name_lossy(), true).into();
                emit(&previous[i].0);
            }
        }
    }
    black_box(previous);
    tiles
}

fn batch<const CACHED: bool>(case: Case, rows: &[HistoryItem], tiles: &[Tile], mut emit: impl FnMut(&str)) {
    match case {
        Case::Page | Case::FirstSelectAll => {
            black_box(page::<CACHED>(rows, case == Case::FirstSelectAll, emit));
        }
        Case::SelectAll => {
            // All 120 rows change from unselected to selected.
            let lang = language();
            let mut labels = HistoryLabels::new(lang);
            for (i, item) in rows.iter().enumerate() {
                if CACHED {
                    emit(&tiles[i].for_state(lang, true, || labels.thumbnail(item, true).into()));
                } else {
                    emit(labels.action(open_tip(item), &item.file_name_lossy(), true));
                }
            }
        }
        Case::Toggle => {
            for i in 0..64 {
                let selected = i % 2 == 0;
                let item = rows.last().unwrap();
                if CACHED {
                    let lang = language();
                    emit(
                        &tiles
                            .last()
                            .unwrap()
                            .for_state(lang, selected, || HistoryLabels::new(lang).thumbnail(item, selected).into()),
                    );
                } else {
                    let mut labels = HistoryLabels::new(language());
                    emit(labels.action(open_tip(item), &item.file_name_lossy(), selected));
                }
            }
        }
    }
}

fn measure<const CACHED: bool>(case: Case, rows: &[HistoryItem], tiles: &[Tile]) -> f64 {
    // Amortise the clock on short, already-built selection updates.
    let repeats = if matches!(case, Case::Page | Case::FirstSelectAll) { 1 } else { 16 };
    let start = Instant::now();
    for _ in 0..repeats {
        batch::<CACHED>(case, black_box(rows), black_box(tiles), |text| {
            black_box(text);
        });
    }
    start.elapsed().as_secs_f64() * 1e6 / f64::from(repeats)
}

fn main() {
    let bench = std::env::args().any(|arg| arg == "--bench");
    let (rounds, samples) = if bench { (5, 21) } else { (1, 1) };
    let rows: Vec<_> = (0..120)
        .map(|i| {
            let (kind, ext) = match i % 3 {
                0 => (ItemKind::Screenshot, "png"),
                1 => (ItemKind::Document, "lumora"),
                _ => (ItemKind::Recording, "mov"),
            };
            HistoryItem::new(
                format!("Captures/畫面-{{1}}-{i:04}.{ext}").into(),
                kind,
                FileMeta { len: 8192, created: 1, modified: 2 },
            )
        })
        .collect();
    println!("round\torder\tlang\tcase\tlabels\tmode\tsamples\tp50_us\tp95_us");
    for lang in Language::ALL {
        set_language(lang);
        let tiles = page::<true>(&rows, true, |_| {});
        // Clear the selection once. Both states must now be available on each tile.
        for tile in &tiles {
            for state in [true, false] {
                let _label = tile.for_state(lang, state, || panic!("unprimed selection cache"));
            }
        }
        for (case, name, count) in [
            (Case::Page, "page", 840),
            (Case::FirstSelectAll, "page_select_all", 960),
            (Case::SelectAll, "select_all", 120),
            (Case::Toggle, "toggle", 64),
        ] {
            let mut expected = Vec::new();
            batch::<false>(case, &rows, &tiles, |text| expected.push(text.to_owned()));
            assert_eq!(expected.len(), count);
            let mut iter = expected.iter();
            batch::<true>(case, &rows, &tiles, |text| assert_eq!(iter.next().unwrap(), text));
            assert!(iter.next().is_none());

            for round in 1..=rounds {
                for order in ["AB", "BA"] {
                    // Keep the two observations adjacent even on a busy host.
                    let mut times = [Vec::with_capacity(samples), Vec::with_capacity(samples)];
                    for i in 0..samples + 3 {
                        for (mode, series) in order.chars().zip(&mut times) {
                            let elapsed = if mode == 'A' {
                                measure::<false>(case, &rows, &tiles)
                            } else {
                                measure::<true>(case, &rows, &tiles)
                            };
                            if i >= 3 {
                                series.push(elapsed);
                            }
                        }
                    }
                    for (mode, mut series) in order.chars().zip(times) {
                        series.sort_by(f64::total_cmp);
                        let p50 = series[samples / 2];
                        let p95 = series[(samples * 95).div_ceil(100) - 1];
                        println!(
                            "{round}\t{order}\t{}\t{name}\t{count}\t{mode}\t{samples}\t{p50:.3}\t{p95:.3}",
                            lang.tag()
                        );
                    }
                }
            }
        }
    }
}
