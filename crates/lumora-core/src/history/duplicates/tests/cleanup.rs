use super::{Fixture, *};

fn image(contrast: u8, inverted: bool) -> PerceptualHash {
    let mut pixels = Vec::new();
    for y in 0..16 {
        for x in 0..18 {
            let v = if (x < 9) ^ (y < 8) ^ inverted { 128 + contrast } else { 128 - contrast };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    PerceptualHash::from_bgra(18, 16, &pixels).unwrap()
}

fn trash(path: &Path) -> TrashMove {
    let dest = path.with_file_name(format!("recycled-{}", path.file_name().unwrap().to_string_lossy()));
    assert!(!dest.exists());
    fs::rename(path, &dest).unwrap();
    TrashMove::Moved(Some(dest))
}

#[test]
fn joint_evidence_stable_across_input_order_and_three_distinct_keepers() {
    let f = Fixture::new("joint");
    let mut rows = vec![
        f.shot("star", b"favorite"),
        f.shot("sharp", b"s"),
        f.shot("newest", b"largest file by far"),
        f.shot("different-text", b"text"),
        f.shot("different-layout", b"layout"),
        f.shot("archive", b"archive"),
    ];
    for row in &mut rows {
        row.ocr_text = Some("Invoice 2027 一月 明细 项目 number 225".into());
    }
    rows[0].favorite = true;
    rows[1].ocr_text = Some("INVOICE2027 一月明细项目 NUMBER 226".into());
    rows[2].created_at = 9;
    rows[3].ocr_text = Some("Completely unrelated 聊天消息 另一张截图".into());
    rows[5].archived = true;
    for _ in 0..rows.len() {
        rows.rotate_left(1);
        let mut groups = find_cleanup(&rows, |path| {
            assert!(!path.ends_with("archive.png"));
            Some(image(if path.ends_with("sharp.png") { 115 } else { 40 }, path.ends_with("different-layout.png")))
        });
        assert_eq!(groups.len(), 1);
        let group = groups.pop().unwrap();
        assert_eq!(
            group.members().iter().map(|m| m.item().file_name()).collect::<Vec<_>>(),
            ["star.png", "newest.png", "sharp.png"]
        );
        let evidence = group.cleanup_evidence().unwrap();
        assert!(!evidence.identical);
        assert!((92..100).contains(&evidence.ocr.unwrap()));
        assert_eq!(group.visual_score(), Some(100));
        assert_eq!((group.favorite_first_index(), group.newest_index(), evidence.sharpest), (0, 1, 2));
    }
}

#[test]
fn no_transitive_bridge_and_no_ocr_only_group() {
    let f = Fixture::new("bridge");
    let mut rows = Vec::new();
    for (i, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
        let mut row = f.shot(name, name.as_bytes());
        let start = (i % 3) * 3;
        row.ocr_text = Some("abcdefghijklmnopqrstuvwxyz"[start..start + 20].into());
        rows.push(row);
    }
    let groups = find_cleanup(&rows, |p| Some(image(75, p.ends_with("d.png"))));
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].members().len(), 2);
    assert_eq!(groups[0].cleanup_evidence().unwrap().ocr, Some(83));
    assert!(find_cleanup(&rows, |_| None).is_empty());
}

#[test]
fn exact_bytes_survive_missing_thumbnail_and_short_text_uses_stricter_visual_gate() {
    let f = Fixture::new("short");
    let mut rows = f.index(&["a", "b"]).items;
    rows[0].ocr_text = Some("manually corrected".into());
    rows[1].ocr_text = Some("unrelated transcript".into());
    let group = find_cleanup(&rows, |_| None).pop().unwrap();
    assert!(group.cleanup_evidence().unwrap().identical);
    rows[1] = f.shot("c", b"no OCR");
    let group = find_cleanup(&rows, |_| Some(image(80, false))).pop().unwrap();
    assert_eq!(group.cleanup_evidence().unwrap().ocr, None);
    assert_eq!(group.cleanup_evidence().unwrap().sharpest, 0);
    assert_eq!(group.members()[0].item().file_name(), "a.png");
}

fn plan(index: &HistoryIndex) -> Plan {
    let mut plan = Plan::default();
    for group in find_cleanup(&index.items, |_| None) {
        let keep = group.favorite_first_index();
        let checked = vec![true; group.members().len()];
        plan.keep_checked(group, keep, &checked);
    }
    plan
}

#[test]
fn undo_restores_original_order_metadata_sidecar_and_favorites_from_actual_receipts() {
    let f = Fixture::new("batch");
    let mut index = f.index(&["z", "star", "a", "second-star", "tagged"]);
    index.items[1].favorite = true;
    index.items[3].favorite = true;
    index.items[4].tags.insert("manual".into());
    index.items[0].details.note = "keep this 笔记".into();
    index.items[0].ocr_text = Some("corrected text".into());
    let doc = doc_path_for(&index.items[0].path);
    fs::write(&doc, b"layers").unwrap();
    index.items[0].document = Some(doc.clone());
    let original = index.clone();
    let file = f.0.join("history.json");
    index.save(&file).unwrap();
    let before = fs::read(&file).unwrap();
    let batch = plan(&index).recycle(&mut index, &file, trash).unwrap();
    assert_eq!(batch.count(), 2);
    assert_eq!(index.items.len(), 3);
    assert!(index.items.iter().all(|row| protected(row) && row.path.exists()));
    assert!(!doc.exists());
    for row in batch.items() {
        assert!(!row.path.exists());
        assert_eq!(fs::read(f.0.join(format!("recycled-{}", row.file_name()))).unwrap(), b"same");
    }
    batch.restore(&mut index, &file).unwrap();
    assert_eq!(index, original);
    assert_eq!(fs::read(file).unwrap(), before);
    assert_eq!(fs::read(doc).unwrap(), b"layers");
}

#[test]
fn failed_sidecar_move_rolls_back_whole_batch_and_undo_collision_is_retryable() {
    let f = Fixture::new("refusal");
    let mut index = f.index(&["a", "b", "c"]);
    let doc = doc_path_for(&index.items[2].path);
    fs::write(&doc, b"editable").unwrap();
    index.items[2].document = Some(doc.clone());
    let original = index.clone();
    let file = f.0.join("history.json");
    index.save(&file).unwrap();
    let failed =
        plan(&index).recycle(&mut index, &file, |path| if path == doc { TrashMove::Failed } else { trash(path) });
    assert_eq!(failed.err(), Some(CleanupError::Trash));
    assert_eq!(index, original);
    assert_eq!(HistoryIndex::load(&file).unwrap(), original);
    assert!(index.items.iter().all(|row| row.path.is_file()));
    let batch = plan(&index).recycle(&mut index, &file, trash).unwrap();
    fs::write(&doc, b"replacement").unwrap();
    let compact = index.clone();
    assert_eq!(batch.restore(&mut index, &file), Err(CleanupError::Changed));
    assert_eq!(index, compact);
    assert!(batch.items().all(|row| !row.path.exists()));
    assert_eq!(fs::read(&doc).unwrap(), b"replacement");
    fs::rename(&doc, f.0.join("keep-replacement")).unwrap();
    batch.restore(&mut index, &file).unwrap();
    assert_eq!(index, original);
    assert_eq!(fs::read(doc).unwrap(), b"editable");
}

#[test]
fn new_sidecar_during_last_move_rolls_back_every_png_without_touching_the_new_document() {
    let f = Fixture::new("late-sidecar");
    let mut index = f.index(&["a", "b", "c"]);
    index.items[0].favorite = true;
    let original = index.clone();
    let file = f.0.join("history.json");
    index.save(&file).unwrap();
    let before = fs::read(&file).unwrap();
    let first = f.0.join("b.png");
    let sibling = doc_path_for(&first);
    let mut moved = Vec::new();
    let result = plan(&index).recycle(&mut index, &file, |path| {
        let receipt = trash(path);
        moved.push(path.to_owned());
        if path.ends_with("c.png") {
            // An editor finishes saving b's first document while Finder
            // is processing the last PNG, after b passed its source check.
            assert!(!first.exists());
            fs::write(&sibling, b"new layers").unwrap();
        }
        receipt
    });
    assert_eq!(moved, [first, f.0.join("c.png")]);
    assert_eq!(result.err(), Some(CleanupError::Changed));
    assert_eq!(index, original);
    assert_eq!(fs::read(file).unwrap(), before);
    assert_eq!(fs::read(sibling).unwrap(), b"new layers");
    for row in &original.items {
        assert_eq!(fs::read(&row.path).unwrap(), b"same");
        assert!(!f.0.join(format!("recycled-{}", row.file_name())).exists());
    }
}

#[test]
fn changed_ocr_new_favorite_or_replaced_index_aborts_before_the_first_move() {
    let f = Fixture::new("late");
    let file = f.0.join("history.json");
    for case in 0..3 {
        let mut index = f.index(&["a", "b", "c"]);
        let preview = plan(&index);
        match case {
            0 => index.items[2].favorite = true,
            1 => index.items[0].ocr_text = Some("new text".into()),
            _ => {}
        }
        index.save(&file).unwrap();
        if case == 2 {
            fs::write(&file, b"external change").unwrap();
        }
        let before = fs::read(&file).unwrap();
        assert_eq!(
            preview.recycle(&mut index, &file, |_| panic!("stale batch moved")).err(),
            Some(CleanupError::Changed)
        );
        assert_eq!(fs::read(&file).unwrap(), before);
        assert_eq!(index.items.len(), 3);
    }
}

#[test]
fn project_links_on_undo_follow_renames_but_never_deleted_or_recreated_projects() {
    use crate::history::projects::Workspace;
    let f = Fixture::new("project-undo");
    let mut index = f.index(&["kept", "moved"]);
    index.items[0].favorite = true;
    let moved = index.items[1].path.clone();
    let file = moved.with_file_name("history.json");
    index.save(&file).unwrap();
    let mut draft = Workspace::new(&index, std::slice::from_ref(&moved)).unwrap();
    let kept = draft.name(None, "Keep").unwrap();
    let removed = draft.name(None, "Remove").unwrap();
    let replaced = draft.name(None, "Return").unwrap();
    for id in [kept, removed, replaced] {
        draft.set_membership(id, true).unwrap();
    }
    draft.save(&mut index, &file).unwrap();
    let batch = plan(&index).recycle(&mut index, &file, trash).unwrap();
    assert_eq!(batch.count(), 1);
    let mut draft = Workspace::new(&index, &[]).unwrap();
    draft.name(Some(kept), "Renamed").unwrap();
    draft.delete(removed).unwrap();
    draft.delete(replaced).unwrap();
    draft.save(&mut index, &file).unwrap();
    let mut index = HistoryIndex::load(&file).unwrap();
    let mut draft = Workspace::new(&index, &[]).unwrap();
    let new = draft.name(None, "Return").unwrap();
    assert!(new > replaced);
    draft.save(&mut index, &file).unwrap();
    batch.restore(&mut index, &file).unwrap();
    let loaded = HistoryIndex::load(&file).unwrap();
    assert_eq!(loaded.get(&moved).unwrap().project_ids, [kept].into());
    let reopened = Workspace::new(&loaded, &[]).unwrap();
    assert_eq!(reopened.view(kept).unwrap().members.len(), 1);
    assert!(reopened.view(new).unwrap().members.is_empty());
}
