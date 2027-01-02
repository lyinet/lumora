use super::{Fixture, *};

fn pattern(scale: usize, light: u8, inverted: bool) -> Vec<u8> {
    let mut pixels = Vec::new();
    for y in 0..(16 * scale) {
        for x in 0..(18 * scale) {
            let dark = (x / (6 * scale) == 1) ^ (y / (8 * scale) == 0) ^ inverted;
            let value = if dark { 20 } else { 190 } + light;
            pixels.extend_from_slice(&[value, value, value, 255]);
        }
    }
    pixels
}

fn hash(p: &[u8]) -> PerceptualHash {
    PerceptualHash::from_bgra(18, 16, p).unwrap()
}

fn fake_trash(path: &Path) -> TrashMove {
    let to = path.with_file_name(format!("discarded-{}", path.file_name().unwrap().to_string_lossy()));
    fs::rename(path, &to).unwrap();
    TrashMove::Moved(Some(to))
}

#[test]
fn pixel_hash_is_scale_and_brightness_tolerant_and_validates_lengths() {
    let p = pattern(1, 0, false);
    let a = hash(&p);
    let b = PerceptualHash::from_bgra(36, 32, &pattern(2, 12, false)).unwrap();
    assert_eq!(a.distances(b), (0, 0));
    // Two horizontal transitions per row change direction.
    assert_eq!(a.distances(hash(&pattern(1, 0, true))), (16, 64));
    assert!(PerceptualHash::from_bgra(18, 16, &p[1..]).is_none());
    assert!(PerceptualHash::from_bgra(usize::MAX, 16, &p).is_none());
    assert!(PerceptualHash::from_bgra(8, 8, &[0; 256]).is_none());
}

#[test]
fn no_ocr_or_file_size_gate_and_three_distinct_suggestions() {
    let f = Fixture::new("recommend");
    let mut items = vec![
        f.shot("fav", b"one"),
        f.shot("large", b"many more bytes"),
        f.shot("new", b"new"),
        f.shot("other", b"other"),
        f.shot("bad", b"bad"),
        f.shot("archive", b"archive"),
    ];
    items[0].favorite = true;
    items[1].created_at = 4;
    items[2].created_at = 5;
    items[5].archived = true;
    let discover = |items: &[HistoryItem]| {
        find_visual(items, |path| {
            assert!(!path.ends_with("archive.png"));
            if path.ends_with("bad.png") {
                return None;
            }
            if path.ends_with("large.png") {
                return PerceptualHash::from_bgra(36, 32, &pattern(2, 5, false));
            }
            Some(hash(&pattern(1, 0, path.ends_with("other.png"))))
        })
    };
    for _ in 0..2 {
        let groups = discover(&items);
        assert_eq!(groups.len(), 1);
        let g = &groups[0];
        assert_eq!(g.members().len(), 3);
        assert_eq!(g.visual_score(), Some(100));
        assert_eq!(g.members()[g.favorite_first_index()].item().file_name(), "fav.png");
        assert_eq!(g.members()[g.largest_index()].item().file_name(), "large.png");
        assert_eq!(g.members()[g.newest_index()].item().file_name(), "new.png");
        items.reverse();
    }
}

#[test]
fn no_transitive_chains_and_flat_images_need_compatible_colors_and_aspect() {
    let f = Fixture::new("no-chain");
    let index = f.index(&["a", "b", "c", "red", "wide"]);
    let groups = find_visual(&index.items, |path| {
        let (w, color) = match path.file_stem()?.to_str()? {
            "a" => (18, [0, 0, 0, 255]),
            "b" => (18, [20, 20, 20, 255]),
            "c" => (18, [40, 40, 40, 255]),
            "red" => (18, [0, 0, 255, 255]),
            _ => (36, [0, 0, 0, 255]),
        };
        PerceptualHash::from_bgra(w, 16, &color.repeat(w * 16))
    });
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members().iter().map(|m| m.item().file_name()).collect::<Vec<_>>(), ["a.png", "b.png"]);
}

#[test]
fn checked_subset_protects_keeper_favorites_tags_and_unchecked_rows() {
    let f = Fixture::new("check");
    let mut index = f.index(&["fav", "tag", "keeper", "skip", "take"]);
    index.items[0].favorite = true;
    index.items[1].tags.insert("keep".into());
    let mut plan = Plan::default();
    let group = || find_visual(&index.items, |_| Some(hash(&pattern(1, 0, false)))).pop().unwrap();
    plan.keep_checked(group(), 2, &[true; 4]);
    plan.keep_checked(group(), 5, &[true; 5]);
    plan.keep_checked(group(), 2, &[false; 5]);
    assert_eq!(plan.group_count(), 0);
    plan.keep_checked(group(), 2, &[true, true, true, false, true]);
    assert_eq!(plan.targets().map(HistoryItem::file_name).collect::<Vec<_>>(), ["take.png"]);
    assert_eq!(plan.protected_count(), 2);
    index.items[4].favorite = true;
    let (report, undo) = plan.apply_recoverable(&mut index, |_| panic!("newly protected"));
    assert_eq!((report.moved, report.failures.len(), undo.count()), (0, 1, 0));
}

#[test]
fn recover_complete_pairs_with_original_metadata_and_real_trash_destinations() {
    let f = Fixture::new("visual-restore");
    let mut index = f.index(&["a", "b", "c"]);
    let doc = f.0.join("b.lumora");
    fs::write(&doc, b"editable").unwrap();
    index.items[1].document = Some(doc.clone());
    index.items[1].details.note = "note".into();
    index.items[2].ocr_text = Some("reviewed text".into());
    let original = index.clone();
    let mut plan = Plan::default();
    let group = find_visual(&index.items, |_| Some(hash(&pattern(1, 8, false)))).pop().unwrap();
    assert_eq!(group.favorite_first_index(), group.newest_index());
    plan.keep_checked(group, 0, &[false, true, true]);
    let (report, undo) = plan.apply_recoverable(&mut index, fake_trash);
    assert_eq!((report.moved, index.items.len(), undo.count()), (2, 1, 2));
    assert!(!doc.exists());
    assert_eq!(undo.restore(&mut index), 2);
    assert_eq!(index, original);
    assert_eq!(fs::read(doc).unwrap(), b"editable");
}

#[test]
fn undo_declines_collisions_tampering_and_untracked_moves_independently() {
    let f = Fixture::new("visual-conflicts");
    let mut index = f.index(&["a", "b", "c", "d", "e", "f"]);
    let mut plan = Plan::default();
    plan.keep(find_visual(&index.items, |_| Some(hash(&pattern(1, 0, false)))).pop().unwrap(), 0);
    let (report, undo) = plan.apply_recoverable(&mut index, |path| {
        let moved = fake_trash(path);
        if path.ends_with("e.png") {
            TrashMove::Moved(None)
        } else {
            moved
        }
    });
    assert_eq!((report.moved, undo.count()), (5, 4));
    fs::write(f.0.join("b.png"), b"new capture").unwrap();
    fs::write(f.0.join("c.lumora"), b"new doc").unwrap();
    fs::write(f.0.join("discarded-d.png"), b"changed").unwrap();
    assert_eq!(undo.restore(&mut index), 1);
    assert!(index.get(&f.0.join("f.png")).is_some());
    assert_eq!(fs::read(f.0.join("b.png")).unwrap(), b"new capture");
    assert_eq!(fs::read(f.0.join("c.lumora")).unwrap(), b"new doc");
    for name in ["b", "c", "d", "e"] {
        assert!(f.0.join(format!("discarded-{name}.png")).is_file());
    }
}

#[test]
fn changed_during_decode_is_not_presented() {
    let f = Fixture::new("changed-scan");
    let index = f.index(&["a", "b"]);
    let groups = find_visual(&index.items, |path| {
        if path.ends_with("b.png") {
            fs::write(path, b"replacement").unwrap();
        }
        Some(hash(&pattern(1, 0, false)))
    });
    assert!(groups.is_empty());
}
