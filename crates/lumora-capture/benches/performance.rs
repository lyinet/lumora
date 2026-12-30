//! cargo bench --locked -j 1 -p lumora-capture --bench performance
//! Append `-- --ocr-only` for a short, platform-independent OCR and redaction run.
//! Append `-- --ocr-batch` for twelve-page OCR assembly and history backfill.
//! Append `-- --ocr-batch-2` for short paired history refreshes (add `--reverse` to swap order).
//! Append `-- --ocr-batch-3` for short paired refreshes with active searches.
//! Append `-- --ocr-batch-4` for short assembly and current-policy history measurements.
//! Append `-- --ocr-batch-5` for short split-run assembly and history measurements.
//! Append `-- --ocr-batch-6` for short uneven-row assembly and history measurements.
//! Append `-- --ocr-batch-7` to include wider rows and locally reordered columns.
//! Append `-- --ocr-batch-8` for single-character runs and Unicode whitespace.
//! Append `-- --ocr-batch-9` for aligned rows with changing column order.
//! Append `-- --ocr-batch-10` for Han and kana runs, mixed edges and whitespace.
//! Append `-- --ocr-batch-11` for Hangul, punctuation, script changes and multi-character runs.
//! Append `-- --ocr-batch-12` for nested, touching and half-overlapping rows.
//! Append `-- --ocr-batch-13` for multi-character words, padding and mixed script boundaries.
//! Append `-- --ocr-batch-14` to replay the same pages for the output capacity comparison.
//! Append `-- --ocr-batch-15` to replay the same pages for Hangul run boundaries.
//! Append `-- --ocr-preprocess` for assembly alone, including uneven and shuffled boxes.
//! Append `-- --redact-batch` for local Smart Redact on twelve pages of OCR boxes.
//! Append `-- --recording-only` for preview and GIF processing. On macOS,
//! set LUMORA_BENCH_MOVIE to include frame decoding and a real GIF export.
//! With that same movie, --gif-only runs just five timed exports with byte counts.
//! Each TSV row is one operation. Fixture generation and verification are untimed.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumora_core::clip::{GifEstimate, GifPlan, TrimRange, GIF_FPS, MAX_GIF_FRAMES};
use lumora_core::history::{matching_items, FileMeta, Filter, HistoryIndex, HistoryItem, ItemKind};
use lumora_core::lumora_doc::{temp_path_for, write_atomic};
use lumora_core::ocr::{assemble, TextBox};
use lumora_core::redact::{self, Category, Finding, RedactSettings};
use lumora_core::scroll_capture::{Frame, ScrollHint, ScrollStitcher, MAX_HEIGHT};
use lumora_core::transcript::preview::{FrameCache, FRAME_CACHE_CAP};
use lumora_core::Rect;

fn measure<I, O>(name: &str, prepare: impl Fn() -> I, run: impl Fn(I) -> O, check: impl Fn(O)) {
    let (samples, p50, p95) = timings(false, prepare, run, check);
    println!("{name}\t{samples}\t{p50:.6}\t{p95:.6}");
}

fn repetitions(short: bool) -> (usize, usize) {
    // `cargo test --all-targets` runs the same correctness checks once.
    let bench = std::env::args().any(|s| s == "--bench");
    if !bench {
        (0, 1)
    } else if short {
        (1, 5)
    } else {
        (3, 41)
    }
}

fn sample_ms<I, O>(prepare: impl FnOnce() -> I, run: impl FnOnce(I) -> O, check: impl FnOnce(O)) -> f64 {
    let input = black_box(prepare());
    let start = Instant::now();
    let result = black_box(run(input));
    let elapsed = start.elapsed();
    check(result);
    elapsed.as_secs_f64() * 1_000.0
}

fn timings<I, O>(
    short: bool,
    prepare: impl Fn() -> I,
    run: impl Fn(I) -> O,
    mut check: impl FnMut(O),
) -> (usize, f64, f64) {
    let (warmup, samples) = repetitions(short);
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let ms = sample_ms(&prepare, &run, &mut check);
        if i >= warmup {
            times.push(ms);
        }
    }
    percentiles(times)
}

fn percentiles(mut times: Vec<f64>) -> (usize, f64, f64) {
    let samples = times.len();
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    (samples, times[samples / 2], p95)
}

fn scroll() {
    const W: usize = 1280;
    const H: usize = 800;
    const STEP: usize = 240;
    const COUNT: usize = 8;
    const ROW: usize = W * 4;
    const HEIGHT: usize = H + (COUNT - 1) * STEP;
    // Opaque BGRA with fixed top/bottom bars. Keep the original page as the oracle.
    let mut page = Vec::with_capacity(HEIGHT * ROW);
    for y in 0..HEIGHT {
        for x in 0..W {
            let v = ((y * 31 + x / 8 * 7 + (y * x) % 13) % 251) as u8;
            page.extend_from_slice(&[v, v / 2, v.saturating_add(32), 255]);
        }
    }
    let frames: Vec<_> = (0..COUNT)
        .map(|i| {
            let y = i * STEP;
            let mut data = Vec::with_capacity(ROW * H);
            data.extend_from_slice(&page[..32 * ROW]);
            data.extend_from_slice(&page[(y + 32) * ROW..(y + H - 16) * ROW]);
            data.extend_from_slice(&page[(HEIGHT - 16) * ROW..]);
            Frame::new(W, H, 4, data).unwrap()
        })
        .collect();
    measure(
        "scroll_bgra",
        || frames.clone(),
        |input| {
            let mut stitcher = ScrollStitcher::new(MAX_HEIGHT);
            for (i, frame) in input.into_iter().enumerate() {
                let hint = (i > 1).then_some(ScrollHint { dy: STEP as f64, precise: true });
                stitcher.push_hinted(frame, hint);
            }
            stitcher.into_image_checked().unwrap()
        },
        |(w, h, pixels)| {
            assert_eq!((w, h), (W, HEIGHT));
            assert!(pixels == page);
        },
    );
}

fn ocr() {
    let mut boxes = Vec::new();
    let mut expected = Vec::new();
    for row in 0..256 {
        let label = format!("Row {row}");
        expected.push(format!("{label} 截图擷取 Lumora"));
        for (col, text) in [label.as_str(), "截图", "擷取", "Lumora"].iter().enumerate() {
            boxes.push(TextBox::new(*text, Rect::new(col as f64 * 100.0, row as f64 * 24.0, 90.0, 18.0)));
        }
    }
    boxes.reverse();
    let expected = expected.join("\n");
    measure("ocr_assemble", || boxes.as_slice(), assemble, |text| assert_eq!(text, expected));
}

/// One history batch. Whole-line and split observations must produce identical text.
struct OcrPages {
    whole: Vec<Vec<TextBox>>,
    split: Vec<Vec<TextBox>>,
    expected: Vec<String>,
}

fn ocr_pages() -> OcrPages {
    ocr_pages_with_runs(&["截图", "擷取", "Lumora"], "截图擷取 Lumora")
}

fn ocr_pages_with_runs(words: &[&str], suffix: &str) -> OcrPages {
    const PAGES: usize = 12;
    const ROWS: usize = 128;
    let mut whole = Vec::new();
    let mut split = Vec::new();
    let mut expected = Vec::new();
    for page in 0..PAGES {
        let mut lines = Vec::new();
        let mut runs = Vec::new();
        let mut text = Vec::new();
        for row in 0..ROWS {
            let y = (row * 24) as f64;
            let label = format!("Page {page} row {row}");
            let line = format!("{label} {suffix}");
            lines.push(TextBox::new(&line, Rect::new(0.0, y, (words.len() + 1) as f64 * 140.0, 18.0)));
            text.push(line);
            for (col, word) in std::iter::once(label.as_str()).chain(words.iter().copied()).enumerate() {
                runs.push(TextBox::new(word, Rect::new(col as f64 * 140.0, y, 130.0, 18.0)));
            }
        }
        if page % 2 == 1 {
            lines.reverse();
            runs.reverse();
        }
        whole.push(lines);
        split.push(runs);
        expected.push(text.join("\n"));
    }
    OcrPages { whole, split, expected }
}

fn vary_runs(pages: &mut [Vec<TextBox>]) {
    // Vary the baseline and height within each row, keeping rows disjoint.
    for page in pages {
        for (i, b) in page.iter_mut().enumerate() {
            b.rect.origin.y += (i * 7 % 5) as f64;
            b.rect.size.height -= (i * 5 % 3) as f64;
        }
    }
}

fn shuffle_runs(pages: &mut [Vec<TextBox>]) {
    // Same boxes, deterministic permutation. No RNG in the timed loop.
    for page in pages {
        let len = page.len();
        for i in 0..len {
            page.swap(i, (i * 157 + 43) % len);
        }
    }
}

fn ocr_batch(preprocess_only: bool) {
    let OcrPages { whole, mut split, expected } = ocr_pages();
    let measure_pages = |metric: &str, pages: &[Vec<TextBox>]| {
        measure(
            metric,
            || pages,
            |pages| pages.iter().map(|page| assemble(page)).collect::<Vec<_>>(),
            |texts| assert_eq!(texts, expected),
        );
    };
    measure_pages("ocr_batch_lines", &whole);
    measure_pages("ocr_batch_runs", &split);
    if preprocess_only {
        vary_runs(&mut split);
        measure_pages("ocr_batch_uneven", &split);
        shuffle_runs(&mut split);
        measure_pages("ocr_batch_shuffled", &split);
        return;
    }

    // Late batch in a large history. Include selection, assembly, updates
    // and the window snapshot. The on-disk index and Vision are excluded.
    let mut index = HistoryIndex::default();
    let existing = 5_000 - whole.len();
    for i in 0..5_000 {
        let mut item = HistoryItem::new(
            format!("/captures/screenshot-{i:04}.png").into(),
            ItemKind::Screenshot,
            FileMeta { created: 5_000 - i, ..FileMeta::default() },
        );
        if i < existing as u64 {
            item.ocr_text = Some("Screenshot 截图 擷取畫面 ".repeat(4));
        }
        index.items.push(item);
    }
    let mut oracle = index.clone();
    for (item, text) in oracle.items[existing..].iter_mut().zip(expected) {
        item.ocr_text = Some(text);
    }
    measure(
        "ocr_batch_history",
        || index.clone(),
        |mut idx| {
            let results: Vec<_> = idx
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.wants_ocr())
                .take(whole.len())
                .zip(&whole)
                .map(|((position, item), page)| (position, item.clone(), assemble(page)))
                .collect();
            let mut changed = false;
            for (position, item, text) in results {
                changed |= idx.backfill_ocr(position, &item, text);
            }
            let snapshot = idx.items.clone();
            (idx, snapshot, changed)
        },
        |(idx, snapshot, changed)| {
            assert!(changed);
            assert_eq!(idx, oracle);
            assert_eq!(snapshot, oracle.items);
        },
    );
}

fn short_batch(pass: u8, metric: &str, mut sample: impl FnMut() -> f64) {
    let (warmup, samples) = repetitions(true);
    // As in AT3, balance odd/even positions. A correctness run needs only one batch.
    let mut average = || if warmup == 0 { sample() } else { (sample() + sample()) / 2.0 };
    for _ in 0..warmup {
        average();
    }
    let (n, p50, p95) = percentiles((0..samples).map(|_| average()).collect());
    println!("ocr_batch{pass}_{metric}\t{n}\t{p50:.6}\t{p95:.6}");
}

fn ocr_batch_assembly(pass: u8, pages: &OcrPages) {
    let measure = |case: &str, batch: &[Vec<TextBox>], expected: &[String]| {
        short_batch(pass, case, || {
            sample_ms(
                || batch,
                |batch| batch.iter().map(|page| assemble(page)).collect::<Vec<_>>(),
                |texts| assert_eq!(texts, expected),
            )
        });
    };
    let measure_whole = |cjk_case: &str, padded_case: &str| {
        let mut cjk = pages.whole.clone();
        for line in cjk.iter_mut().flatten() {
            line.text = format!("截图 {} 擷取", line.text);
        }
        let expected: Vec<_> = pages
            .expected
            .iter()
            .map(|page| page.lines().map(|s| format!("截图 {s} 擷取")).collect::<Vec<_>>().join("\n"))
            .collect();
        measure(cjk_case, &cjk, &expected);
        for line in cjk.iter_mut().flatten() {
            line.text = format!("\u{3000}{}\u{a0}", line.text);
        }
        measure(padded_case, &cjk, &expected);
    };
    measure("lines", &pages.whole, &pages.expected);
    if pass >= 5 {
        measure("runs", &pages.split, &pages.expected);
        let mut split = pages.split.clone();
        // Bottom-up pages can still arrive left to right within each row.
        for page in split.iter_mut().skip(1).step_by(2) {
            for row in page.chunk_by_mut(|a, b| a.rect.min_y() == b.rect.min_y()) {
                row.reverse();
            }
        }
        measure("rows", &split, &pages.expected);
        if pass >= 6 {
            // Bottom-up by row, left-to-right within each row. Unlike
            // reversing the whole page, midpoint ties keep column order.
            vary_runs(&mut split);
        }
        // Model the conversion from normalised Vision boxes to pixels.
        for b in split.iter_mut().flatten() {
            let height = b.rect.height() / 3100.0;
            let y = 1.0 - (b.rect.min_y() / 3100.0 + height);
            b.rect.origin.y = (1.0 - y - height) * 2160.0;
            b.rect.size.height = height * 2160.0;
        }
        measure(if pass >= 6 { "fractional_uneven" } else { "fractional" }, &split, &pages.expected);
        split.clone_from(&pages.split);
        vary_runs(&mut split);
        measure("uneven", &split, &pages.expected);
        if pass >= 6 {
            // A misplaced observation near the end can invalidate an
            // otherwise locally ordered page. Keep the original oracle.
            let mut outliers = split.clone();
            for page in &mut outliers {
                let end = page.len() - 2;
                page[1..=end].rotate_left(1);
            }
            measure("outlier", &outliers, &pages.expected);
        }
        shuffle_runs(&mut split);
        measure("shuffled", &split, &pages.expected);
        if pass >= 7 {
            // Two copies of each line give eight runs per row. Keep the
            // page direction, then disturb only the order within rows.
            let mut wide = Vec::with_capacity(pages.split.len());
            for (i, page) in pages.split.iter().enumerate() {
                let mut rows = Vec::with_capacity(page.len() * 2);
                for row in page.chunk_by(|a, b| a.rect.min_y() == b.rect.min_y()) {
                    for offset in if i % 2 == 0 { [0.0, 560.0] } else { [560.0, 0.0] } {
                        rows.extend(row.iter().cloned().map(|mut b| {
                            b.rect.origin.x += offset;
                            b
                        }));
                    }
                }
                wide.push(rows);
            }
            let expected: Vec<_> = pages
                .expected
                .iter()
                .map(|page| page.lines().map(|s| format!("{s} {s}")).collect::<Vec<_>>().join("\n"))
                .collect();
            vary_runs(&mut wide);
            measure("wide", &wide, &expected);
            for row in wide.iter_mut().flat_map(|page| page.chunks_exact_mut(8)) {
                row.rotate_left(3);
            }
            measure("columns", &wide, &expected);
        }
        if pass >= 8 {
            // The comma attaches to a preceding CJK character, but stays
            // separate after Latin text. Padding must preserve the output.
            let ascii = ocr_pages_with_runs(&["s", "n", "a", "p", ",", "A", "1"], "s n a p , A 1");
            measure("ascii", &ascii.split, &ascii.expected);
            let mut glyphs = ocr_pages_with_runs(&["截", "图", "擷", "取", ",", "A", "1"], "截图擷取, A 1");
            measure("glyphs", &glyphs.split, &glyphs.expected);
            for b in glyphs.split.iter_mut().flatten() {
                b.text = format!("\u{3000}{}\u{a0}", b.text);
            }
            measure("padded", &glyphs.split, &glyphs.expected);
        }
        if pass >= 9 {
            let same_row = |a: &TextBox, b: &TextBox| a.rect.min_y() == b.rect.min_y();
            let mut split = pages.split.clone();
            for page in &mut split {
                for row in page.chunk_by_mut(same_row).skip(1).step_by(2) {
                    row.reverse();
                }
            }
            measure("alternating", &split, &pages.expected);
            split.clone_from(&pages.split);
            for page in &mut split {
                // Disturb just the last row in reading order, even on bottom-up pages.
                let rows = page.chunk_by_mut(same_row);
                let last = rows.max_by(|a, b| a[0].rect.min_y().total_cmp(&b[0].rect.min_y())).unwrap();
                last.rotate_left(1);
            }
            measure("late", &split, &pages.expected);
            split.clone_from(&pages.split);
            for row in split.iter_mut().flat_map(|page| page.chunk_by_mut(same_row)) {
                row.rotate_left(1);
            }
            measure("rotated", &split, &pages.expected);
            for page in &mut split {
                let mut blank = page[0].clone();
                blank.text = "\u{3000}\t".into();
                page.insert(1, blank);
            }
            measure("rotated_blank", &split, &pages.expected);
        }
        if pass >= 10 {
            // Each row starts with its ASCII label. Vary both ends of the
            // following runs without changing the number of observations.
            for (case, words, suffix) in [
                ("han", ["可", "编", "辑", "的", "文", "字", "。"], "可编辑的文字。"),
                ("kana", ["ひ", "ら", "が", "な", "カ", "ナ", "。"], "ひらがなカナ。"),
                ("mixed_edges", ["中文", "字A", "B字", "繁體", "!", "한글", "🦀"], "中文字A B字繁體! 한글 🦀"),
                ("whitespace", ["　", "　前", "\u{a0}", "後\t", " ", "。", "\u{2003}A "], "前後。 A"),
            ] {
                let batch = ocr_pages_with_runs(&words, suffix);
                measure(case, &batch.split, &batch.expected);
            }
        }
        if pass >= 11 {
            // Keep seven runs per label. Exercise both edges of the same
            // glyph, intervening blanks, and runs with unlike edges.
            for (case, words, suffix) in [
                ("hangul", ["화", "면", "갈", "무", "리", "중", "。"], "화면갈무리중。"),
                ("punct", ["文", "　", "!", "字", "。", ",", "?"], "文! 字。, ?"),
                ("switches", ["字", "A", "あ", "한", "€", "文", "🦀"], "字 A あ한 € 文 🦀"),
                ("words", ["編輯", "文字", "かな", "交A", "B界", "한글", "です"], "編輯文字かな交A B界한글です"),
            ] {
                let batch = ocr_pages_with_runs(&words, suffix);
                measure(case, &batch.split, &batch.expected);
            }
        }
        if pass >= 12 {
            let mut runs = pages.split.clone();
            // Same midpoint, different heights. The label encloses the words.
            for b in runs.iter_mut().flatten() {
                let inset = b.rect.min_x() / 140.0;
                b.rect.origin.y += inset;
                b.rect.size.height -= 2.0 * inset;
            }
            measure("nested", &runs, &pages.expected);
            // Shift the right half of each row down. With height 18 the
            // next row touches the union. At height 12 the overlap is 50%.
            runs.clone_from(&pages.split);
            for b in runs.iter_mut().flatten().filter(|b| b.rect.min_x() >= 280.0) {
                b.rect.origin.y += 6.0;
            }
            measure("touching", &runs, &pages.expected);
            for b in runs.iter_mut().flatten() {
                b.rect.size.height = 12.0;
            }
            measure("half", &runs, &pages.expected);
            // The last row falls just below the cutoff. The general matcher
            // must keep the two halves on separate lines in both directions.
            for page in &mut runs {
                let bottom = page.iter().map(|b| b.rect.min_y()).fold(f64::NEG_INFINITY, f64::max);
                for b in page.iter_mut().filter(|b| b.rect.min_y() == bottom) {
                    b.rect.origin.y += 0.25;
                }
            }
            let expected: Vec<_> = pages
                .expected
                .iter()
                .map(|s| format!("{}\n擷取 Lumora", s.strip_suffix("擷取 Lumora").unwrap()))
                .collect();
            measure("late_split", &runs, &expected);
        }
        if pass >= 13 {
            measure_whole("cjk_lines", "padded_lines");
            // Keep the same label and seven observations per row, including
            // mixed boundaries where the next separator depends on the last word.
            for (case, words, suffix) in [
                ("han_words", ["截图", "編輯", "測試", "搜索", "選取", "文字", "中文"], "截图編輯測試搜索選取文字中文"),
                (
                    "kana_words",
                    ["かな", "カナ", "画像", "編集", "テスト", "本文", "です"],
                    "かなカナ画像編集テスト本文です",
                ),
                (
                    "padded_words",
                    ["　截图", "編輯　", "\t文字", "  ", "　検索　", "かな\u{a0}", " 한글 "],
                    "截图編輯文字検索かな한글",
                ),
                (
                    "mixed_words",
                    ["一頁", "A界", "編輯!", ",字", "🦀文", "圖A", "檔案"],
                    "一頁 A界編輯! ,字 🦀文圖A 檔案",
                ),
            ] {
                let batch = ocr_pages_with_runs(&words, suffix);
                measure(case, &batch.split, &batch.expected);
            }
        }
        return;
    }
    let mut varied = pages.whole.clone();
    for page in &mut varied {
        for (i, line) in page.iter_mut().enumerate() {
            line.rect.size.height -= (i % 4) as f64;
        }
    }
    measure("varied", &varied, &pages.expected);
    measure_whole("cjk", "padded");
    measure("runs", &pages.split, &pages.expected);
}

/// Time the same late batch through publication to HistorySearch. Keep the
/// pre-existing snapshot alive during recognition, as the window does.
fn ocr_batch_refresh(pass: u8) {
    use lumora_core::history::HistorySearch;
    use std::rc::Rc;

    let batch = ocr_pages();
    if pass >= 4 {
        ocr_batch_assembly(pass, &batch);
    }
    let OcrPages { whole, split, expected } = batch;
    let (mut pages, unused) = if pass >= 5 { (split, whole) } else { (whole, split) };
    drop(unused);
    if pass >= 6 {
        vary_runs(&mut pages);
    }
    let mut order = [pass - 1, pass];
    if std::env::args().any(|s| s == "--reverse") {
        order.reverse();
    }
    let cases = if pass >= 3 {
        [
            ("history", 5_000, false, ""),
            ("query", 5_000, false, "row 127"),
            ("miss", 5_000, false, "row 128"),
            ("name", 5_000, false, "screenshot"),
        ]
    } else {
        [
            ("small", 48, false, ""),
            ("history", 5_000, false, ""),
            ("pages", 5_000, true, ""),
            ("query", 5_000, false, "row 127"),
        ]
    };
    for (case, count, dense, query) in cases {
        let existing = count - pages.len();
        let mut index = HistoryIndex::default();
        for i in 0..count {
            let mut item = HistoryItem::new(
                format!("/captures/screenshot-{i:04}.png").into(),
                ItemKind::Screenshot,
                FileMeta { created: (count - i) as u64, ..FileMeta::default() },
            );
            if i < existing {
                item.ocr_text = Some(if dense {
                    expected[i % pages.len()].clone()
                } else {
                    "Screenshot 截图 擷取畫面 ".repeat(4)
                });
            }
            index.items.push(item);
        }
        let mut oracle = index.clone();
        for (item, text) in oracle.items[existing..].iter_mut().zip(&expected) {
            item.ocr_text = Some(text.clone());
        }
        let measure_batch = |policy: u8| {
            sample_ms(
                || {
                    let snapshot = Rc::new(index.items.clone());
                    let search = HistorySearch::new(snapshot.clone(), Filter::All, query);
                    (index.clone(), snapshot, search)
                },
                |(mut idx, mut snapshot, mut search)| {
                    let results: Vec<_> = snapshot
                        .iter()
                        .enumerate()
                        .filter(|(_, item)| item.wants_ocr())
                        .take(pages.len())
                        .zip(&pages)
                        .map(|((pos, item), page)| (pos, item.clone(), assemble(page)))
                        .collect();
                    let (changed, patch) = if policy >= 2 {
                        // Pass two only patched when there was no search term.
                        let eligible = policy == 3 || !search.has_query();
                        idx.backfill_ocr_batch(results, eligible && search.can_patch_ocr(&snapshot))
                    } else {
                        let mut changed = false;
                        for (pos, item, text) in results {
                            changed |= idx.backfill_ocr(pos, &item, text);
                        }
                        (changed, None)
                    };
                    let patched = if let Some(patch) = patch {
                        search.try_patch_ocr(&mut snapshot, patch)
                    } else {
                        snapshot = Rc::new(idx.items.clone());
                        false
                    };
                    let refresh = search.replace_items(snapshot.clone(), 60);
                    (idx, snapshot, search, changed, patched, refresh)
                },
                |(idx, snapshot, search, changed, patched, refresh)| {
                    assert!(changed);
                    assert_eq!(patched, policy == 3 || (policy == 2 && query.is_empty()));
                    assert_eq!(refresh, matches!(case, "query" | "miss"));
                    assert_eq!(idx, oracle);
                    assert_eq!(*snapshot, oracle.items);
                    assert!(search.iter().eq(matching_items(&oracle.items, Filter::All, query)));
                },
            )
        };
        // AT4 onwards compare builds of assemble, all with AT3 publication.
        if pass >= 4 {
            short_batch(pass, case, || measure_batch(3));
            continue;
        }
        let (warmup, samples) = repetitions(true);
        let mut times = order.map(|_| Vec::with_capacity(samples));
        if pass == 3 && warmup > 0 {
            // The no-query control showed an odd/even timing bias. Give
            // both policies both positions in every sample (ABBA or BAAB).
            for round in 0..warmup + samples {
                let mut totals = [0.0; 2];
                for side in [0, 1, 1, 0] {
                    totals[side] += measure_batch(order[side]);
                }
                if round >= warmup {
                    for side in 0..2 {
                        times[side].push(totals[side] / 2.0);
                    }
                }
            }
        } else {
            // Preserve the separate blocks of --ocr-batch-2 and the
            // single correctness check per policy without --bench.
            for (policy, times) in order.into_iter().zip(&mut times) {
                for round in 0..warmup + samples {
                    let ms = measure_batch(policy);
                    if round >= warmup {
                        times.push(ms);
                    }
                }
            }
        }
        for (policy, times) in order.into_iter().zip(times) {
            let (n, p50, p95) = percentiles(times);
            let version = if policy == pass { "after" } else { "base" };
            println!("ocr_batch{pass}_{case}_{version}\t{n}\t{p50:.6}\t{p95:.6}");
        }
    }
}

fn redact_batch() {
    const PAGES: usize = 12;
    let settings = RedactSettings::default();
    let canvas = Rect::new(0.0, 0.0, 1280.0, 1280.0);
    let map = |hits: &[Finding]| redact::auto_redaction_rects(hits, 2.0, canvas).unwrap();
    for metric in ["redact_batch_clean", "redact_batch_mixed", "redact_batch_dense"] {
        let mut pages = Vec::new();
        let mut expected = Vec::new();
        for page in 0..PAGES {
            let mut boxes = Vec::new();
            let mut hits = Vec::new();
            let rows = if metric == "redact_batch_dense" { 8 } else { 64 };
            for row in 0..rows {
                let y = 8.0 + row as f64 * 40.0;
                let label = format!("Page {page} 截图 擷取 {row} · Ready");
                match metric {
                    "redact_batch_clean" => boxes.push(TextBox::new(label, Rect::new(8.0, y, 400.0, 25.0))),
                    "redact_batch_mixed" => {
                        let runs = if row % 4 == 0 {
                            ["截图", "Lumora", "擷取", "Ready"]
                        } else {
                            for (x, category) in [(160.0, Category::Email), (480.0, Category::IpAddress)] {
                                hits.push(Finding { category, rects: vec![Rect::new(x - 3.75, y - 3.0, 135.5, 31.0)] });
                            }
                            ["邮件", "demo@example.org", "位址", "192.0.2.42"]
                        };
                        for (col, run) in runs.into_iter().enumerate() {
                            boxes.push(TextBox::new(run, Rect::new(col as f64 * 160.0, y, 128.0, 25.0)));
                        }
                    }
                    _ => {
                        // Check each span independently with the scalar glyph-width calculation.
                        let rect = Rect::new(8.0, y, 2480.0, 25.0);
                        let mut text = label;
                        let mut spans = Vec::new();
                        for i in 0..12 {
                            text.push_str(" · ");
                            let start = text.chars().count();
                            text.push_str(&format!("item{i}@example.org"));
                            spans.push(start..text.chars().count());
                        }
                        for span in spans {
                            let r = redact::layout::sub_rect(&text, rect, span).inset(-3.75, -3.0);
                            hits.push(Finding { category: Category::Email, rects: vec![r] });
                        }
                        boxes.push(TextBox::new(text, rect));
                    }
                }
            }
            if page % 2 == 1 {
                boxes.reverse();
            }
            assert_eq!(redact::find_in_text(&boxes, &settings), hits);
            assert_eq!(redact::find_in_lines(&redact::ocr_lines(&boxes), &settings), hits);
            let masks = map(&hits);
            assert_eq!(masks.len(), hits.len());
            expected.push(masks);
            pages.push(boxes);
        }
        measure(
            metric,
            || &pages,
            |pages| pages.iter().map(|boxes| map(&redact::find_in_text(boxes, &settings))).collect::<Vec<_>>(),
            |masks| assert_eq!(masks, expected),
        );
    }
}

fn redact() {
    // One clean row in four. Whole-run matches make the expected masks
    // independent of the detector and its proportional glyph estimates.
    let mut boxes = Vec::new();
    let mut findings = Vec::new();
    let mut masks = Vec::new();
    for row in 0..256 {
        let y = 8.0 + row as f64 * 40.0;
        let runs = if row % 4 == 0 {
            ["截图", "Lumora", "擷取", "Ready"]
        } else {
            for (x, category) in [(160.0, Category::Email), (480.0, Category::IpAddress)] {
                // 15% horizontal and 12% vertical padding, then 2x pixels to points.
                let r = Rect::new(x - 3.75, y - 3.0, 135.5, 31.0);
                findings.push(Finding { category, rects: vec![r] });
                masks.push(Rect::new(r.min_x() / 2.0, r.min_y() / 2.0, 67.75, 15.5));
            }
            ["邮件", "demo@example.org", "位址", "192.0.2.42"]
        };
        for (col, text) in runs.into_iter().enumerate() {
            boxes.push(TextBox::new(text, Rect::new(col as f64 * 160.0, y, 128.0, 25.0)));
        }
    }
    boxes.reverse();
    let settings = RedactSettings::default();
    let canvas = Rect::new(0.0, 0.0, 320.0, 5120.0);
    let lines = redact::ocr_lines(&boxes);
    measure(
        "redact_find",
        || lines.as_slice(),
        |input| redact::find_in_lines(input, &settings),
        |hits| assert_eq!(hits, findings),
    );
    let map = |hits: &[Finding]| redact::auto_redaction_rects(hits, 2.0, canvas);
    let check = |result: Option<Vec<Rect>>| assert_eq!(result.as_ref(), Some(&masks));
    measure("redact_rects", || findings.as_slice(), map, check);
    measure("redact_auto", || boxes.as_slice(), |input| map(&redact::find_in_text(input, &settings)), check);
}

fn history() {
    let mut items = Vec::new();
    for i in 0..5_000 {
        let meta = FileMeta { len: 1024, modified: i, created: i };
        let mut item = HistoryItem::new(format!("Lumora-{i}.png").into(), ItemKind::Screenshot, meta);
        let mut text = "Screenshot 截图 擷取畫面 ".repeat(16);
        if i % 20 == 0 {
            text.push_str("Needle");
        }
        item.ocr_text = Some(text);
        items.push(item);
    }
    measure(
        "history_query",
        || (items.as_slice(), "lumora 截图 NEEDLE"),
        |(items, query)| matching_items(items, Filter::All, query).cloned().collect::<Vec<_>>(),
        |found| {
            assert_eq!(found.len(), 250);
            assert!(found.iter().enumerate().all(|(i, item)| item.created_at == i as u64 * 20));
        },
    );
}

fn recording() {
    // Advance sixteen buckets, then scrub back and forth within the cache.
    // A frame ID stands in for an image handle. No decoder runs here.
    let keys: Vec<i64> =
        (0..128).flat_map(|i| (0..16).chain((7..15).rev()).chain(8..16).map(move |k| i * 16 + k)).collect();
    measure(
        "recording_preview",
        || (FrameCache::new(FRAME_CACHE_CAP), Vec::with_capacity(keys.len()), &keys),
        |(mut cache, mut hits, keys)| {
            for &key in keys {
                let hit = cache.get(key);
                if hit.is_none() {
                    cache.insert(key, key);
                }
                hits.push(hit);
            }
            hits
        },
        |hits| {
            assert_eq!(hits.len(), keys.len());
            for (i, hit) in hits.into_iter().enumerate() {
                assert_eq!(hit, (i % 32 >= 16).then_some(keys[i]));
            }
        },
    );

    let size = (640, 360);
    let ranges: Vec<_> =
        (0..128).map(|i| (TrimRange { start: 0.125, end: i as f64 + 0.625 }, GIF_FPS[i % GIF_FPS.len()])).collect();
    let plans: Vec<_> = ranges.iter().map(|&(range, fps)| GifPlan::new(range, fps, size)).collect();
    measure(
        "gif_estimate",
        || (&ranges, Vec::with_capacity(ranges.len())),
        |(ranges, mut estimates)| {
            for &(range, fps) in ranges {
                estimates.push(GifEstimate::new(range, fps, size));
            }
            estimates
        },
        |estimates| {
            assert_eq!(estimates.len(), plans.len());
            for (e, p) in estimates.iter().zip(&plans) {
                assert_eq!((e.frames, e.capped, e.bytes), (p.frames(), p.capped, p.estimated_bytes()));
            }
        },
    );
    for (metric, rate) in [("gif_plan_15", 15), ("gif_plan_20", 20)] {
        let range = TrimRange { start: 1.125, end: 121.125 };
        measure(
            metric,
            || (range, rate, size),
            |(range, fps, size)| GifPlan::new(range, fps, size),
            |plan| {
                assert!(plan.capped);
                assert_eq!((plan.width, plan.height), size);
                assert_eq!((plan.times.len(), plan.delays_cs.len()), (MAX_GIF_FRAMES, MAX_GIF_FRAMES));
                let mut total = 0;
                for (i, (&time, &delay)) in plan.times.iter().zip(&plan.delays_cs).enumerate() {
                    let seconds = range.start + i as f64 / rate as f64;
                    assert_eq!(time, (seconds * 1000.0).round() / 1000.0);
                    total += delay;
                    assert_eq!(total, ((i + 1) as f64 * 100.0 / rate as f64).round() as u32);
                }
            },
        );
    }
}

fn save(name: &str, path: &Path, bytes: &[u8]) {
    measure(
        name,
        || bytes,
        |data| write_atomic(path, data).unwrap(),
        |()| assert!(std::fs::read(path).unwrap() == bytes),
    );
}

#[cfg(target_os = "macos")]
fn native(path: &Path) {
    use lumora_capture::{image, ocr};
    use objc2::rc::autoreleasepool;

    let cover = image::decode_image(include_bytes!("../../../assets/readme/cover-en.jpg")).unwrap();
    assert_eq!(image::pixel_size(&cover), (1600, 900));
    measure(
        "ocr_vision",
        || &*cover,
        |img| autoreleasepool(|_| ocr::recognize_sync(img).unwrap()),
        |text| assert!(text.to_ascii_lowercase().contains("lumora")),
    );
    let check_png = |png: &[u8]| {
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(image::pixel_size(&image::decode_image(png).unwrap()), image::pixel_size(&cover));
    };
    // Time encoding, saving those same bytes and the entire export separately.
    measure("encode_png", || &*cover, |img| image::png_bytes(img, 2.0).unwrap(), |png| check_png(&png));
    let encoded = image::png_bytes(&cover, 2.0).unwrap();
    check_png(&encoded);
    save("save_png", path, &encoded);
    measure(
        "export_png",
        || &*cover,
        |img| {
            let png = image::png_bytes(img, 2.0).unwrap();
            write_atomic(path, &png).unwrap();
            png
        },
        |png| {
            assert!(std::fs::read(path).unwrap() == png);
            check_png(&png);
        },
    );
}

// Check the actual centiseconds on disk. A decoder can clamp short delays,
// and decoding just the first image would miss a truncated animation.
#[cfg(target_os = "macos")]
fn check_gif_frames(data: &[u8], plan: &GifPlan) {
    fn palette_bytes(flags: u8) -> usize {
        if flags & 0x80 == 0 {
            0
        } else {
            3 << ((flags & 7) + 1)
        }
    }

    assert!(data.starts_with(b"GIF89a"));
    let word = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]) as usize;
    let (width, height) = (word(&data[6..]), word(&data[8..]));
    let mut looping = false;
    let mut rest = &data[13 + palette_bytes(data[10])..];
    let mut delay = None;
    let mut frames = 0;
    loop {
        match rest[0] {
            0x3b => {
                assert_eq!(rest.len(), 1);
                assert!(delay.is_none());
                assert_eq!(frames, plan.frames());
                assert!(looping);
                return;
            }
            0x21 if rest[1] == 0xf9 => {
                // Graphic control extension, associated with the next image.
                assert_eq!((rest[2], rest[7]), (4, 0));
                assert!(delay.is_none());
                delay = Some(u16::from_le_bytes([rest[4], rest[5]]) as u32);
                rest = &rest[8..];
                continue;
            }
            0x21 => {
                looping |= rest.starts_with(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0")
                    || rest.starts_with(b"\x21\xff\x0bANIMEXTS1.0\x03\x01\0\0\0");
                rest = &rest[2..];
            }
            0x2c => {
                assert_eq!(delay.take(), Some(plan.delays_cs[frames]), "GIF frame {frames}");
                let (x, y) = (word(&rest[1..]), word(&rest[3..]));
                let (w, h) = (word(&rest[5..]), word(&rest[7..]));
                assert!(w > 0 && h > 0 && x + w <= width && y + h <= height);
                if frames == 0 {
                    assert_eq!((w, h), (width, height));
                }
                frames += 1;
                // Image descriptor, optional local palette and LZW code size.
                rest = &rest[11 + palette_bytes(rest[9])..];
            }
            tag => panic!("unexpected GIF block {tag:#x}"),
        }
        // Skip length-prefixed sub-blocks. Compressed image bytes can also
        // contain the markers above.
        while rest[0] != 0 {
            rest = &rest[1 + rest[0] as usize..];
        }
        rest = &rest[1..];
    }
}

#[cfg(target_os = "macos")]
fn native_recording(movie: &Path, short: bool) {
    use std::cell::Cell;
    use std::sync::atomic::AtomicBool;

    use lumora_capture::{clip, image};
    use lumora_core::clip::{gif_size, GifWidth};
    use objc2::rc::autoreleasepool;

    let info = clip::movie_info(movie).unwrap();
    assert!(info.duration >= 1.0 && info.width > 0 && info.height > 0);
    let size = gif_size(info.width, info.height, GifWidth::W480);
    let plan = GifPlan::new(TrimRange::full(0.6), 15, size);
    if !short {
        measure(
            "recording_frame",
            || movie,
            |movie| autoreleasepool(|_| clip::frame_at(movie, 0.3, 1000.0).unwrap()),
            |image| {
                let (w, h) = image::pixel_size(&image);
                assert!(w > 0 && h > 0 && w.max(h) <= 1000);
            },
        );
    }
    let dir = BenchDir::new();
    let path = dir.0.join("export.gif");
    let cancel = AtomicBool::new(false);
    let mut sizes = Vec::new();
    let (samples, p50, p95) = timings(
        short,
        || (movie, &path, &plan),
        |(movie, path, plan)| {
            autoreleasepool(|_| {
                let updates = Cell::new((0, 0.0));
                clip::export_gif(movie, path, plan, &cancel, &|f| updates.set((updates.get().0 + 1, f))).unwrap();
                updates.get()
            })
        },
        |updates| {
            assert_eq!(updates, (plan.frames() + 1, 1.0));
            let data = std::fs::read(&path).unwrap();
            check_gif_frames(&data, &plan);
            sizes.push(data.len());
            let (w, h) = image::pixel_size(&image::decode_image(&data).unwrap());
            assert!(w > 0 && h > 0 && w <= size.0 as usize && h <= size.1 as usize);
            std::fs::remove_file(&path).unwrap();
        },
    );
    if short {
        let start = sizes.len() - samples;
        let measured = &mut sizes[start..];
        measured.sort_unstable();
        println!("metric\tsamples\tp50_ms\tp95_ms\tp50_bytes");
        println!("gif_export\t{samples}\t{p50:.6}\t{p95:.6}\t{}", measured[samples / 2]);
    } else {
        println!("gif_export\t{samples}\t{p50:.6}\t{p95:.6}");
    }
}

struct BenchDir(PathBuf);

impl BenchDir {
    fn new() -> Self {
        // A cancelled run may have left a directory with the same PID.
        let prefix = std::env::temp_dir().join("lumora-bench");
        loop {
            let dir = temp_path_for(&prefix);
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn output(&self) -> PathBuf {
        self.0.join("export.png")
    }
}

impl Drop for BenchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.output());
        let _ = std::fs::remove_file(self.0.join("export.gif"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn main() {
    if std::env::args().any(|s| s == "--gif-only") {
        #[cfg(target_os = "macos")]
        {
            let movie = std::env::var_os("LUMORA_BENCH_MOVIE")
                .expect("Set LUMORA_BENCH_MOVIE / 请设置 LUMORA_BENCH_MOVIE / 請設定 LUMORA_BENCH_MOVIE");
            native_recording(Path::new(&movie), true);
            return;
        }
        #[cfg(not(target_os = "macos"))]
        panic!(concat!(
            "--gif-only requires macOS / 仅支持 macOS / 僅支援 macOS\n",
            "Portable comparison / 跨平台对照 / 跨平台對照\npython3 scripts/bench_gif.py"
        ));
    }
    println!("metric\tsamples\tp50_ms\tp95_ms");
    if std::env::args().any(|s| s == "--recording-only") {
        recording();
        #[cfg(target_os = "macos")]
        if let Some(movie) = std::env::var_os("LUMORA_BENCH_MOVIE") {
            native_recording(Path::new(&movie), false);
        }
        return;
    }
    if std::env::args().any(|s| s == "--redact-batch") {
        redact_batch();
        return;
    }
    if std::env::args().any(|s| s == "--ocr-preprocess") {
        ocr();
        ocr_batch(true);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-15") {
        ocr_batch_refresh(15);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-14") {
        ocr_batch_refresh(14);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-13") {
        ocr_batch_refresh(13);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-12") {
        ocr_batch_refresh(12);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-11") {
        ocr_batch_refresh(11);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-10") {
        ocr_batch_refresh(10);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-9") {
        ocr_batch_refresh(9);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-8") {
        ocr_batch_refresh(8);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-7") {
        ocr_batch_refresh(7);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-6") {
        ocr_batch_refresh(6);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-5") {
        ocr_batch_refresh(5);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-4") {
        ocr_batch_refresh(4);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-3") {
        ocr_batch_refresh(3);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch-2") {
        ocr_batch_refresh(2);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-batch") {
        ocr_batch(false);
        return;
    }
    if std::env::args().any(|s| s == "--ocr-only") {
        ocr();
        redact();
        return;
    }
    scroll();
    ocr();
    history();
    let dir = BenchDir::new();
    let path = dir.output();
    // The already-encoded PNG save path accepts arbitrary bytes. Include sync and rename.
    let bytes: Vec<u8> = (0..4 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    save("export_atomic", &path, &bytes);
    drop(bytes);
    #[cfg(target_os = "macos")]
    native(&path);
}
