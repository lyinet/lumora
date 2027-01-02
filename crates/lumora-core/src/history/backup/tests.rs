use super::*;
use crate::annotate::AnnotationTemplate;
use crate::history::{CaptureSource, FileMeta};
use serde_json::{json, Value};
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lumora-index-backup-{}-{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn live(&self) -> PathBuf {
        self.0.join("history.json")
    }
    fn backup(&self) -> PathBuf {
        self.0.join("backup.lumorabackup")
    }
    fn row(&self, name: &str, created: u64) -> HistoryItem {
        let path = self.0.join(name);
        let kind = match classify(&path).unwrap() {
            FileClass::Image => ItemKind::Screenshot,
            FileClass::Movie => ItemKind::Recording,
            FileClass::Document => ItemKind::Document,
        };
        if !path.exists() {
            fs::write(&path, b"abc").unwrap();
        }
        let mut item = HistoryItem::new(path.clone(), kind, FileMeta::of(&path).unwrap());
        item.created_at = created;
        item.details.title = format!("title {name}");
        item
    }
    fn save(&self, items: Vec<HistoryItem>) -> Backup {
        let index = HistoryIndex { items, ..Default::default() };
        assert_eq!(index.save_backup(&self.backup(), &self.live()), Ok(index.items.len()));
        Backup::read(&self.backup(), &self.live()).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn whole_library_round_trip_without_originals_survives_refresh_and_copy() {
    let f = Fixture::new();
    let png = f.0.join("合成.png");
    fs::write(&png, b"synthetic image bytes").unwrap();
    let mut item = HistoryItem::new(png.clone(), ItemKind::Screenshot, FileMeta::of(&png).unwrap());
    item.favorite = true;
    item.width_px = Some(1);
    item.height_px = Some(1);
    item.tags.insert("tag".into());
    item.source = CaptureSource::from_window("mock".into(), "virtual window".into()).unwrap().for_image(&png);
    item.document = Some(doc_path_for(&png));
    fs::write(item.document.as_ref().unwrap(), b"paired doc").unwrap();
    item.created_at = 42;
    item.ocr_text = Some("繁體\ncomplete OCR".into());
    item.details.title = "custom".into();
    item.details.note = "note".into();
    item.annotation_template = Some(AnnotationTemplate::blue_box());
    let mut expected =
        HistoryIndex { items: vec![item, f.row("clip.mov", 2), f.row("edit.lumora", 1)], ..Default::default() };
    expected.sort();
    let [events, steps, tutorial, transcript] = crate::history::recording_sidecars(&expected.items[1].path);
    for file in [&events, &steps, &transcript] {
        fs::write(file, b"{}").unwrap();
    }
    fs::create_dir(&tutorial).unwrap();
    fs::write(tutorial.join("step-01.png"), b"step").unwrap();
    let backup = f.save(expected.items.clone());
    let dest = Fixture::new();
    let mut live = HistoryIndex { items: vec![dest.row("other.png", 5)], ..Default::default() };
    live.save(&dest.live()).unwrap();
    // Atomically replacing the chosen archive cannot redirect the open handle.
    crate::lumora_doc::write_atomic(&f.backup(), b"changed").unwrap();
    drop(f);
    assert_eq!(backup.restore(&mut live, &dest.live(), &dest.0, Strategy::Replace), Ok(3));
    assert_eq!(HistoryIndex::load(&dest.live()).unwrap(), live);
    assert!(dest.0.join("other.png").exists());
    let before = live.clone();
    live.refresh(vec![], FileMeta::of);
    assert_eq!(live, before);
    let image = &live.items[0];
    assert!(image.path.starts_with(&dest.0));
    assert_eq!(image.details, expected.items[0].details);
    assert_eq!(image.tags, expected.items[0].tags);
    assert!(image.favorite);
    assert_eq!(image.annotation_template, Some(AnnotationTemplate::blue_box()));
    assert_eq!(image.source.as_ref().unwrap().window_title, "virtual window");
    assert_eq!(image.text_for_copy(|| None).unwrap(), "繁體\ncomplete OCR");
    assert_eq!(fs::read(&image.path).unwrap(), b"synthetic image bytes");
    assert_eq!(fs::read(image.editable_document().unwrap()).unwrap(), b"paired doc");
    assert_eq!(fs::read(&live.items[2].path).unwrap(), b"abc");
    let [events, steps, tutorial, transcript] = crate::history::recording_sidecars(&live.items[1].path);
    for file in [events, steps, transcript] {
        assert_eq!(fs::read(file).unwrap(), b"{}");
    }
    assert_eq!(fs::read(tutorial.join("step-01.png")).unwrap(), b"step");
}

#[test]
fn merge_preserves_local_conflicts_including_document_ownership_and_is_idempotent() {
    let f = Fixture::new();
    let mut local = f.row("same.png", 4);
    local.details.note = "keep local".into();
    let mut current = HistoryIndex { items: vec![local.clone(), f.row("doc.lumora", 1)], ..Default::default() };
    let mut linked = f.row("doc.png", 8);
    linked.document = Some(f.0.join("doc.lumora"));
    let backup = f.save(vec![linked, f.row("same.png", 6), f.row("new.png", 7)]);
    assert_eq!(backup.preview(&current), Preview { current: 2, incoming: 3, conflicts: 2 });
    assert_eq!(backup.restore(&mut current, &f.live(), &f.0, Strategy::Merge), Ok(1));
    assert_eq!(current.items.len(), 3);
    assert_eq!(current.items[1], local);
    assert_eq!(current.items[0].file_name(), "new.png");
    assert_eq!(HistoryIndex::load(&f.live()).unwrap(), current);
    let again = Backup::read(&f.backup(), &f.live()).unwrap();
    assert_eq!(again.restore(&mut current, &f.0, &f.0, Strategy::Merge), Ok(0));
}

#[test]
fn corrupt_version_fields_paths_and_valid_json_edits_never_touch_live_bytes() {
    let f = Fixture::new();
    let live = HistoryIndex { items: vec![f.row("old.png", 20)], ..Default::default() };
    live.save(&f.live()).unwrap();
    let before = fs::read(f.live()).unwrap();
    f.save(vec![f.row("incoming.png", 2)]);
    let original = fs::read(f.backup()).unwrap();
    let valid: Value = serde_json::from_slice(&original[11..original.len() - 16]).unwrap();
    let check = |bytes: &[u8], expected| {
        let mut data = original[..11].to_vec();
        data.extend_from_slice(bytes);
        data.extend_from_slice(&checksum(SEED, bytes).to_le_bytes());
        data.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        fs::write(f.backup(), data).unwrap();
        assert_eq!(Backup::read(&f.backup(), &f.live()).err(), Some(expected));
        assert_eq!(fs::read(f.live()).unwrap(), before);
    };
    check(b"{", BackupError::Corrupt);
    check(&before, BackupError::Corrupt);
    for field in ["format", "index", "backup_version", "files"] {
        let mut data = valid.clone();
        data.as_object_mut().unwrap().remove(field);
        check(&serde_json::to_vec(&data).unwrap(), BackupError::Corrupt);
    }
    for (pointer, value, error) in [
        ("/backup_version", json!(1), BackupError::Version),
        ("/index/schema_version", json!(0), BackupError::Version),
        ("/index/items", json!(null), BackupError::Corrupt),
        ("/files/0/0/bytes", json!(4), BackupError::Corrupt),
        ("/files/0/0/role", json!({"Image":"../a.png"}), BackupError::Corrupt),
        ("/index/items/0/created_at", json!(-1), BackupError::Corrupt),
        ("/index/items/0/kind", json!("recording"), BackupError::Corrupt),
        ("/index/items/0/path", json!("../other.png"), BackupError::Corrupt),
        ("/index/items/0/path", json!(""), BackupError::Corrupt),
    ] {
        let mut data = valid.clone();
        *data.pointer_mut(pointer).unwrap() = value;
        check(&serde_json::to_vec(&data).unwrap(), error);
    }
    let mut data = valid.clone();
    data["index"]["items"][0].as_object_mut().unwrap().remove("modified_at");
    check(&serde_json::to_vec(&data).unwrap(), BackupError::Corrupt);
    let mut data = valid.clone();
    data["index"]["items"][0]["unexpected"] = json!(true);
    check(&serde_json::to_vec(&data).unwrap(), BackupError::Corrupt);
    assert!(!f.live().with_extension("json.bak").exists());
}

#[test]
fn rejects_invalid_ownership_empty_and_live_destinations_and_rolls_back_save_failure() {
    let f = Fixture::new();
    let mut live = HistoryIndex::default();
    assert_eq!(live.save_backup(&f.backup(), &f.live()), Err(BackupError::Empty));
    live.items.push(f.row("old.png", 3));
    live.save(&f.live()).unwrap();
    let original = live.clone();
    let before = fs::read(f.live()).unwrap();
    assert_eq!(live.save_backup(&f.live(), &f.live()), Err(BackupError::LiveIndex));
    assert_eq!(Backup::read(&f.live(), &f.live()).err(), Some(BackupError::LiveIndex));
    let mut bad = f.row("a.png", 1);
    bad.document = Some(f.0.join("other.lumora"));
    for items in [vec![bad], vec![f.row("a.png", 1), f.row("a.png", 2)]] {
        let index = HistoryIndex { items, ..Default::default() };
        assert_eq!(index.save_backup(&f.backup(), &f.live()), Err(BackupError::Corrupt));
    }
    for strategy in [Strategy::Merge, Strategy::Replace] {
        let backup = f.save(vec![f.row("new.png", 6)]);
        assert_eq!(backup.restore(&mut live, &f.0, &f.0, strategy), Err(BackupError::Write));
        assert!(!f.0.join("Lumora Restore 1").exists());
        assert_eq!(live, original);
        assert_eq!(fs::read(f.live()).unwrap(), before);
    }
}

#[test]
fn payload_corruption_and_missing_source_do_not_publish_partial_results() {
    let f = Fixture::new();
    let mut item = f.row("a.png", 6);
    item.document = Some(doc_path_for(&item.path));
    let doc = item.document.as_ref().unwrap();
    fs::write(doc, b"doc").unwrap();
    let backup = f.save(vec![item.clone()]);
    let mut bytes = fs::read(f.backup()).unwrap();
    fs::remove_file(doc).unwrap();
    let mut index = HistoryIndex { items: vec![item], ..Default::default() };
    assert_eq!(index.save_backup(&f.backup(), &f.live()), Err(BackupError::Read));
    assert_eq!(fs::read(f.backup()).unwrap(), bytes);
    bytes[11] ^= 1;
    fs::write(f.backup(), &bytes).unwrap();
    assert_eq!(backup.restore(&mut index, &f.live(), &f.0, Strategy::Replace), Err(BackupError::Corrupt));
    assert!(!f.live().exists());
    assert!(!f.0.join("Lumora Restore 1").exists());
    bytes[20] ^= 1;
    fs::write(f.backup(), bytes).unwrap();
    assert_eq!(Backup::read(&f.backup(), &f.live()).err(), Some(BackupError::Corrupt));
}

#[test]
fn duplicate_leaves_and_preexisting_restore_folder_are_never_overwritten() {
    let f = Fixture::new();
    let g = Fixture::new();
    let backup = f.save(vec![f.row("same.png", 1), g.row("same.png", 2)]);
    fs::write(f.0.join("Lumora Restore 1"), b"keep").unwrap();
    let mut index = HistoryIndex::default();
    assert_eq!(backup.restore(&mut index, &f.live(), &f.0, Strategy::Merge), Ok(2));
    assert_ne!(index.items[0].path, index.items[1].path);
    assert_eq!(fs::read(f.0.join("Lumora Restore 1")).unwrap(), b"keep");
    assert_eq!(Backup::read(&f.backup(), &f.live()).unwrap().preview(&index).conflicts, 2);
}

#[cfg(unix)]
#[test]
fn symbolic_links_and_changed_primary_are_rejected() {
    let f = Fixture::new();
    let item = f.row("a.png", 1);
    let index = HistoryIndex { items: vec![item.clone()], ..Default::default() };
    fs::rename(&item.path, f.0.join("b.png")).unwrap();
    std::os::unix::fs::symlink(f.0.join("b.png"), &item.path).unwrap();
    assert_eq!(index.save_backup(&f.backup(), &f.live()), Err(BackupError::Read));
    fs::remove_file(&item.path).unwrap();
    fs::write(&item.path, b"abc").unwrap();
    assert_eq!(index.save_backup(&f.backup(), &f.live()), Err(BackupError::Changed));
    assert!(!f.backup().exists());
}

#[test]
fn archive_membership_round_trips_and_only_replace_imports_rules() {
    use crate::history::{ArchiveRules, Filter, HistorySearch};
    use std::rc::Rc;
    let f = Fixture::new();
    let mut archived = f.row("archived.png", 7);
    archived.archived = true;
    archived.ocr_text = Some("indexed context".into());
    let mut source = HistoryIndex { items: vec![archived], ..Default::default() };
    source.archive_rules = ArchiveRules::parse("20", "old").unwrap();
    source.save_backup(&f.backup(), &f.live()).unwrap();
    for strategy in [Strategy::Merge, Strategy::Replace] {
        let dest = Fixture::new();
        let mut index = HistoryIndex::default();
        let local = ArchiveRules::parse("45", "").unwrap();
        index.archive_rules = local.clone();
        let backup = Backup::read(&f.backup(), &dest.live()).unwrap();
        assert_eq!(backup.restore(&mut index, &dest.live(), &dest.0, strategy), Ok(1));
        let loaded = HistoryIndex::load(&dest.live()).unwrap();
        assert_eq!(
            loaded.archive_rules,
            if strategy == Strategy::Merge { local } else { source.archive_rules.clone() }
        );
        let mut search = HistorySearch::new(Rc::new(loaded.items), Filter::All, "indexed");
        assert!(!search.has_items() && search.has_archived_items());
        search.set_archive(true);
        search.set_query("absent OR indexed AND context");
        assert_eq!(search.snippet(search.get(0).unwrap()).unwrap().highlights.len(), 2);
    }
}

#[test]
fn legacy_index_missing_optional_fields_can_be_backed_up_and_searched_after_restore() {
    use crate::history::{ArchiveRules, Filter, HistorySearch};
    use std::rc::Rc;
    let source = Fixture::new();
    let dest = Fixture::new();
    let row = source.row("legacy.png", 1);
    // Explicit historical fields, independent of the current serializer.
    let json = json!({"schema_version":1,"items":[{
        "path":row.path, "kind":"screenshot", "created_at":1,
        "modified_at":row.modified_at, "size_bytes":row.size_bytes,
        "favorite":true, "ocr_text":"alpha 旧内容"
    }]});
    fs::write(source.live(), json.to_string()).unwrap();
    let old = HistoryIndex::load(&source.live()).unwrap();
    assert!(old.archive_rules.disabled() && !old.items[0].archived);
    assert!(old.items[0].details.is_empty() && old.items[0].annotation_template.is_none());
    assert!(old.items[0].tags.is_empty() && old.items[0].restored_from.is_none());
    old.save_backup(&source.backup(), &source.live()).unwrap();
    let backup = Backup::read(&source.backup(), &dest.live()).unwrap();
    drop(source);
    let mut index = HistoryIndex::default();
    backup.restore(&mut index, &dest.live(), &dest.0, Strategy::Replace).unwrap();
    let rules = ArchiveRules::parse("1", "").unwrap();
    let preview = rules.preview(&index.items, 100 * 86400);
    assert_eq!((preview.count(), preview.protected()), (0, 1));
    let search = HistorySearch::new(Rc::new(index.items), Filter::All, "none OR alpha AND 旧内容");
    let restored = search.get(0).unwrap();
    assert_eq!(restored.text_for_copy(|| None).unwrap(), "alpha 旧内容");
    assert_eq!(search.snippet(restored).unwrap().highlights.len(), 2);
}

#[test]
fn project_links_survive_replace_and_merge_with_colliding_local_ids() {
    use crate::history::projects::Project;
    let project = |id, name: &str| Project { id, name: name.into(), pinned: true, archived: false };
    let source = Fixture::new();
    let mut shot = source.row("test.png", 123);
    shot.project_ids.extend([1, 2]);
    let incoming = HistoryIndex {
        items: vec![shot],
        projects: vec![project(1, "Incoming"), project(2, "Shared")],
        ..Default::default()
    };
    incoming.save_backup(&source.backup(), &source.live()).unwrap();
    for strategy in [Strategy::Merge, Strategy::Replace] {
        let dest = Fixture::new();
        let mut current = HistoryIndex {
            projects: vec![project(1, "Local"), Project { pinned: false, ..project(5, "shared") }],
            ..Default::default()
        };
        let backup = Backup::read(&source.backup(), &dest.live()).unwrap();
        assert_eq!(backup.restore(&mut current, &dest.live(), &dest.0, strategy), Ok(1));
        let restored = HistoryIndex::load(&dest.live()).unwrap();
        if strategy == Strategy::Merge {
            assert_eq!(restored.projects.len(), 3);
            assert!(!restored.projects[1].pinned);
            assert_eq!(restored.projects[2], project(6, "Incoming"));
            assert_eq!(restored.items[0].project_ids, [5, 6].into());
        } else {
            assert_eq!(restored.projects, incoming.projects);
            assert_eq!(restored.items[0].project_ids, [1, 2].into());
        }
    }
}
