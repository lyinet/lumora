use super::*;

fn frame(width: usize, rows: &[u8]) -> Frame {
    let mut bgra = Vec::new();
    for &r in rows {
        bgra.extend([1, 2, r, 255].repeat(width));
    }
    Frame { width, height: rows.len(), bgra }
}

fn preview(frames: Vec<Frame>, gap: usize) -> Preview {
    Preview {
        selection: Selection(Vec::new()),
        suggestions: vec![0; frames.len()],
        layout: Layout { gap, background: [10, 20, 30] },
        frames,
    }
}

#[test]
fn layout_checks_both_fields_and_preserves_rgb_order() {
    let layout = Layout::parse(" 4096 ", " #f0Ad01 ").unwrap();
    assert_eq!(layout, Layout { gap: MAX_GAP, background: [240, 173, 1] });
    for gap in ["", "-1", "4097", "3.5", "999999999999999999999"] {
        assert_eq!(Layout::parse(gap, "#ffffff"), None);
    }
    for color in ["001122", "#fff", "#fffggg", "#1234567", "#+00000", "#滚动"] {
        assert_eq!(Layout::parse("0", color), None);
    }
}

#[test]
fn exact_suffix_handles_repeated_rows_and_skips_unreliable_matches() {
    let upper = frame(2, &[9, 0, 1, 0, 1, 0]);
    assert_eq!(overlap(&upper, &frame(2, &[0, 1, 0, 1, 0, 8])), 5);
    assert_eq!(overlap(&upper, &frame(2, &[0, 1, 0, 8])), 3);
    assert_eq!(overlap(&upper, &frame(2, &[0, 1, 0])), 0);
    assert_eq!(overlap(&upper, &frame(1, &[1, 0, 9])), 0);
    assert_eq!(overlap(&frame(2, &[1, 1, 1]), &frame(2, &[1, 1, 9])), 0);
    assert_eq!(overlap(&upper, &frame(2, &[0, 9])), 0);
    let mut different = frame(2, &[1, 0, 8]);
    different.bgra[7] = 254;
    assert_eq!(overlap(&upper, &different), 0);
}

#[test]
fn suggestions_match_exhaustive_short_binary_strips() {
    let strips: Vec<_> = (1..=5)
        .flat_map(|n| {
            (0..1 << n).map(move |bits| {
                let rows = (0..n).map(|i| ((bits >> i) & 1) as u8).collect::<Vec<_>>();
                frame(1, &rows)
            })
        })
        .collect();
    for a in &strips {
        for b in &strips {
            let count =
                (0..=a.height.min(b.height)).rev().find(|n| a.bgra[(a.height - n) * 4..] == b.bgra[..n * 4]).unwrap();
            let expected = if count == b.height || (1..count).all(|i| b.row(i) == b.row(0)) { 0 } else { count };
            assert_eq!(overlap(a, b), expected);
        }
    }
}

#[test]
fn output_centers_blends_premultiplied_bgra_and_crops_only_the_requested_rows() {
    let mut top = frame(1, &[99, 98]);
    top.bgra = vec![3, 2, 1, 128, 0, 0, 0, 0];
    let plan = preview(vec![top, frame(3, &[99, 7]), frame(2, &[8])], 1).compose(vec![0, 1, 0]).unwrap();
    assert_eq!(plan.dimensions(), (3, 6));
    let mut rgb = Vec::new();
    plan.write_rgb(&mut rgb).unwrap();
    let background = [10, 20, 30];
    let blank = [background; 3];
    let expected = [
        [background, [6, 12, 18], background],
        blank,
        blank,
        [[7, 2, 1]; 3],
        blank,
        [[8, 2, 1], [8, 2, 1], background],
    ];
    assert_eq!(rgb, expected.as_flattened().as_flattened());
}

#[test]
fn bad_trims_and_large_or_sparse_canvases_are_rejected_before_writing() {
    let pair = preview(vec![frame(1, &[1]), frame(1, &[2, 3])], 0);
    for trims in [vec![], vec![0], vec![1, 0], vec![0, 2], vec![0, usize::MAX], vec![0, 1, 0]] {
        assert_eq!(pair.dimensions(&trims), Err(Error::Crop));
    }
    assert_eq!(pair.dimensions(&[0, 0]), Ok((1, 3)));
    let sparse = preview(vec![frame(8192, &[0]), frame(1, &[0; 16_384])], 0);
    assert_eq!(sparse.dimensions(&[0, 0]), Err(Error::Size));
    assert_eq!(sparse.dimensions(&[0, 1]), Ok((8192, 16_384)));
    let tall = preview((0..MAX_IMAGES).map(|_| frame(1, &[0])).collect(), MAX_GAP);
    assert_eq!(tall.dimensions(&[0; MAX_IMAGES]), Err(Error::Size));
}

#[test]
fn bounded_read_preserves_bytes_and_rejects_a_replacement() {
    let dir = std::env::temp_dir().join(format!("png-read-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("synthetic.png");
    let header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x03";
    fs::write(&path, header).unwrap();
    let expected = identity(&path).unwrap();
    let bytes = read_png(&path, expected).unwrap();
    assert_eq!(png_dimensions(&bytes), Some((2, 3)));
    assert_eq!(bytes, header);
    assert_eq!(fs::read(&path).unwrap(), header);
    assert_eq!(identity(&path), Some(expected));
    let prior = dir.join("prior.png");
    fs::rename(&path, &prior).unwrap();
    fs::write(&path, b"replacement").unwrap();
    assert_eq!(read_png(&path, expected), Err(Error::Changed));
    assert_eq!(fs::read(&prior).unwrap(), header);
    fs::remove_file(prior).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn decoder_is_bounded_by_headers_and_must_match_them_exactly() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir =
        std::env::temp_dir().join(format!("long-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("synthetic.png");
    let input = |width: u32, height: u32| {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        fs::write(&path, bytes).unwrap();
        Selection(vec![(path.clone(), identity(&path).unwrap()); 2])
    };
    let layout = Layout::parse("0", "#ffffff").unwrap();
    assert!(matches!(input(90_000, 90_000).prepare(layout, |_| panic!()), Err(Error::Size)));
    assert!(matches!(input(2, 3).prepare(layout, |_| Some((3, 2, vec![0; 24]))), Err(Error::Decode)));
    assert!(matches!(input(2, 3).prepare(layout, |_| Some((2, 3, vec![0; 23]))), Err(Error::Decode)));
    let stale = input(1, 1);
    fs::remove_file(&path).unwrap();
    assert!(matches!(stale.prepare(layout, |_| panic!()), Err(Error::Changed)));
    fs::remove_dir(dir).unwrap();
}
