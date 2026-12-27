//! cargo bench --locked -j 1 -p lumora-ui --bench editor
//! Times the shared Rust work separately from the macOS bitmap compositor.

use std::hint::black_box;
use std::time::Instant;

use lumora_core::annotate::{Annotation, Document, Fill, RedactMode, Shape, Style};
use lumora_core::{Point, Rect, Size};

fn measure<T>(name: &str, mut run: impl FnMut() -> T, check: impl Fn(T)) {
    let (warmup, samples) = if std::env::args().any(|s| s == "--bench") { (3, 41) } else { (0, 1) };
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let start = Instant::now();
        let output = black_box(run());
        let elapsed = start.elapsed();
        check(output);
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1_000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    println!("{name}\t{samples}\t{:.6}\t{p95:.6}", times[samples / 2]);
}

fn fixture(count: usize) -> Document {
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let x = 16.0 + (i * 71 % 880) as f64;
        let y = 16.0 + (i * 47 % 470) as f64;
        let center = Point::new(x, y);
        let rect = Rect::new(x, y, 48.0, 24.0);
        let points = || (0..32).map(|j| Point::new(x + f64::from(j), y + f64::from(j % 5))).collect();
        let shape = match i % 12 {
            0 | 4 | 8 => Shape::Step { center },
            1 => Shape::Rect { rect, rounded: true },
            2 => Shape::Ellipse { rect },
            3 => Shape::Pen { points: points() },
            5 => Shape::Highlighter { points: points() },
            6 => Shape::Arrow { start: center, end: rect.mid(), control: None },
            7 => Shape::Line { start: center, end: rect.mid() },
            9 => Shape::Text { origin: center, text: format!("Lumora {i}"), size: rect.size, background: true },
            10 => Shape::Redact { rect, mode: RedactMode::Pixelate },
            _ => Shape::Redact { rect, mode: RedactMode::Blur },
        };
        let style = Style { fill: Fill::Translucent, opacity: 75, ..Style::default() };
        items.push(Annotation { id: i as u64 * 3 + 1, shape, style });
    }
    // Non-contiguous creation ids, with the newest half sent behind the oldest.
    items.rotate_left(count / 2);
    Document::from_parts(Size::new(960.0, 540.0), items, Some(Rect::new(80.0, 40.0, 640.0, 360.0))).unwrap()
}

fn editor(count: usize) {
    let doc = fixture(count);
    let steps: Vec<_> = doc.items().iter().map(|a| (a.id, doc.step_number(a.id))).collect();
    let expected: Vec<_> = doc.items().iter().map(|a| (a.id, doc.render_item(a.id))).collect();
    measure(
        &format!("layer_steps_{count}"),
        || black_box(&doc).items_with_steps().map(|(a, n)| (a.id, n)).collect::<Vec<_>>(),
        |actual| assert_eq!(actual, steps),
    );
    measure(&format!("render_all_{count}"), || black_box(&doc).render_all(), |actual| assert_eq!(actual, expected));
    // Compare every op once outside timing. During timing consume each slice
    // synchronously like flatten(), without retaining the display list.
    let mut reference = expected.iter();
    doc.for_each_rendered(|id, ops| {
        let (want_id, want_ops) = reference.next().unwrap();
        assert_eq!(id, *want_id);
        assert_eq!(ops, want_ops);
    });
    assert!(reference.next().is_none());
    let op_count = expected.iter().map(|(_, ops)| ops.len()).sum::<usize>();
    measure(
        &format!("export_ops_{count}"),
        || {
            let mut total = 0;
            black_box(&doc).for_each_rendered(|id, ops| total += black_box((id, ops)).1.len());
            total
        },
        |n| assert_eq!(n, op_count),
    );
}

#[cfg(target_os = "macos")]
fn native() {
    use lumora_capture::image::{from_bgra, try_bgra_pixels};
    use lumora_ui::editor::flatten_document;
    use objc2::rc::autoreleasepool;

    let doc = fixture(96);
    let stripes = [32, 32, 32, 255, 224, 224, 224, 255].repeat(960 * 1080);
    let base = from_bgra(1920, 1080, &stripes).unwrap();
    let read = |d: &Document| {
        autoreleasepool(|_| {
            let image = flatten_document(&base, 2.0, d).unwrap();
            let (w, h, pixels) = try_bgra_pixels(&image).unwrap();
            assert_eq!((w, h), (1280, 720));
            pixels
        })
    };
    // A mask crossing the crop's left edge must still obscure the stripes.
    // A second, fully clipped mask must leave all output pixels unchanged.
    let mut masks = Document::new(doc.size());
    masks.set_crop(doc.crop());
    let plain = read(&masks);
    for mode in [RedactMode::Pixelate, RedactMode::Blur] {
        let mut test = masks.clone();
        test.add(Shape::Redact { rect: Rect::new(40.0, 0.0, 120.0, 540.0), mode }, Style::default());
        let masked = read(&test);
        let row = 360 * 1280 * 4;
        assert_ne!(&masked[row..row + 256], &plain[row..row + 256]);
        assert_eq!(&masked[row + 800..row + 864], &plain[row + 800..row + 864]);
        test.add(Shape::Redact { rect: Rect::new(800.0, 80.0, 90.0, 90.0), mode }, Style::default());
        assert!(read(&test) == masked);
    }
    let compose = || autoreleasepool(|_| flatten_document(&base, 2.0, &doc).unwrap());
    let (w, h, pixels) = try_bgra_pixels(&compose()).unwrap();
    assert_eq!((w, h), (1280, 720));
    assert!(pixels != plain);
    // Paired runs compare both builds byte-for-byte. Only create new
    // files, and keep all readback and I/O outside the timed interval.
    if let Some(path) = std::env::var_os("LUMORA_BENCH_EDITOR_PIXELS") {
        use std::io::Write;
        std::fs::File::create_new(path).unwrap().write_all(&pixels).unwrap();
    }
    measure("flatten_2x_96", compose, |image| {
        let (width, height, actual) = try_bgra_pixels(&image).unwrap();
        assert_eq!((width, height), (w, h));
        assert!(actual == pixels);
    });
}

fn main() {
    println!("metric\tsamples\tp50_ms\tp95_ms");
    editor(32);
    editor(1024);
    #[cfg(target_os = "macos")]
    native();
}
