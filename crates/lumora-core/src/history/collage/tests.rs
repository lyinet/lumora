use super::*;
use crate::history::{FileMeta, Filter, HistoryItem};
use std::rc::Rc;

fn search(n: usize, mixed: bool) -> HistorySearch {
    let items = (0..n)
        .map(|i| {
            let kind = if mixed && i == 1 { ItemKind::Recording } else { ItemKind::Screenshot };
            HistoryItem::new(
                PathBuf::from(format!("synthetic-{i}.png")),
                kind,
                FileMeta { created: 1, modified: 1, len: 1 },
            )
        })
        .collect();
    let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
    for i in 0..n {
        search.set_selected(i, true);
    }
    search
}

#[test]
fn accepts_only_two_through_nine_screenshots() {
    for n in 0..=10 {
        assert_eq!(search(n, false).checked_collage().is_some(), (2..=9).contains(&n));
    }
    assert!(search(3, true).checked_collage().is_none());
}

fn preview(sizes: &[(usize, usize)]) -> Preview {
    let frames = sizes
        .iter()
        .enumerate()
        .map(|(i, &(width, height))| Frame { width, height, bgra: [1, 2, 10 + i as u8, 255].repeat(width * height) })
        .collect::<Vec<_>>();
    let path = Path::new(file!());
    let id = SourceFile::of(path).unwrap();
    let sources = (0..frames.len()).map(|i| (PathBuf::from(format!("fake/样本{i}.png")), id)).collect();
    Preview { selection: long_image::Selection(sources), frames: frames.into() }
}

fn no_titles(p: &Preview, mode: Mode, gap: &str) -> Result<Composition, Problem> {
    p.compose(mode, Layout::parse(gap, "#0a1b2c").unwrap(), &vec![Title::Hidden; p.frames.len()], |_, _, _, _| {
        panic!("no titles")
    })
}

#[test]
fn original_size_centering_gaps_and_partial_rows_in_all_modes() {
    let p = preview(&[(3, 2), (1, 1), (3, 2)]);
    for (mode, size) in [(Mode::Grid, (8, 6)), (Mode::Horizontal, (13, 2)), (Mode::Vertical, (3, 10))] {
        let image = no_titles(&p, mode, "2").unwrap();
        assert_eq!(image.dimensions(), size);
        let mut rgb = Vec::new();
        image.write_rgb(&mut rgb).unwrap();
        assert_eq!(rgb.len(), (size.0 * size.1 * 3) as usize);
        let (w, h, thumb) = image.thumbnail();
        assert_eq!((w, h), (size.0 as usize, size.1 as usize));
        for (pixel, bgra) in rgb.chunks_exact(3).zip(thumb.chunks_exact(4)) {
            assert_eq!(bgra, [pixel[2], pixel[1], pixel[0], 255]);
        }
        if mode == Mode::Grid {
            let pixel = |x: usize, y: usize| &rgb[(y * w + x) * 3..][..3];
            assert_eq!(pixel(2, 1), [10, 2, 1]);
            assert_eq!(pixel(3, 1), [10, 27, 44]);
            assert_eq!(pixel(5, 0), [10, 27, 44]);
            assert_eq!(pixel(6, 0), [11, 2, 1]);
            assert_eq!(pixel(2, 3), [10, 27, 44]);
            assert_eq!(pixel(2, 4), [12, 2, 1]);
            assert_eq!(pixel(6, 5), [10, 27, 44]);
        }
    }
    for (n, size) in [(2, (2, 1)), (4, (2, 2)), (5, (3, 2)), (7, (3, 3)), (9, (3, 3))] {
        assert_eq!(no_titles(&preview(&vec![(1, 1); n]), Mode::Grid, "0").unwrap().dimensions(), size);
    }
}

#[test]
fn mixed_titles_use_basename_unicode_and_one_aligned_strip() {
    let p = preview(&[(192, 2); 3]);
    let titles = [Title::FileName, Title::Hidden, Title::Custom(" 版本 B 🎨 ".into())];
    let mut seen = Vec::new();
    let image = p
        .compose(Mode::Horizontal, Layout::parse("1", "#ffffff").unwrap(), &titles, |text, w, h, dark| {
            assert_eq!((w, h, dark), (192, 36, true));
            seen.push(text.to_owned());
            Some([0, 0, 0, 128].repeat(w * h))
        })
        .unwrap();
    assert_eq!(seen, ["样本0.png", "版本 B 🎨"]);
    assert_eq!(image.dimensions(), (578, 38));
    let mut rgb = Vec::new();
    image.write_rgb(&mut rgb).unwrap();
    for (x, color) in [(0, [127; 3]), (192, [255; 3]), (193, [255; 3]), (386, [127; 3])] {
        assert_eq!(&rgb[x * 3..][..3], color);
    }
    for i in 0..3 {
        assert_eq!(&rgb[(36 * 578 + 193 * i) * 3..][..3], [10 + i as u8, 2, 1]);
    }
}

#[test]
fn invalid_titles_and_failed_rasterization_never_export_blank_captions() {
    let p = preview(&[(2, 1); 2]);
    let layout = Layout::parse("0", "#000000").unwrap();
    for s in [" ".into(), "x\ny".into(), "图".repeat(MAX_TITLE + 1)] {
        assert!(matches!(
            p.compose(Mode::Grid, layout, &[Title::Hidden, Title::Custom(s)], |_, _, _, _| None),
            Err(Problem::Title(1))
        ));
    }
    for bad in [None, Some(vec![0; 4])] {
        let result =
            p.compose(Mode::Grid, layout, &[Title::Custom("图".repeat(MAX_TITLE)), Title::Hidden], |_, _, _, dark| {
                assert!(!dark);
                bad.clone()
            });
        assert!(matches!(result, Err(Problem::Render)));
    }
}

#[test]
fn sparse_and_oversize_layouts_are_rejected_before_caption_drawing() {
    let sparse = preview(&[(8192, 1), (1, 16384)]);
    assert!(matches!(no_titles(&sparse, Mode::Grid, "0"), Err(Problem::Size)));
    let wide = preview(&[(50_000, 1); 2]);
    assert!(matches!(no_titles(&wide, Mode::Horizontal, "1"), Err(Problem::Size)));
    let sheet = no_titles(&wide, Mode::Horizontal, "0").unwrap();
    assert_eq!(sheet.dimensions(), (100_000, 1));
    assert_eq!(sheet.thumbnail().2.len(), 1024 * 4);
}

#[test]
fn missing_replaced_and_unverified_slots_are_all_identified() {
    let dir = std::env::temp_dir().join(format!("collage-sources-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let original = dir.join("a.png");
    let missing = dir.join("b.png");
    let replacement = dir.join("c.png");
    fs::write(&original, b"old").unwrap();
    let id = SourceFile::of(&original);
    fs::write(&replacement, b"new").unwrap();
    fs::rename(&replacement, &original).unwrap();
    let selection = Selection(vec![(missing.clone(), id), (original.clone(), id), (original.clone(), None)]);
    assert_eq!(
        selection.issues(),
        [
            Issue { index: 0, path: missing, kind: IssueKind::Missing },
            Issue { index: 1, path: original.clone(), kind: IssueKind::Replaced },
            Issue { index: 2, path: original.clone(), kind: IssueKind::Unverified },
        ]
    );
    assert!(matches!(selection.prepare(|_| panic!("must not decode")), Err(Error::Changed)));
    fs::remove_file(original).unwrap();
    fs::remove_dir(dir).unwrap();
}
