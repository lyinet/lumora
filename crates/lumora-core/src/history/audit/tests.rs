use super::*;
use crate::history::{FileMeta, HistoryIndex};
use std::fs;
use std::path::PathBuf;

struct Library(PathBuf);

impl Library {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lumora-audit-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir.join("history.json"))
    }

    fn shot(&self, name: &str, bytes: &[u8], size: Option<u64>) -> HistoryItem {
        let path = self.0.with_file_name(format!("{name}.png"));
        fs::write(&path, bytes).unwrap();
        if let Some(n) = size {
            fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(n).unwrap();
        }
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        row.created_at = 1;
        row
    }

    fn save(&self, items: Vec<HistoryItem>) -> HistoryIndex {
        let mut index = HistoryIndex { items, ..HistoryIndex::default() };
        index.sort();
        index.save(&self.0).unwrap();
        index
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

fn queue_all(index: &HistoryIndex) -> Queue {
    let mut report = Report::scan(&index.items);
    for i in 0..report.rows().len() {
        report.set_queued(i, true);
    }
    report.queue()
}

#[test]
fn threshold_exact_groups_and_repeated_steps_undo_in_reverse() {
    let lib = Library::new("groups");
    let mut favorite = lib.shot("old", b"a", Some(LARGE_BYTES));
    favorite.favorite = true;
    favorite.tags.insert("pinned".into());
    let mut copy = lib.shot("new", b"a", Some(LARGE_BYTES));
    copy.created_at = 2;
    let mut different = lib.shot("different", b"b", Some(LARGE_BYTES));
    different.tags.insert("ok".into());
    let mut small = lib.shot("small", b"x", Some(LARGE_BYTES - 1));
    small.tags.insert("ok".into());
    let mut hidden = lib.shot("archive", b"z", None);
    hidden.archived = true;
    let mut movie = lib.shot("movie", b"z", None);
    movie.kind = ItemKind::Recording;
    let mut index = lib.save(vec![favorite.clone(), copy.clone(), different.clone(), small, hidden, movie]);
    let original = index.clone();
    let before = fs::read(&lib.0).unwrap();
    let report = Report::scan(&index.items);
    assert_eq!(report.scanned, 4);
    assert_eq!(report.duplicate_sets, 1);
    assert_eq!(Kind::ALL.map(|k| report.count(k)), [0, 1, 1, 3]);
    assert_eq!(report.large_bytes, 3 * LARGE_BYTES);
    assert_eq!(report.rows()[1].keeper(), Some(&favorite));
    let mut queue = queue_all(&index);
    assert_eq!(queue.remaining(), 3);
    assert!(matches!(queue.apply_next(&mut index, &lib.0, " "), Err(Error::InvalidTag)));
    let mut done = Vec::new();
    while queue.remaining() > 0 {
        done.push(queue.apply_next(&mut index, &lib.0, "  Checked  ").unwrap());
        assert_eq!(HistoryIndex::load(&lib.0).unwrap(), index);
    }
    assert_eq!(queue.applied(), 3);
    assert_eq!(index.get(&favorite.path), Some(&favorite));
    assert!(index.get(&copy.path).unwrap().tags.contains("Checked"));
    assert!(index.get(&copy.path).unwrap().archived);
    assert!(index.get(&different.path).unwrap().archived);
    for receipt in done.iter().rev() {
        receipt.undo(&mut index, &lib.0).unwrap();
    }
    assert_eq!(original, index);
    assert_eq!(before, fs::read(&lib.0).unwrap());
}

#[test]
fn orphan_and_broken_document_link_are_reversible_only_while_absent() {
    let lib = Library::new("missing");
    let missing = lib.shot("a", b"old", None);
    fs::remove_file(&missing.path).unwrap();
    let mut linked = lib.shot("b", b"intact", None);
    linked.document = Some(doc_path_for(&linked.path));
    let mut index = lib.save(vec![missing.clone(), linked.clone()]);
    let before = index.clone();
    let mut q = queue_all(&index);
    assert_eq!(q.remaining(), 3);
    let forget = q.apply_next(&mut index, &lib.0, "").unwrap();
    let unlink = q.apply_next(&mut index, &lib.0, "").unwrap();
    assert_eq!(index.items.len(), 1);
    assert!(index.items[0].document.is_none());
    let tag = q.apply_next(&mut index, &lib.0, "review").unwrap();
    assert_eq!(unlink.undo(&mut index, &lib.0), Err(Error::Conflict));
    tag.undo(&mut index, &lib.0).unwrap();
    unlink.undo(&mut index, &lib.0).unwrap();
    fs::write(&missing.path, b"new").unwrap();
    assert_eq!(forget.undo(&mut index, &lib.0), Err(Error::Conflict));
    assert_eq!(index.items, [linked.clone()]);
    fs::remove_file(&missing.path).unwrap();
    forget.undo(&mut index, &lib.0).unwrap();
    assert_eq!(index, before);
    assert_eq!(fs::read(&linked.path).unwrap(), b"intact");
}

#[test]
fn keeper_content_must_still_match_even_when_length_and_time_are_restored() {
    let lib = Library::new("keeper");
    let mut keep = lib.shot("a", b"first", None);
    keep.favorite = true;
    keep.tags.insert("kept".into());
    let mut copy = lib.shot("b", b"first", None);
    copy.tags.insert("project".into());
    let mut index = lib.save(vec![keep.clone(), copy]);
    let mut q = queue_all(&index);
    assert_eq!(q.remaining(), 1);
    let time = fs::metadata(&keep.path).unwrap().modified().unwrap();
    fs::write(&keep.path, b"other").unwrap();
    fs::OpenOptions::new().write(true).open(&keep.path).unwrap().set_modified(time).unwrap();
    assert!(matches!(q.apply_next(&mut index, &lib.0, ""), Err(Error::Conflict)));
    assert_eq!(q.remaining(), 1);
    assert_eq!(index, HistoryIndex::load(&lib.0).unwrap());
    assert!(!index.items[1].archived);
}

#[test]
fn offline_folder_live_document_and_ambiguous_rows_remain_read_only() {
    let lib = Library::new("unavailable");
    let mut offline = lib.shot("offline", b"x", None);
    offline.path = lib.0.with_file_name("unmounted").join("offline.png");
    let mut orphan = lib.shot("doc", b"y", None);
    fs::remove_file(&orphan.path).unwrap();
    orphan.document = Some(doc_path_for(&orphan.path));
    fs::write(orphan.document.as_ref().unwrap(), b"live document").unwrap();
    let repeated = lib.shot("repeated", b"z", None);
    let index = lib.save(vec![offline, orphan, repeated.clone(), repeated]);
    let report = Report::scan(&index.items);
    assert_eq!(report.count(Kind::Broken), 4);
    assert_eq!(queue_all(&index).remaining(), 0);
}

#[test]
fn external_index_changes_never_erase_undo_or_advance_queue() {
    let lib = Library::new("race");
    let mut index = lib.save(vec![lib.shot("tag", b"x", None)]);
    let mut q = queue_all(&index);
    let external = br#"{"schema_version":999}"#;
    fs::write(&lib.0, external).unwrap();
    assert!(matches!(q.apply_next(&mut index, &lib.0, "tag"), Err(Error::Conflict)));
    assert_eq!((q.applied(), q.remaining()), (0, 1));
    assert_eq!(fs::read(&lib.0).unwrap(), external);
    index.save(&lib.0).unwrap();
    let receipt = q.apply_next(&mut index, &lib.0, "tag").unwrap();
    fs::write(&lib.0, external).unwrap();
    assert_eq!(receipt.undo(&mut index, &lib.0), Err(Error::Conflict));
    assert!(index.items[0].tags.contains("tag"));
    assert_eq!(fs::read(&lib.0).unwrap(), external);
    index.save(&lib.0).unwrap();
    receipt.undo(&mut index, &lib.0).unwrap();
    assert!(index.items[0].tags.is_empty());
}
