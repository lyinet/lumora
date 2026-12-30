//! cargo bench --locked -j 1 -p lumora-ui --bench preview
//! Add -- --first-frame for a short path, shutter timing and card entry check.
//! Run again with --custom-name in a fresh process to time a user template.
//! Add --occupied to reserve the original PNG and the second document.
//! Fixed-template checks use --dense (128 conflicts), --gap (missing #33),
//! --mixed (32 conflicts plus unrelated files), --crowded (over 256 entries)
//! or --early / --sparse (8 / 16 conflicts, document #64, 384 unrelated files).
//! --long and --late-gap cover 512 names, full or missing #385.
//! --overflow extends to 640 names. --mid-gap omits #32 out of 128.
//! --full-window fills 1024 names. --deep-gap and --front-gap omit #769
//! and #33 respectively. --past-window fills 1152 names and --past-gap
//! omits #1089. --past-limit fills 1344 names. --dense-tail appends 256
//! unrelated files after 1024 conflicts. --tail-192, --tail-512 and --tail-704
//! fill the next batch with unrelated files. --split interrupts 1024 conflicts
//! just after entries 256, 512 and 768. --dilute interleaves 128 conflicts
//! with 896 unrelated files.
//! Add --lazy-flight to compare the previous once-per-process flight solve.
//! Add --uncached to --first-frame for the original three independent solves.
//! On an interactive Mac, set LUMORA_BENCH_PREVIEW=1 to include real panels.
//! The native endpoint is AppKit window geometry, not display scanout.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lumora_core::filename::{screenshot_path_on_disk, unique_screenshot_path, DateTimeParts, DEFAULT_TEMPLATE};
use lumora_core::geometry::appkit_rect_to_local_top_down;
use lumora_core::layout::{card_size, first_card_frame, fly_transform, offscreen_left, stack_slots, FlyTransform};
use lumora_core::spring::Spring;
use lumora_core::{Rect, Size};
use lumora_ui::tokens::{motion, size};

const DATE: DateTimeParts = DateTimeParts { year: 2026, month: 12, day: 27, hour: 8, minute: 9, second: 7 };

fn measure(name: &str, run: impl FnMut() -> Duration) {
    let (warmup, samples) = if std::env::args().any(|s| s == "--first-frame") {
        (1, 9)
    } else if std::env::args().any(|s| s == "--bench") {
        (3, 41)
    } else {
        (0, 1)
    };
    sample(name, warmup, samples, run);
}

fn sample(name: &str, warmup: usize, samples: usize, mut run: impl FnMut() -> Duration) {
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

fn screenshot_path(dir: &Path, template: &str) -> PathBuf {
    screenshot_path_on_disk(dir, black_box(template), black_box(&DATE))
}

fn screenshot_path_with(dir: &Path, template: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    unique_screenshot_path(dir, black_box(template), black_box(&DATE), exists)
}

// Replay the same conflicts in memory, keeping every probe observable.
fn naming(dir: &Path, template: &str, expected: &Path, occupied: &[PathBuf]) {
    let build = || {
        screenshot_path_with(black_box(dir), template, |p| {
            let path = black_box(p);
            occupied.iter().any(|file| file.as_os_str() == path.as_os_str())
        })
    };
    assert_eq!(build(), expected);
    measure("preview_name_64", || {
        let start = Instant::now();
        for _ in 0..64 {
            black_box(build());
        }
        start.elapsed()
    });
}

// Baseline from 00d0efa. Start each cold measurement in a fresh process.
fn lazy_flight_duration(spring: Spring) -> f64 {
    use std::sync::OnceLock;

    if spring == motion::FLY {
        static FLIGHT: OnceLock<f64> = OnceLock::new();
        *FLIGHT.get_or_init(|| motion::FLY.settling_time(motion::SETTLE_EPSILON))
    } else {
        spring.settling_time(motion::SETTLE_EPSILON)
    }
}

// shutter::play installs separate x, y and scale animations before the card
// is ordered front. Each crosses spring_animation's runtime parameter boundary.
fn shutter_prep(dir: &Path, template: &str, expected_path: &Path, duration: impl Fn(Spring) -> f64) {
    let flight_durations = || std::array::from_fn(|_| duration(black_box(motion::FLY)));
    // 6980fae's last outside sample was tick 541. Keep its exact time grid.
    let expected = [(0..542).fold(0.0, |t, _| t + 0.001); 3];

    // Portable subset of the synchronous work before presenting a screenshot.
    // The display and capture are inputs. No AppKit, image work or sound.
    let screen = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
    let visible = Rect::new(-1920.0, 20.0, 1920.0, 1060.0);
    let capture = Rect::new(-1600.0, 180.0, 1280.0, 720.0);
    let expected_slot = Rect::new(-1902.0, 38.0, 232.0, 130.5);
    let expected_frame = motion::screenshot_frame(offscreen_left(expected_slot, visible), expected_slot);
    let prepare = || {
        let start = Instant::now();
        let path = black_box(screenshot_path(black_box(dir), template));
        let (screen, visible, capture) = black_box((screen, visible, capture));
        let image = Size::new(capture.width(), capture.height());
        let card = card_size(image, size::CARD_WIDTH, size::CARD_MIN_HEIGHT, size::CARD_MAX_HEIGHT);
        let slot = first_card_frame(visible, card, size::CARD_MARGIN);
        let local = |r| appkit_rect_to_local_top_down(r, screen);
        let transform = black_box(fly_transform(local(capture), local(slot)));
        let durations = black_box(flight_durations());
        let frame = black_box(motion::screenshot_frame(offscreen_left(slot, visible), slot));
        let elapsed = start.elapsed();
        assert_eq!(path, expected_path);
        assert_eq!(slot, expected_slot);
        assert_eq!(transform, FlyTransform { scale: 0.18125, dx: -826.0, dy: 436.75 });
        assert_eq!(durations, expected);
        assert_eq!(frame, expected_frame);
        elapsed
    };
    // Path lookup is warm. Keep the first flight lookup inside this sample
    // so --lazy-flight pays for its initial solve.
    sample("preview_prepare_first", 0, 1, prepare);
    measure("preview_prepare", prepare);

    // Batch the three lookups so clock resolution doesn't dominate hits.
    measure("preview_fly_3x64", || {
        let start = Instant::now();
        let durations = black_box(std::array::from_fn(|_| flight_durations()));
        let elapsed = start.elapsed();
        assert_eq!(durations, [expected; 64]);
        elapsed
    });
}

// c8498ff: the first timer callback evaluated x and y one tick after a
// three-tick lead. Compare only the work needed to derive the visible rect.
fn first_frame() {
    use lumora_core::spring::SpringAnimator;

    let inputs: [_; 128] = std::array::from_fn(|i| {
        let left = [-1920.0, -1919.5, 0.0, 44.0][i % 4];
        let screen = Rect::new(left, 20.0, 1920.0, 1060.0);
        let height = [size::CARD_MIN_HEIGHT, 130.5, size::CARD_MAX_HEIGHT][i % 3];
        let slot = first_card_frame(screen, Size::new(size::CARD_WIDTH, height), size::CARD_MARGIN);
        (offscreen_left(slot, screen), slot, motion::FRAME_TICK)
    });
    let previous = |off: Rect, slot: Rect, elapsed: f64| {
        let sample = |a, b| SpringAnimator::new(motion::CARD, a, b, -3.0 * motion::FRAME_TICK).value(elapsed).round();
        Rect::new(sample(off.min_x(), slot.min_x()), sample(off.min_y(), slot.min_y()), slot.width(), slot.height())
    };
    let expected = inputs.map(|(off, slot, tick)| {
        let rect = previous(off, slot, tick);
        let left = slot.min_x() - size::CARD_MARGIN;
        assert!(previous(off, slot, 0.0).max_x() <= left);
        assert!(rect.max_x() - size::CARD_INSET > left);
        rect
    });
    let time = |place: fn(Rect, Rect, f64) -> Rect| {
        let mut frames = [Rect::ZERO; 128];
        let start = Instant::now();
        for (out, &(off, slot, tick)) in frames.iter_mut().zip(black_box(&inputs)) {
            *out = place(off, slot, tick);
        }
        black_box(&frames);
        let elapsed = start.elapsed();
        assert_eq!(frames, expected);
        elapsed
    };
    measure("preview_tick_128", || time(previous));
    measure("preview_initial_128", || time(|off, slot, _| motion::screenshot_frame(off, slot)));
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
fn native(dir: &Path, template: &str, first_frame: bool) {
    use std::rc::Rc;

    use lumora_ui::quick_access::{CardContent, QuickAccess};
    use lumora_ui::util::{rect, screen_under_mouse};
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
            let visible = rect(screen_under_mouse(mtm).expect("interactive display").visibleFrame());
            let left = visible.min_x();
            let mut landing = None;
            let start = Instant::now();
            quick.push_capture(
                CardContent {
                    id: 1,
                    image: Some(image.clone()),
                    point_size,
                    file: screenshot_path(dir, template),
                    video_duration: None,
                    tutorial: false,
                },
                |slot| landing = Some(slot),
            );
            let windows = app.windows();
            let window = windows
                .iter()
                .find(|w| w.isVisible() && w.level() == NSStatusWindowLevel && w.frame().size.width == size::CARD_WIDTH)
                .expect("Quick Access panel");
            // Check thumbnail geometry at presentation, before pumping the
            // run loop. Keep polling available for older implementations.
            let hidden = || window.frame().origin.x + size::CARD_WIDTH - size::CARD_INSET <= left;
            if first_frame {
                assert!(!hidden());
            } else {
                while hidden() {
                    assert!(start.elapsed() < Duration::from_secs(2), "card did not enter");
                    run_loop.runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.0005));
                }
            }
            let elapsed = start.elapsed();
            window.orderOut(None);
            let slot = landing.unwrap();
            assert_eq!(slot.min_x(), left + size::CARD_MARGIN);
            assert!((window.frame().origin.y - slot.min_y()).abs() <= 1.0);
            if first_frame {
                let expected = motion::screenshot_frame(offscreen_left(slot, visible), slot);
                assert!((window.frame().origin.x - expected.min_x()).abs() <= 1.0);
            }
            elapsed
        })
    });
}

fn main() {
    let short = std::env::args().any(|s| s == "--first-frame");
    println!("metric\tsamples\tp50_ms\tp95_ms");
    let dir = std::env::temp_dir().join(format!("lumora-preview-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("exclusive empty fixture");
    // Reserve a prefix, optionally leave a gap and add unrelated files.
    let tail = std::env::args().find_map(|arg| match arg.as_str() {
        "--tail-192" => Some((192, 320)),
        "--tail-512" => Some((512, 256)),
        "--tail-704" => Some((704, 320)),
        "--dense-tail" => Some((1024, 256)),
        _ => None,
    });
    let split = std::env::args().any(|s| s == "--split");
    let (conflicts, last, unrelated, extra_doc) = std::env::args()
        .find_map(|arg| match arg.as_str() {
            "--dense" => Some((128, 128, 0, None)),
            "--gap" => Some((32, 128, 0, None)),
            "--mixed" => Some((32, 34, 128, None)),
            "--crowded" => Some((128, 128, 384, None)),
            "--early" => Some((8, 8, 384, Some(64))),
            "--sparse" => Some((16, 16, 384, Some(64))),
            "--long" => Some((512, 512, 0, None)),
            "--late-gap" => Some((384, 512, 0, None)),
            "--overflow" => Some((640, 640, 0, None)),
            "--mid-gap" => Some((31, 128, 0, None)),
            "--full-window" | "--split" => Some((1024, 1024, 0, None)),
            "--deep-gap" => Some((768, 1024, 0, None)),
            "--front-gap" => Some((32, 1024, 0, None)),
            "--past-window" => Some((1152, 1152, 0, None)),
            "--past-gap" => Some((1088, 1152, 0, None)),
            "--past-limit" => Some((1344, 1344, 0, None)),
            "--dilute" => Some((128, 128, 896, None)),
            "--quarter" => Some((256, 256, 768, None)),
            "--dilute-gap" => Some((96, 128, 896, None)),
            "--thin" => Some((64, 64, 960, None)),
            "--occupied" => Some((2, 2, 0, None)),
            _ => None,
        })
        .or_else(|| tail.map(|(n, _)| (n, n, 0, None)))
        .unwrap_or((0, 0, 0, None));
    let fixed = conflicts > 2;
    let (template, stem) = if fixed {
        ("{kind}", "Screenshot")
    } else if std::env::args().any(|s| s == "--custom-name") {
        ("{kind}_{YYYY}{MM}{DD}-{hh}{mm}{ss}", "Screenshot_20261227-080907")
    } else {
        (DEFAULT_TEMPLATE, "Lumora 2026-12-27 at 08.09.07")
    };
    let name = |n, ext: &str| {
        if n == 1 {
            dir.join(format!("{stem}.{ext}"))
        } else {
            dir.join(format!("{stem} ({n}).{ext}"))
        }
    };
    let expected = name(conflicts + 1, "png");
    let mut occupied = Vec::new();
    for n in 1..=last {
        if n != conflicts + 1 {
            occupied.push(name(n, if n % 2 == 1 { "png" } else { "lumora" }));
        }
        // Account for previous interruptions when placing the next one.
        if split && matches!(occupied.len(), 256 | 512 | 768) {
            occupied.push(dir.join(format!("split-{n}.png")));
        }
        // Interleave unrelated entries even on insertion-ordered filesystems.
        let others = (n - 1) * unrelated / last..n * unrelated / last;
        occupied.extend(others.map(|i| dir.join(format!("other-{i}.png"))));
    }
    if let Some(n) = extra_doc {
        occupied.push(name(n, "lumora"));
    }
    if let Some((_, count)) = tail {
        occupied.extend((0..count).map(|i| dir.join(format!("tail-{i}.png"))));
    }
    for file in &occupied {
        std::fs::File::create_new(file).unwrap();
    }
    measure("preview_path", || {
        let start = Instant::now();
        let path = black_box(screenshot_path(black_box(&dir), template));
        let elapsed = start.elapsed();
        assert_eq!(path, expected);
        elapsed
    });
    if short {
        if std::env::args().any(|s| s == "--uncached") {
            shutter_prep(&dir, template, &expected, |s| s.settling_time(motion::SETTLE_EPSILON));
        } else if std::env::args().any(|s| s == "--lazy-flight") {
            shutter_prep(&dir, template, &expected, lazy_flight_duration);
        } else {
            shutter_prep(&dir, template, &expected, motion::animation_duration);
        }
        first_frame();
        // The injected in-memory check does not enumerate directory entries.
        if !fixed {
            naming(&dir, template, &expected, &occupied);
        }
    } else {
        layout();
    }
    #[cfg(target_os = "macos")]
    if std::env::var("LUMORA_BENCH_PREVIEW").as_deref() == Ok("1") {
        native(&dir, template, short);
    }
    for file in occupied {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}
