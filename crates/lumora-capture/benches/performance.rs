//! cargo bench --locked -j 1 -p lumora-capture --bench performance
//! Each TSV row is one operation. Fixture generation and verification are untimed.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lumora_core::history::{matching_items, FileMeta, Filter, HistoryItem, ItemKind};
use lumora_core::lumora_doc::{temp_path_for, write_atomic};
use lumora_core::ocr::{assemble, TextBox};
use lumora_core::scroll_capture::{Frame, ScrollHint, ScrollStitcher, MAX_HEIGHT};
use lumora_core::Rect;

fn measure<I, O>(name: &str, prepare: impl Fn() -> I, run: impl Fn(I) -> O, check: impl Fn(O)) {
    // `cargo test --all-targets` runs the same correctness checks once.
    let bench = std::env::args().any(|s| s == "--bench");
    let (warmup, samples) = if bench { (3, 41) } else { (0, 1) };
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let input = black_box(prepare());
        let start = Instant::now();
        let result = black_box(run(input));
        let elapsed = start.elapsed();
        check(result);
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    println!("{name}\t{samples}\t{:.6}\t{p95:.6}", times[samples / 2]);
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
        let _ = std::fs::remove_dir(&self.0);
    }
}

fn main() {
    println!("metric\tsamples\tp50_ms\tp95_ms");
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
