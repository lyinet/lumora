//! cargo bench --locked -j 1 -p lumora-ui --bench history_a11y
//! Rust label preparation only. The sink stands in for NSString copying the text.
#[allow(unused_imports)]
#[path = "../src/history_labels.rs"]
mod history_labels;

use std::borrow::Cow;
use std::hint::black_box;
use std::time::Instant;

use history_labels::HistoryLabels;
use lumora_core::history::{FileMeta, HistoryItem, ItemKind};
use lumora_core::i18n::{language, set_language, tr, trf, Language, Msg};

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Page,
    SelectAll,
    Toggle,
}

fn batch<const OLD: bool>(case: Case, rows: &[HistoryItem], mut emit: impl FnMut(&str)) {
    let mut labels = (!OLD && case != Case::Toggle).then(|| HistoryLabels::new(language()));
    let count = if case == Case::Toggle { 64 } else { rows.len() };
    for i in 0..count {
        let item = if case == Case::Toggle {
            // Separate Space presses cannot share the grid's temporary buffer.
            if !OLD {
                labels = Some(HistoryLabels::new(language()));
            }
            &rows[rows.len() - 1]
        } else {
            &rows[i]
        };
        let mut label = |tip: &str, name: &str, selected| {
            if OLD {
                let key = if selected { Msg::HistoryItemSelected } else { Msg::HistoryItemAction };
                emit(&trf(key, &[&tip, &name]));
            } else {
                emit(labels.as_mut().unwrap().action(tip, name, selected));
            }
        };
        let open = tr(if item.is_editable() { Msg::HistoryReopen } else { Msg::HistoryPlay });
        let name = if OLD { Cow::Owned(item.file_name()) } else { item.file_name_lossy() };
        if case != Case::Page {
            label(open, &name, case == Case::SelectAll || i % 2 == 0);
            continue;
        }

        // bc41872 read the name again in Tile::sync_selection. The checkbox
        // and action buttons share the first copy. Only the thumbnail speaks selection.
        label(tr(Msg::HistorySelectItem), &name, false);
        if OLD {
            label(open, &item.file_name(), i % 2 == 0);
        } else {
            label(open, &name, i % 2 == 0);
        }
        label(open, &name, false);
        label(tr(Msg::Copy), &name, false);
        if item.kind != ItemKind::Document {
            label(tr(Msg::ShareLocal), &name, false);
        }
        label(tr(Msg::HistoryShowInFinder), &name, false);
        if item.kind == ItemKind::Recording {
            label(tr(Msg::HistoryTrim), &name, false);
        }
        label(tr(Msg::HistoryMoveToTrash), &name, false);
    }
}

fn measure<const OLD: bool>(case: Case, rows: &[HistoryItem]) -> f64 {
    let start = Instant::now();
    batch::<OLD>(case, black_box(rows), |text| {
        black_box(text);
    });
    start.elapsed().as_secs_f64() * 1e6
}

fn main() {
    let bench = std::env::args().any(|arg| arg == "--bench");
    let (rounds, samples) = if bench { (3, 21) } else { (1, 1) };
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
        for (case, name, count) in
            [(Case::Page, "page", 840), (Case::SelectAll, "select_all", 120), (Case::Toggle, "toggle", 64)]
        {
            let mut expected = Vec::new();
            batch::<true>(case, &rows, |text| expected.push(text.to_owned()));
            assert_eq!(expected.len(), count);
            let mut iter = expected.iter();
            batch::<false>(case, &rows, |text| assert_eq!(iter.next().unwrap(), text));
            assert!(iter.next().is_none());

            for round in 1..=rounds {
                for order in ["AB", "BA"] {
                    // Keep the two observations adjacent even on a busy host.
                    let mut times = [Vec::with_capacity(samples), Vec::with_capacity(samples)];
                    for i in 0..samples + 3 {
                        for (mode, series) in order.chars().zip(&mut times) {
                            let elapsed =
                                if mode == 'A' { measure::<true>(case, &rows) } else { measure::<false>(case, &rows) };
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
