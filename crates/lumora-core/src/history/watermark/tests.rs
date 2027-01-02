use super::*;

fn glyph(text: &str, font: usize) -> Option<(usize, usize, Vec<u8>)> {
    assert_eq!((text, font), ("A字", 16));
    let mut pixels = vec![0; 5 * 4 * 4];
    pixels[24..36].copy_from_slice(&[20, 40, 60, 255, 0, 0, 0, 0, 20, 40, 60, 255]);
    pixels[44..48].copy_from_slice(&[0, 10, 20, 40]);
    Some((5, 4, pixels))
}

fn draft() -> Draft {
    Draft { text: " A字 ".into(), font: "16".into(), margin: "1".into(), opacity: "50".into(), ..Draft::default() }
}

#[test]
fn nine_anchors_trim_padding_and_match_every_exported_channel() {
    for (position, (x, y)) in
        [(1, 1), (4, 1), (8, 1), (1, 3), (4, 3), (8, 3), (1, 6), (4, 6), (8, 6)].into_iter().enumerate()
    {
        let stamp = Draft { position, ..draft() }.rasterize(glyph).unwrap();
        let mut frame = Frame { width: 12, height: 9, bgra: [10, 20, 30, 255].repeat(108) };
        assert_eq!(stamp.origin(&frame), Ok((x, y)));
        stamp.paint(&mut frame, x, y);
        let (w, h, preview) = thumbnail(&frame);
        let mut bytes = Vec::new();
        Composition(frame).write_rgba(&mut bytes).unwrap();
        assert_eq!((w, h, bytes.len()), (12, 9, 432));
        for (i, (a, b)) in preview.chunks_exact(4).zip(bytes.chunks_exact(4)).enumerate() {
            let expected = match (i % w, i / w) {
                (px, py) if py == y && (px == x || px == x + 2) => [15, 30, 45, 255],
                (px, py) if py == y + 1 && px == x => [9, 23, 38, 255],
                _ => [10, 20, 30, 255],
            };
            assert_eq!(a, expected, "position {position}, pixel {i}");
            assert_eq!(b, [a[2], a[1], a[0], a[3]]);
        }
    }
}

#[test]
fn transparent_pixels_stay_transparent_and_center_ignores_edge_margin() {
    let stamp = Draft { position: 4, margin: "4096".into(), ..draft() }.rasterize(glyph).unwrap();
    let mut frame = Frame { width: 3, height: 2, bgra: vec![0; 24] };
    assert_eq!(stamp.origin(&frame), Ok((0, 0)));
    assert_eq!(draft().rasterize(glyph).unwrap().origin(&frame), Err(Failure::DoesNotFit));
    stamp.paint(&mut frame, 0, 0);
    let mut out = Vec::new();
    Composition(frame).write_rgba(&mut out).unwrap();
    assert_eq!(&out[..8], &[60, 40, 20, 128, 0, 0, 0, 0]);
    assert_eq!(&out[12..16], &[128, 64, 0, 20]);
}

#[test]
fn malformed_fields_never_draw_and_invisible_or_invalid_rasters_cannot_export() {
    for (bad, reason) in [
        (Draft { text: " ".into(), ..draft() }, Invalid::Text),
        (Draft { text: "字".repeat(121), ..draft() }, Invalid::Text),
        (Draft { text: "a\nb".into(), ..draft() }, Invalid::Text),
        (Draft { position: 9, ..draft() }, Invalid::Position),
        (Draft { opacity: "0".into(), ..draft() }, Invalid::Opacity),
        (Draft { opacity: "101".into(), ..draft() }, Invalid::Opacity),
        (Draft { font: "5".into(), ..draft() }, Invalid::Font),
        (Draft { font: "257".into(), ..draft() }, Invalid::Font),
        (Draft { margin: "-1".into(), ..draft() }, Invalid::Margin),
        (Draft { margin: "4097".into(), ..draft() }, Invalid::Margin),
    ] {
        assert_eq!(bad.rasterize(|_, _| panic!("unexpected render")).err(), Some(reason));
    }
    for raster in [None, Some((1, 1, vec![0; 4])), Some((3, 2, vec![255; 4])), Some((usize::MAX, 2, vec![]))] {
        assert_eq!(draft().rasterize(|_, _| raster).err(), Some(Invalid::Raster));
    }
}

#[test]
fn large_preview_samples_the_painted_source_including_the_last_row() {
    let mut frame = Frame { width: 2240, height: 1040, bgra: vec![0; 2240 * 1040 * 4] };
    let stamp = Draft { margin: "0".into(), ..draft() }.rasterize(|_, _| Some((2, 2, vec![255; 16]))).unwrap();
    let (x, y) = stamp.origin(&frame).unwrap();
    stamp.paint(&mut frame, x, y);
    let (w, h, preview) = thumbnail(&frame);
    assert_eq!((w, h), (1120, 520));
    assert_eq!(preview.chunks_exact(4).filter(|p| p[3] != 0).count(), 1);
    assert_eq!(&preview[preview.len() - 4..], &[128; 4]);
}

#[test]
fn unicode_line_and_paragraph_separators_are_rejected_before_drawing() {
    let mut drawn = Vec::new();
    let mut accepted = Vec::new();
    for separator in ['\u{2028}', '\u{2029}'] {
        for text in [format!("A{separator}字"), format!("{separator}A字"), format!("A字{separator}")] {
            let input = Draft { text, ..draft() };
            let result = input.rasterize(|line, _| {
                drawn.push(line.to_owned());
                Some((1, 1, vec![255; 4]))
            });
            if result.err() != Some(Invalid::Text) {
                accepted.push(input.text);
            }
        }
    }
    assert!(accepted.is_empty(), "accepted {accepted:?}, rasterized {drawn:?}");
    assert!(drawn.is_empty());

    // Ordinary Unicode spaces and text in mixed scripts are still one line.
    let valid = Draft { text: " A\u{3000}字 ".into(), ..draft() };
    assert!(valid
        .rasterize(|line, _| {
            assert_eq!(line, "A\u{3000}字");
            Some((1, 1, vec![255; 4]))
        })
        .is_ok());
}
