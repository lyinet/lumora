use super::*;
use crate::history::FileMeta;

mod cleanup;
mod visual;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumora-duplicates-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn shot(&self, name: &str, bytes: &[u8]) -> HistoryItem {
        let path = self.0.join(format!("{name}.png"));
        fs::write(&path, bytes).unwrap();
        let meta = FileMeta::of(&path).unwrap();
        let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
        item.created_at = 1;
        item
    }

    fn index(&self, names: &[&str]) -> HistoryIndex {
        HistoryIndex { items: names.iter().map(|n| self.shot(n, b"same")).collect(), ..HistoryIndex::default() }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn review(index: &HistoryIndex, keep: usize) -> Plan {
    let mut plan = Plan::default();
    for group in find(&index.items) {
        plan.keep(group, keep);
    }
    plan
}

#[test]
fn newest_ignores_protected_sort_and_breaks_ties_by_path() {
    assert!(find(&[]).is_empty());
    let f = Fixture::new("newest");
    let mut index = f.index(&["older", "z", "a", "favorite"]);
    index.items[1].created_at = 5;
    index.items[2].created_at = 5;
    index.items[3].favorite = true;
    let group = find(&index.items).pop().unwrap();
    let newest = group.newest_index();
    assert!(group.members()[0].protected());
    assert_eq!(group.members()[newest].item().file_name(), "a.png");
    let mut plan = Plan::default();
    plan.keep(group, newest);
    assert_eq!(plan.targets().map(|item| item.file_name()).collect::<Vec<_>>(), ["z.png", "older.png"]);
    let report = plan.apply(&mut index, |path| fs::rename(path, path.with_extension("trashed")).is_ok());
    assert!(report.index_changed());
    assert_eq!(report.moved, 2);
    assert!(index.items.iter().all(|item| item.path.exists()));
    assert_eq!(index.items.len(), 2);
}

#[test]
fn edited_note_after_confirmation_is_not_discarded() {
    let f = Fixture::new("new-note");
    let mut index = f.index(&["a", "b"]);
    let plan = review(&index, 0);
    index.items[1].details.note = "new note".into();
    let report = plan.apply(&mut index, |_| panic!("note changed"));
    assert!(!report.index_changed());
    assert_eq!(report.failures, [Failure::Changed(f.0.join("b.png"))]);
    assert_eq!(index.items.len(), 2);
}

#[test]
fn exact_copies_and_hard_links_work_without_dimensions_or_ocr() {
    let f = Fixture::new("exact");
    let a = f.shot("a", &[1; 8200]);
    let mut b = f.shot("b", &[1; 8200]);
    b.created_at = 2;
    let mut different = [1; 8200];
    different[8199] = 2;
    let c = f.shot("c", &different);
    let link = f.0.join("d.png");
    fs::hard_link(&a.path, &link).unwrap();
    let mut d = HistoryItem::new(link, ItemKind::Screenshot, FileMeta::of(&a.path).unwrap());
    d.created_at = 1;
    let groups = find(&[d, c, b, a]);
    assert_eq!(groups.len(), 1);
    assert!(!groups[0].similar());
    assert_eq!(
        groups[0].members().iter().map(|m| m.item().file_name()).collect::<Vec<_>>(),
        ["b.png", "a.png", "d.png"]
    );
}

#[test]
fn unrelated_rows_stale_files_and_duplicate_paths_cannot_be_targets() {
    let f = Fixture::new("excluded");
    let mut index = f.index(&["a", "b", "c", "d", "e", "f"]);
    index.items[1].kind = ItemKind::Recording;
    index.items[2].kind = ItemKind::Document;
    fs::write(&index.items[3].path, b"changed").unwrap();
    fs::remove_file(&index.items[4].path).unwrap();
    index.items.push(index.items[5].clone());
    index.items.push(f.shot("empty", b""));
    index.items.push(f.shot("empty2", b""));
    #[cfg(unix)]
    {
        let link = f.0.join("link.png");
        std::os::unix::fs::symlink(&index.items[0].path, &link).unwrap();
        index.items.push(HistoryItem::new(link.clone(), ItemKind::Screenshot, FileMeta::of(&link).unwrap()));
    }
    assert!(find(&index.items).is_empty());
}

fn ocr(mut row: HistoryItem, text: &str) -> HistoryItem {
    row.ocr_text = Some(text.to_owned());
    row.width_px = Some(800);
    row.height_px = Some(600);
    row
}

#[test]
fn similar_needs_size_dimensions_and_substantial_text_including_chinese() {
    let f = Fixture::new("similar");
    let text = "Capture History 截图历史中搜索并保留带标签的截图和收藏内容";
    let mut a = ocr(f.shot("a", &[1; 100]), text);
    let mut b = ocr(f.shot("b", &[2; 95]), "CAPTURE\n  history截图历史中搜索并保留带标签的截图和收藏内容");
    // A legacy row without an identity still needs matching disk metadata.
    a.file_identity = None;
    b.file_identity = None;
    let groups = find(&[a.clone(), b.clone()]);
    assert_eq!(groups.len(), 1);
    assert!(groups[0].similar());
    let too_small = ocr(f.shot("small", &[3; 94]), text);
    assert!(find(&[a.clone(), too_small]).is_empty());
    for width in [Some(801), Some(0), None] {
        b.width_px = width;
        assert!(find(&[a.clone(), b.clone()]).is_empty());
    }
    b.width_px = Some(800);
    for weak in [None, Some(""), Some("OK"), Some("xyzxyzxyzxyzxyzxyzxyz"), Some("a different screenshot entirely")] {
        b.ocr_text = weak.map(str::to_owned);
        assert!(find(&[a.clone(), b.clone()]).is_empty());
    }
    a.ocr_text = Some("same short".into());
    b.ocr_text = a.ocr_text.clone();
    assert!(find(&[a, b]).is_empty());
}

#[test]
fn fuzzy_matches_do_not_chain_and_exact_copies_stay_together() {
    let f = Fixture::new("chain");
    let a = ocr(f.shot("a", &[1; 100]), "abcdefghiJklmnopqrstuvwxyz0123456789");
    let b = ocr(f.shot("b", &[2; 99]), "abcdefghi_klmnopqrstuvwxyz0123456789");
    let c = ocr(f.shot("c", &[3; 98]), "abcdefghi_klmnopqrst_vwxyz0123456789");
    let copy = f.shot("copy", &[2; 99]);
    assert_eq!(find(&[b.clone(), c.clone()]).len(), 1);
    assert!(find(&[a.clone(), c.clone()]).is_empty());
    let groups = find(&[c, b, copy, a]);
    assert_eq!(groups.len(), 1);
    assert!(groups[0].similar());
    assert_eq!(groups[0].members.len(), 3);
    assert!(groups[0].members.iter().all(|m| m.item.file_name() != "c.png"));
}

#[test]
fn explicit_choice_preserves_all_protected_items_and_counts_only_moves() {
    let f = Fixture::new("protect");
    let mut index = f.index(&["a", "b", "c", "d"]);
    index.items[0].favorite = true;
    index.items[0].tags.insert("both".into());
    index.items[1].tags.insert("tag".into());
    index.items[2].created_at = 9;
    assert_eq!(review(&index, 99).group_count(), 0);
    assert_eq!(review(&index, 0).targets().count(), 2);
    let plan = review(&index, 3);
    assert_eq!((plan.group_count(), plan.protected_count()), (1, 2));
    assert_eq!(plan.targets().next().unwrap().file_name(), "c.png");
    let report = plan.apply(&mut index, |p| p.ends_with("c.png"));
    assert_eq!(report.moved, 1);
    assert!(report.failures.is_empty());
    assert_eq!(index.items.len(), 3);
    index.items[2].favorite = true;
    assert_eq!(review(&index, 0).group_count(), 0);
}

#[test]
fn new_star_tag_and_sidecar_are_rechecked_while_later_moves_continue() {
    let f = Fixture::new("preferences");
    let mut index = f.index(&["a", "b", "c", "d", "e"]);
    let plan = review(&index, 0);
    index.items[1].favorite = true;
    index.items[2].tags.insert("later".into());
    fs::write(doc_path_for(&index.items[3].path), b"new").unwrap();
    let report = plan.apply(&mut index, |p| {
        assert!(p.ends_with("e.png"));
        true
    });
    assert_eq!(report.moved, 1);
    assert_eq!(report.failures, ["b", "c", "d"].map(|n| Failure::Changed(f.0.join(format!("{n}.png")))));
}

#[test]
fn missing_keeper_blocks_only_its_group() {
    let f = Fixture::new("keeper");
    let mut index = f.index(&["a", "b", "c"]);
    index.items.push(f.shot("d", b"other"));
    index.items.push(f.shot("e", b"other"));
    let plan = review(&index, 0);
    assert_eq!(plan.group_count(), 2);
    fs::remove_file(&index.items[0].path).unwrap();
    let report = plan.apply(&mut index, |p| {
        assert!(p.ends_with("e.png"));
        true
    });
    assert_eq!(report.moved, 1);
    assert_eq!(report.failures.len(), 2);
}

#[test]
fn every_failure_is_reported_including_partial_documents() {
    let f = Fixture::new("trash");
    let mut index = f.index(&["a", "b", "c", "d", "e"]);
    for i in [2, 4] {
        let doc = doc_path_for(&index.items[i].path);
        fs::write(&doc, b"edits").unwrap();
        index.items[i].document = Some(doc);
    }
    let plan = review(&index, 0);
    let mut attempts = Vec::new();
    let report = plan.apply(&mut index, |p| {
        attempts.push(p.file_name().unwrap().to_string_lossy().into_owned());
        !p.ends_with("b.png") && !p.ends_with("c.lumora")
    });
    assert_eq!(attempts, ["b.png", "c.png", "c.lumora", "d.png", "e.png", "e.lumora"]);
    assert_eq!(report.failures, [Failure::Trash(f.0.join("b.png")), Failure::Document(f.0.join("c.lumora"))]);
    assert_eq!(report.moved, 2);
    assert_eq!(index.items.len(), 3);
}

#[cfg(unix)]
#[test]
fn same_length_same_time_replacement_and_shared_document_are_safe() {
    let f = Fixture::new("replaced");
    let mut index = f.index(&["a", "b", "c"]);
    let doc = doc_path_for(&index.items[2].path);
    fs::write(&doc, b"edits").unwrap();
    index.items[2].document = Some(doc.clone());
    let plan = review(&index, 0);
    let target = &index.items[1].path;
    let replacement = f.shot("replacement", b"diff");
    fs::File::options()
        .write(true)
        .open(&replacement.path)
        .unwrap()
        .set_modified(fs::metadata(target).unwrap().modified().unwrap())
        .unwrap();
    fs::rename(replacement.path, target).unwrap();
    index.items.push(HistoryItem::new(doc.clone(), ItemKind::Document, FileMeta::of(&doc).unwrap()));
    let report = plan.apply(&mut index, |_| panic!("replaced or shared"));
    assert_eq!(report.failures.len(), 2);
    assert_eq!(report.moved, 0);
    assert!(find(&index.items).is_empty());
}

#[test]
fn losing_the_keeper_mid_batch_stops_only_the_remaining_targets() {
    let f = Fixture::new("late-keeper");
    let mut index = f.index(&["a", "b", "c", "d"]);
    let plan = review(&index, 0);
    let keeper = index.items[0].path.clone();
    let report = plan.apply(&mut index, |path| {
        assert!(path.ends_with("b.png"));
        fs::remove_file(&keeper).unwrap();
        true
    });
    assert_eq!(report.moved, 1);
    assert_eq!(report.failures, ["c.png", "d.png"].map(|n| Failure::Changed(f.0.join(n))));
}

#[test]
fn replacing_the_document_while_moving_its_png_leaves_the_new_document_alone() {
    let f = Fixture::new("late-document");
    let mut index = f.index(&["a", "b", "c"]);
    let doc = doc_path_for(&index.items[1].path);
    fs::write(&doc, b"initial").unwrap();
    index.items[1].document = Some(doc.clone());
    index.items[1].details.title = "old title".into();
    let plan = review(&index, 0);
    let report = plan.apply(&mut index, |path| {
        assert_eq!(path.extension().unwrap(), "png");
        if path.ends_with("b.png") {
            fs::write(&doc, b"new document").unwrap();
        }
        true
    });
    assert_eq!(report.moved, 1);
    assert_eq!(report.failures, [Failure::Document(doc.clone())]);
    assert!(index.get(&f.0.join("b.png")).is_none());
    let orphan = index.get(&doc).unwrap();
    assert_eq!(orphan.kind, ItemKind::Document);
    assert!(orphan.details.is_empty());
    assert!(index.get(&f.0.join("c.png")).is_none());
}

fn edit_preserving_identity(path: &Path) {
    let before = SourceFile::of(path).unwrap();
    let mut bytes = fs::read(path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(path, bytes).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(before.modified).unwrap();
    assert_eq!(SourceFile::of(path), Some(before));
}

#[test]
fn in_place_edit_with_restored_mtime_skips_only_the_changed_target() {
    let f = Fixture::new("edited-target");
    let mut index = HistoryIndex::default();
    for (name, byte) in [("a", 1), ("b", 1), ("c", 2), ("d", 2)] {
        index.items.push(ocr(f.shot(name, &[byte; 8200]), "Capture History 搜索截图中的文字"));
    }
    let plan = review(&index, 0);
    assert_eq!(plan.targets().count(), 3);
    // Change an exact copy and a similar screenshot beyond the first buffer.
    let edited = [index.items[1].path.clone(), index.items[2].path.clone()];
    for path in &edited {
        edit_preserving_identity(path);
    }
    let report = plan.apply(&mut index, |path| {
        assert!(path.ends_with("d.png"));
        true
    });
    assert_eq!(report.failures, edited.map(Failure::Changed));
    assert_eq!(report.moved, 1);
    assert_eq!(index.items.len(), 3);
}

#[test]
fn in_place_keeper_edit_with_restored_mtime_blocks_its_group() {
    let f = Fixture::new("edited-keeper");
    let mut index = f.index(&["a", "b", "c"]);
    let plan = review(&index, 0);
    edit_preserving_identity(&index.items[0].path);
    let report = plan.apply(&mut index, |_| panic!("edited keeper"));
    assert_eq!(report.moved, 0);
    assert_eq!(report.failures.len(), 2);
    assert_eq!(index.items.len(), 3);
}

#[test]
fn in_place_document_edit_is_detected_before_and_during_the_png_move() {
    let f = Fixture::new("edited-doc");
    let mut index = f.index(&["a", "b", "c", "d"]);
    for row in &mut index.items[1..=2] {
        let doc = doc_path_for(&row.path);
        fs::write(&doc, b"edits").unwrap();
        row.document = Some(doc);
    }
    let plan = review(&index, 0);
    edit_preserving_identity(&f.0.join("b.lumora"));
    let doc = f.0.join("c.lumora");
    let report = plan.apply(&mut index, |path| {
        assert!(path.ends_with("c.png") || path.ends_with("d.png"));
        if path.ends_with("c.png") {
            edit_preserving_identity(&doc);
        }
        true
    });
    assert_eq!(report.failures, [Failure::Changed(f.0.join("b.png")), Failure::Document(doc)]);
    assert_eq!(report.moved, 1);
    assert_eq!(index.items.len(), 3);
}
