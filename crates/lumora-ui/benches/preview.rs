//! cargo bench --locked -j 1 -p lumora-ui --bench preview
//! On an interactive Mac, set LUMORA_BENCH_PREVIEW=1 to include real panels.
//! The native endpoint is AppKit window geometry, not display scanout.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lumora_core::filename::{render, unique_path, CaptureKind, DateTimeParts, DEFAULT_TEMPLATE};
use lumora_core::layout::{card_size, first_card_frame, offscreen_left, stack_slots};
use lumora_core::lumora_doc::pair_taken;
use lumora_core::{Rect, Size};
use lumora_ui::tokens::size;

const DATE: DateTimeParts = DateTimeParts { year: 2026, month: 12, day: 27, hour: 8, minute: 9, second: 7 };

fn measure(name: &str, mut run: impl FnMut() -> Duration) {
    let (warmup, samples) = if std::env::args().any(|s| s == "--bench") { (3, 41) } else { (0, 1) };
    let mut times = Vec::with_capacity(samples);
    for i in 0..warmup + samples {
        let elapsed = run();
        if i >= warmup {
            times.push(elapsed.as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times[(samples * 95).div_ceil(100) - 1];
    println!("{name}\t{samples}\t{:.6}\t{p95:.6}", times[samples / 2]);
}

fn screenshot_path(dir: &Path) -> PathBuf {
    let stem = render(black_box(DEFAULT_TEMPLATE), black_box(&DATE), CaptureKind::Screenshot);
    unique_path(dir, &stem, CaptureKind::Screenshot.extension(), |p| pair_taken(p, Path::exists))
}

// One new card and two existing cards. Batch only the very short layout
// calculation so that the clock resolution doesn't dominate the sample.
fn layout() {
    let screen = Rect::new(-1920.0, 20.0, 1920.0, 1060.0);
    let image = Size::new(1280.0, 720.0);
    let older = [Size::new(232.0, 96.0), Size::new(232.0, 196.0)];
    measure("preview_layout_128", || {
        let mut results = [(Rect::ZERO, Rect::ZERO, [Rect::ZERO; 3]); 128];
        let start = Instant::now();
        for result in &mut results {
            let visible = black_box(screen);
            let card = card_size(black_box(image), size::CARD_WIDTH, size::CARD_MIN_HEIGHT, size::CARD_MAX_HEIGHT);
            let slot = first_card_frame(visible, card, size::CARD_MARGIN);
            let sizes = std::iter::once(card).chain(black_box(older));
            let mut frames = stack_slots(visible, sizes, size::CARD_MARGIN, size::CARD_SPACING);
            *result = (slot, offscreen_left(slot, visible), std::array::from_fn(|_| frames.next().unwrap()));
        }
        black_box(&results);
        let elapsed = start.elapsed();
        for (slot, off, frames) in results {
            assert_eq!(slot, Rect::new(-1902.0, 38.0, 232.0, 130.5));
            assert_eq!(off, Rect::new(-2176.0, 38.0, 232.0, 130.5));
            assert_eq!(frames, [slot, Rect::new(-1902.0, 180.5, 232.0, 96.0), Rect::new(-1902.0, 288.5, 232.0, 196.0)]);
        }
        elapsed
    });
}

#[cfg(target_os = "macos")]
fn native(dir: &Path) {
    use std::rc::Rc;

    use lumora_ui::quick_access::{CardContent, QuickAccess};
    use lumora_ui::util::screen_under_mouse;
    use objc2::{rc::autoreleasepool, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSStatusWindowLevel};
    use objc2_foundation::{NSDate, NSRunLoop};

    let mtm = MainThreadMarker::new().expect("AppKit main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.finishLaunching();
    let run_loop = NSRunLoop::currentRunLoop();
    let pixels = [176, 96, 32, 255].repeat(2560 * 1440);
    let image = lumora_capture::image::from_bgra(2560, 1440, &pixels).unwrap();
    let point_size = Size::new(1280.0, 720.0);
    measure("preview_card_entry", || {
        autoreleasepool(|_| {
            let quick = QuickAccess::new(mtm, Rc::new(|_| {}), 5.0);
            let left = screen_under_mouse(mtm).expect("interactive display").visibleFrame().origin.x;
            let mut landing = None;
            let start = Instant::now();
            quick.push_capture(
                CardContent {
                    id: 1,
                    image: Some(image.clone()),
                    point_size,
                    file: screenshot_path(dir),
                    video_duration: None,
                    tutorial: false,
                },
                |slot| landing = Some(slot),
            );
            let window = app
                .windows()
                .iter()
                .find(|w| w.isVisible() && w.level() == NSStatusWindowLevel && w.frame().size.width == size::CARD_WIDTH)
                .expect("Quick Access panel");
            // Let the real WindowSpring timer run. Wait for the thumbnail, not
            // the panel's shadow or glass border, to enter the visible frame.
            let hidden = || window.frame().origin.x + size::CARD_WIDTH - size::CARD_INSET <= left;
            assert!(hidden(), "panel must start off-screen");
            while hidden() {
                assert!(start.elapsed() < Duration::from_secs(2), "card did not enter");
                run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.0005));
            }
            let elapsed = start.elapsed();
            window.orderOut(None);
            let slot = landing.unwrap();
            assert_eq!(slot.min_x(), left + size::CARD_MARGIN);
            assert!((window.frame().origin.y - slot.min_y()).abs() <= 1.0);
            elapsed
        })
    });
}

fn main() {
    println!("metric\tsamples\tp50_ms\tp95_ms");
    let dir = std::env::temp_dir().join(format!("lumora-preview-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("exclusive empty fixture");
    let expected = dir.join("Lumora 2026-12-27 at 08.09.07.png");
    measure("preview_path", || {
        let start = Instant::now();
        let path = black_box(screenshot_path(black_box(&dir)));
        let elapsed = start.elapsed();
        assert_eq!(path, expected);
        elapsed
    });
    layout();
    #[cfg(target_os = "macos")]
    if std::env::var("LUMORA_BENCH_PREVIEW").as_deref() == Ok("1") {
        native(&dir);
    }
    std::fs::remove_dir(dir).unwrap();
}
