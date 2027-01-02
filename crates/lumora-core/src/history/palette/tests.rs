use super::*;
use crate::color::Grade::{BelowAA, AA, AAA};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

const BLACK: Rgb8 = Rgb8::new(0, 0, 0);
const WHITE: Rgb8 = Rgb8::new(255, 255, 255);
const RED: Rgb8 = Rgb8::new(255, 0, 0);

#[test]
fn hex_rgb_hsl_cover_gray_primaries_and_hue_wrap() {
    let test = |c: Rgb8, hex: &str, rgb: &str, hsl: &str| {
        assert_eq!(c.hex(), hex);
        assert_eq!(c.css_rgb(), rgb);
        assert_eq!(c.css_hsl(), hsl);
    };
    test(BLACK, "#000000", "rgb(0, 0, 0)", "hsl(0, 0%, 0%)");
    test(WHITE, "#FFFFFF", "rgb(255, 255, 255)", "hsl(0, 0%, 100%)");
    test(RED, "#FF0000", "rgb(255, 0, 0)", "hsl(0, 100%, 50%)");
    test(Rgb8::new(51, 102, 153), "#336699", "rgb(51, 102, 153)", "hsl(210, 50%, 40%)");
    assert_eq!(Rgb8::new(0, 255, 0).hsl(), (120., 100., 50.));
    assert_eq!(Rgb8::new(0, 0, 255).hsl(), (240., 100., 50.));
    assert_eq!(Rgb8::new(255, 0, 255).hsl(), (300., 100., 50.));
    assert_eq!(Rgb8::new(255, 0, 1).css_hsl(), "hsl(359.76, 100%, 50%)");
    assert_eq!(Rgb8::new(128, 128, 128).css_hsl(), "hsl(0, 0%, 50.2%)");
    assert_eq!(Rgb8::new(255, 204, 153).hsl(), (30., 100., 80.));
}

#[test]
fn wcag_ratio_is_symmetric_and_grades_use_unrounded_values() {
    for (a, b, ratio, normal, large) in [
        (WHITE, BLACK, 21.0, AAA, AAA),
        (RED, RED, 1.0, BelowAA, BelowAA),
        (RED, WHITE, 3.99848, BelowAA, AA),
        (RED, BLACK, 5.252, AA, AAA),
        (Rgb8::new(118, 118, 118), WHITE, 4.54222, AA, AAA),
        (Rgb8::new(119, 119, 119), WHITE, 4.47809, BelowAA, AA),
        (Rgb8::new(149, 149, 149), WHITE, 2.99535, BelowAA, BelowAA),
    ] {
        let result = a.contrast(b);
        assert_eq!(result, b.contrast(a));
        assert!((result.ratio - ratio).abs() < 0.0001, "{result:?}");
        assert_eq!((result.normal, result.large), (normal, large));
    }
}

#[test]
fn exact_pixels_matte_grid_edges_and_nonfinite_positions() {
    let image = Screenshot::opaque(2, 2, vec![0, 0, 255, 255, 100, 80, 0, 128, 0, 0, 0, 0, 33, 22, 11, 255]);
    assert_eq!(image.pixel(0, 0), Some(RED));
    assert_eq!(image.pixel(1, 0), Some(Rgb8::new(127, 207, 227)));
    assert_eq!(image.pixel(0, 1), Some(WHITE));
    assert_eq!(image.pixel(usize::MAX, 0), None);
    assert_eq!(image.position(0., 0.), Some((0, 0)));
    assert_eq!(image.position(0.9999, 0.5), Some((1, 1)));
    for n in [-0.1, 1., f64::NAN, f64::INFINITY] {
        assert_eq!(image.position(n, 0.), None);
        assert_eq!(image.position(0., n), None);
    }
    let (w, h, loupe) = image.loupe(0, 0);
    assert_eq!((w, h), (108, 108));
    let pixel = |x: usize, y: usize| &loupe[4 * (y * w + x)..][..4];
    assert_eq!(pixel(54, 54), [0, 0, 255, 255]);
    assert_eq!(pixel(42, 54), [48, 48, 48, 255]);
    assert_eq!(pixel(66, 66), [33, 22, 11, 255]);
    assert_eq!(&image.preview().2[4..8], [227, 207, 127, 255]);
}

#[test]
fn selecting_a_pixel_uses_the_original_even_if_preview_omits_it() {
    let mut bgra = [0, 0, 0, 255].repeat(1920);
    bgra[2] = 255;
    let image = Screenshot::opaque(1920, 1, bgra);
    let (w, h, preview) = image.preview();
    assert_eq!((w, h), (960, 1));
    assert_eq!(&preview[0..4], [0, 0, 0, 255]);
    assert_eq!(image.pixel(0, 0), Some(RED));
    assert_eq!(image.position(0.99999, 0.5), Some((1919, 0)));
}

fn folder() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir =
        std::env::temp_dir().join(format!("palette-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn create_rename_replace_remove_and_delete_survive_reopen() {
    let dir = folder();
    let path = dir.join(FILE_NAME);
    let open = || Library::open(path.clone()).unwrap();
    let mut book = open();
    assert!(!path.exists());
    book.apply(Edit::Create("  日光  ".into(), RED)).unwrap();
    book.apply(Edit::Add(0, WHITE)).unwrap();
    book.apply(Edit::Create("Night".into(), BLACK)).unwrap();
    book.apply(Edit::Rename(0, "朝霞".into())).unwrap();
    book.apply(Edit::Replace(0, 1, BLACK)).unwrap();
    let mut book = open();
    assert_eq!(
        book.palettes(),
        [
            Palette { name: "朝霞".into(), colors: vec![RED, BLACK] },
            Palette { name: "Night".into(), colors: vec![BLACK] },
        ]
    );
    book.apply(Edit::Remove(0, 0)).unwrap();
    book.apply(Edit::Delete(1)).unwrap();
    assert_eq!(open().palettes(), [Palette { name: "朝霞".into(), colors: vec![BLACK] }]);
    book.apply(Edit::Remove(0, 0)).unwrap();
    assert!(open().palettes()[0].colors.is_empty());
    book.apply(Edit::Delete(0)).unwrap();
    assert!(open().palettes().is_empty());
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn rejected_edits_and_external_changes_preserve_disk_and_memory() {
    let dir = folder();
    let path = dir.join(FILE_NAME);
    let mut book = Library::open(path.clone()).unwrap();
    book.apply(Edit::Create("Summer".into(), RED)).unwrap();
    let before = fs::read(&path).unwrap();
    for (edit, reason) in [
        (Edit::Create("summer".into(), WHITE), Error::DuplicateName),
        (Edit::Rename(0, " ".into()), Error::Name),
        (Edit::Rename(0, "two\nlines".into()), Error::Name),
        (Edit::Rename(0, "色".repeat(MAX_NAME + 1)), Error::Name),
        (Edit::Add(0, RED), Error::DuplicateColor),
        (Edit::Delete(1), Error::Selection),
        (Edit::Replace(0, 1, WHITE), Error::Selection),
        (Edit::Remove(0, usize::MAX), Error::Selection),
    ] {
        assert_eq!(book.apply(edit), Err(reason));
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    let mut other = Library::open(path.clone()).unwrap();
    other.apply(Edit::Add(0, WHITE)).unwrap();
    assert_eq!(book.apply(Edit::Delete(0)), Err(Error::Changed));
    assert_eq!(book.palettes()[0].colors, [RED]);
    assert_eq!(Library::open(path.clone()).unwrap().palettes(), other.palettes());
    for invalid in [
        br#"{"version":2,"palettes":[]}"#.as_slice(),
        br#"{"version":1,"palettes":[],"future":true}"#,
        br##"{"version":1,"palettes":[{"name":"A","colors":["#xyz"]}]}"##,
        b"unreadable",
    ] {
        fs::write(&path, invalid).unwrap();
        assert!(matches!(Library::open(path.clone()), Err(Error::Read)));
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
