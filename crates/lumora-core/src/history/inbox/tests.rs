use super::*;
use crate::history::FileMeta;
use std::fs;

struct Library(PathBuf);

impl Library {
    fn new(count: usize) -> (Self, HistoryIndex) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir =
            std::env::temp_dir().join(format!("inbox-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        let mut index = HistoryIndex::default();
        for i in 0..count {
            let path = dir.join(format!("{i}.png"));
            fs::write(&path, [i as u8]).unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.created_at = (count - i) as u64;
            index.items.push(row);
        }
        let file = dir.join("history.json");
        index.save(&file).unwrap();
        (Self(file), index)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

#[test]
fn only_unclassified_screenshots_newest_first_with_stable_ties() {
    let (_lib, mut index) = Library::new(9);
    index.projects.push(Project { id: 42, name: "Past".into(), pinned: false, archived: true });
    index.items[0].kind = ItemKind::Recording;
    index.items[1].kind = ItemKind::Document;
    index.items[2].archived = true;
    index.items[3].favorite = true;
    index.items[4].tags.insert("Auto".into());
    index.items[5].project_ids.insert(42);
    index.items[7].created_at = index.items[6].created_at;
    index.items[8].ocr_text = Some("synthetic".into());
    index.items.reverse();
    let mut q = Inbox::new(&index).unwrap();
    assert_eq!(q.total(), 3);
    assert_eq!(q.tag_names(), ["Auto"]);
    assert!(q.project_names().is_empty());
    assert!(!q.undo());
    for i in 6..9 {
        assert!(q.current().unwrap().path.ends_with(format!("{i}.png")));
        q.advance(Choice::Skip).unwrap();
    }
    assert_eq!(q.advance(Choice::Favorite), Err(Error::Conflict));
    assert_eq!((q.reviewed(), q.skipped(), q.changed()), (3, 3, 0));
    assert!(q.undo());
    assert_eq!((q.reviewed(), q.skipped(), q.changed()), (2, 2, 0));
    assert_eq!(q.save(&mut index, &_lib.0), Ok(0));
    assert_eq!(Inbox::new(&index).unwrap().total(), 3);
}

#[test]
fn invalid_input_and_undo_leave_no_project_or_tag_behind() {
    let (lib, mut index) = Library::new(3);
    index.projects.push(Project { id: 5, name: "Past".into(), pinned: false, archived: true });
    index.last_project_id = Some(48);
    index.save(&lib.0).unwrap();
    let mut q = Inbox::new(&index).unwrap();
    assert_eq!(q.advance(Choice::Project(" past ")), Err(Error::ArchivedProject));
    assert_eq!(q.advance(Choice::Project(&"a".repeat(65))), Err(Error::ProjectName));
    assert_eq!(q.advance(Choice::Tag("a\nb")), Err(Error::Tag));
    assert_eq!(q.reviewed(), 0);
    q.advance(Choice::Project(" Draft ")).unwrap();
    q.advance(Choice::Project("draft")).unwrap();
    q.advance(Choice::Tag(" review ")).unwrap();
    assert_eq!(q.tag_names(), ["review"]);
    assert!(q.undo());
    assert!(q.tag_names().is_empty());
    assert!(q.undo());
    assert_eq!(q.project_names(), ["Draft"]);
    assert!(q.undo());
    assert!(q.project_names().is_empty());
    q.advance(Choice::Project(" Final ")).unwrap();
    q.advance(Choice::Project("final")).unwrap();
    assert_eq!(q.save(&mut index, &lib.0), Ok(2));
    assert_eq!(index.projects[1].name, "Final");
    assert_eq!(index.last_project_id, Some(49));
    assert_eq!(index.items[0].project_ids, [49].into());
    assert_eq!(index.items[1].project_ids, [49].into());
    assert_eq!(HistoryIndex::load(&lib.0).unwrap(), index);
    assert_eq!(Inbox::new(&index).unwrap().total(), 1);
}

#[test]
fn save_merges_live_ocr_and_keeps_new_arrivals_and_skips() {
    let (lib, mut index) = Library::new(5);
    let arrival = index.items.remove(0);
    let mut q = Inbox::new(&index).unwrap();
    for choice in [Choice::Tag(" 収集 "), Choice::Skip, Choice::Favorite, Choice::Archive] {
        q.advance(choice).unwrap();
    }
    index.items.insert(0, arrival);
    index.items[1].ocr_text = Some("new OCR".into());
    index.items[2].favorite = true;
    index.save(&lib.0).unwrap();
    assert_eq!(q.save(&mut index, &lib.0), Ok(3));
    let disk = HistoryIndex::load(&lib.0).unwrap();
    assert_eq!(disk, index);
    assert!(eligible(&disk.items[0]));
    assert_eq!(disk.items[1].tags, ["収集".to_owned()].into());
    assert_eq!(disk.items[1].ocr_text.as_deref(), Some("new OCR"));
    assert!(disk.items[2].favorite && disk.items[3].favorite && disk.items[4].archived);
    for (i, item) in disk.items.iter().enumerate() {
        assert_eq!(fs::read(&item.path).unwrap(), [i as u8]);
    }
}

#[test]
fn replaced_image_during_preview_or_before_save_rejects_the_whole_batch() {
    let (lib, mut index) = Library::new(2);
    let mut q = Inbox::new(&index).unwrap();
    q.advance(Choice::Project("Work")).unwrap();
    let shot = q.current().unwrap();
    assert_eq!(shot.preview(|p| fs::read(p).ok()), Some(vec![1]));
    assert_eq!(
        shot.preview(|p| {
            let old = fs::read(p).ok()?;
            fs::write(p, b"replacement").unwrap();
            Some(old)
        }),
        None
    );
    assert_eq!(shot.preview(|_| panic!("replaced image was decoded")), None::<()>);
    q.advance(Choice::Archive).unwrap();
    assert_eq!(q.save(&mut index, &lib.0), Err(Error::Conflict));
    assert_eq!(index, HistoryIndex::load(&lib.0).unwrap());
    assert!(index.projects.is_empty() && index.items.iter().all(eligible));
}

#[test]
fn stale_or_ambiguous_targets_and_catalog_changes_cannot_overwrite_live_edits() {
    for case in 0..5 {
        let (lib, mut index) = Library::new(2);
        let mut q = Inbox::new(&index).unwrap();
        q.advance(Choice::Project("New")).unwrap();
        q.advance(Choice::Tag("manual")).unwrap();
        match case {
            0 => index.items[1].archived = true,
            1 => index.items.push(index.items[1].clone()),
            2 => index.last_project_id = Some(9),
            3 => {
                index.items.pop();
            }
            _ => {
                index.items[1].tags.insert("other".into());
            }
        }
        index.save(&lib.0).unwrap();
        let before = index.clone();
        let bytes = fs::read(&lib.0).unwrap();
        assert_eq!(q.save(&mut index, &lib.0), Err(Error::Conflict));
        assert_eq!(index, before);
        assert_eq!(fs::read(&lib.0).unwrap(), bytes);
    }
}
