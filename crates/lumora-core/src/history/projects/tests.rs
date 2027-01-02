use super::*;
use crate::history::FileMeta;
use std::fs;

struct Library(PathBuf);

impl Library {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "project-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("history.json")
    }

    fn shot(&self, name: &str, created: u64, bytes: &[u8]) -> HistoryItem {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        row.created_at = created;
        row
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn legacy_empty_index_names_pinning_archive_and_restore() {
    let dir = Library::new();
    let mut index = HistoryIndex::parse(r#"{"schema_version":1,"items":[]}"#).unwrap();
    assert!(!index.to_json().contains("project"));
    index.save(&dir.file()).unwrap();
    let mut edit = Workspace::new(&index, &[]).unwrap();
    for invalid in [" ", "a\nb", &"名".repeat(65)] {
        assert_eq!(edit.name(None, invalid), Err(Error::Name));
    }
    let a = edit.name(None, " Apple ").unwrap();
    let b = edit.name(None, "Beta").unwrap();
    let z = edit.name(None, "字幕").unwrap();
    assert_eq!(edit.name(Some(b), "APPLE"), Err(Error::Duplicate));
    edit.pin(z, true).unwrap();
    edit.archive(a, true).unwrap();
    assert_eq!(edit.set_membership(a, true), Err(Error::Archived));
    assert_eq!(edit.name(None, "apple"), Err(Error::Duplicate));
    edit.save(&mut index, &dir.file()).unwrap();
    let mut loaded = HistoryIndex::load(&dir.file()).unwrap();
    let mut edit = Workspace::new(&loaded, &[]).unwrap();
    assert_eq!(edit.ordered().iter().map(|p| p.id).collect::<Vec<_>>(), [z, b, a]);
    assert_eq!(edit.view(a).unwrap().total_bytes, 0);
    edit.pin(z, false).unwrap();
    edit.archive(a, false).unwrap();
    assert_eq!(edit.ordered()[0].name, "Apple");
    edit.save(&mut loaded, &dir.file()).unwrap();
    assert_eq!(HistoryIndex::load(&dir.file()).unwrap(), loaded);
}

#[test]
fn shared_members_sorted_counted_once_then_detached_or_deleted_without_touching_media() {
    let dir = Library::new();
    let mut first = dir.shot("b.png", 20, b"123");
    first.archived = true;
    first.favorite = true;
    first.tags.insert("retain".into());
    let mut index = HistoryIndex {
        items: vec![dir.shot("old.png", 10, b"1"), first.clone(), dir.shot("a.png", 20, b"12")],
        ..Default::default()
    };
    let checked: Vec<_> = index.items.iter().map(|row| row.path.clone()).collect();
    index.save(&dir.file()).unwrap();
    let mut edit = Workspace::new(&index, &checked).unwrap();
    let a = edit.name(None, "Design").unwrap();
    let b = edit.name(None, "Notes").unwrap();
    for id in [a, a, b] {
        edit.set_membership(id, true).unwrap();
    }
    let view = edit.view(a).unwrap();
    assert_eq!(view.total_bytes, 6);
    assert_eq!(view.members.iter().map(|row| &row.path).collect::<Vec<_>>(), [&checked[2], &checked[1], &checked[0]]);
    assert!(!view.can_add && view.can_remove);
    edit.name(Some(b), "Notes v2").unwrap();
    edit.archive(b, true).unwrap();
    edit.save(&mut index, &dir.file()).unwrap();
    let mut index = HistoryIndex::load(&dir.file()).unwrap();
    assert_eq!(index.projects[1].name, "Notes v2");
    assert!(index.items.iter().all(|row| row.project_ids == BTreeSet::from([a, b])));
    let mut edit = Workspace::new(&index, &checked[1..2]).unwrap();
    edit.set_membership(a, false).unwrap();
    edit.save(&mut index, &dir.file()).unwrap();
    let mut index = HistoryIndex::load(&dir.file()).unwrap();
    let mut edit = Workspace::new(&index, &[]).unwrap();
    assert_eq!(edit.view(a).unwrap().total_bytes, 3);
    assert_eq!(edit.view(b).unwrap().members.len(), 3);
    edit.delete(b).unwrap();
    edit.save(&mut index, &dir.file()).unwrap();
    let loaded = HistoryIndex::load(&dir.file()).unwrap();
    assert_eq!(loaded.items.len(), 3);
    assert_eq!(loaded.get(&first.path), Some(&first));
    assert_eq!(fs::read(first.path).unwrap(), b"123");
    assert_eq!(Workspace::new(&loaded, &[]).unwrap().view(a).unwrap().members.len(), 2);
    assert!(!loaded.items.iter().any(|r| r.project_ids.contains(&b)));
}

#[test]
fn stale_selection_stale_links_and_external_writes_cannot_overwrite_the_index() {
    let dir = Library::new();
    let shot = dir.shot("a.png", 5, b"data");
    let checked = [shot.path.clone()];
    let mut index = HistoryIndex { items: vec![shot.clone()], ..Default::default() };
    index.save(&dir.file()).unwrap();
    assert!(Workspace::new(&index, &[dir.0.join("absent.png")]).is_err());
    index.items.push(shot);
    assert!(Workspace::new(&index, &checked).is_err());
    index.items.pop();
    index.items[0].kind = ItemKind::Recording;
    assert!(Workspace::new(&index, &checked).is_err());
    index.items[0].kind = ItemKind::Screenshot;
    let new_edit = |idx: &HistoryIndex| {
        let mut edit = Workspace::new(idx, &checked).unwrap();
        let id = edit.name(None, "Demo").unwrap();
        edit.set_membership(id, true).unwrap();
        edit
    };
    let edit = new_edit(&index);
    index.items[0].ocr_text = Some("updated while editing".into());
    index.save(&dir.file()).unwrap();
    edit.save(&mut index, &dir.file()).unwrap();
    assert_eq!(index.items[0].ocr_text.as_deref(), Some("updated while editing"));
    let mut stale = Workspace::new(&index, &checked).unwrap();
    stale.delete(1).unwrap();
    let mut remove = Workspace::new(&index, &checked).unwrap();
    remove.set_membership(1, false).unwrap();
    remove.save(&mut index, &dir.file()).unwrap();
    assert_eq!(stale.save(&mut index, &dir.file()), Err(Error::Conflict));
    let mut edit = Workspace::new(&index, &checked).unwrap();
    edit.delete(1).unwrap();
    let before = index.clone();
    fs::write(dir.file(), b"external change").unwrap();
    assert_eq!(edit.save(&mut index, &dir.file()), Err(Error::Conflict));
    assert_eq!(index, before);
    assert_eq!(fs::read(dir.file()).unwrap(), b"external change");
}

#[test]
fn replacement_before_save_is_rejected_and_rescan_keeps_links_through_a_document() {
    let dir = Library::new();
    let mut shot = dir.shot("a.png", 5, b"data");
    let doc = dir.0.join("a.lumora");
    fs::write(&doc, b"document").unwrap();
    shot.document = Some(doc.clone());
    let mut index = HistoryIndex { items: vec![shot.clone()], ..Default::default() };
    index.save(&dir.file()).unwrap();
    let mut edit = Workspace::new(&index, std::slice::from_ref(&shot.path)).unwrap();
    let id = edit.name(None, "Draft").unwrap();
    edit.set_membership(id, true).unwrap();
    fs::rename(&shot.path, dir.0.join("other.png")).unwrap();
    fs::write(&shot.path, b"data").unwrap();
    assert_eq!(edit.save(&mut index, &dir.file()), Err(Error::Conflict));
    assert!(index.projects.is_empty());
    fs::rename(dir.0.join("other.png"), &shot.path).unwrap();
    let mut edit = Workspace::new(&index, std::slice::from_ref(&shot.path)).unwrap();
    let id = edit.name(None, "Draft").unwrap();
    edit.set_membership(id, true).unwrap();
    edit.save(&mut index, &dir.file()).unwrap();
    index.refresh(vec![shot.clone()], FileMeta::of);
    assert!(index.items[0].project_ids.contains(&id));
    fs::rename(&shot.path, dir.0.join("other.png")).unwrap();
    let document = HistoryItem::new(doc.clone(), ItemKind::Document, FileMeta::of(&doc).unwrap());
    index.refresh(vec![document], FileMeta::of);
    assert_eq!(index.items.len(), 1);
    assert!(index.items[0].project_ids.contains(&id));
    fs::rename(dir.0.join("other.png"), &shot.path).unwrap();
    index.refresh(vec![shot], FileMeta::of);
    assert_eq!(Workspace::new(&index, &[]).unwrap().view(id).unwrap().members.len(), 1);
}
