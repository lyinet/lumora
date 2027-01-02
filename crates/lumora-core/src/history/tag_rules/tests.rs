use super::*;
use crate::history::{CaptureSource, FileMeta};
use std::sync::atomic::{AtomicU64, Ordering};

struct Library(PathBuf);

impl Library {
    fn new() -> Self {
        static ID: AtomicU64 = AtomicU64::new(0);
        let id = ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tag-rules-{}-{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn shot(&self, file: &str) -> HistoryItem {
        let path = self.0.join(file);
        fs::write(&path, b"synthetic").unwrap();
        let meta = FileMeta::of(&path).unwrap();
        let mut item = HistoryItem::new(path, ItemKind::Screenshot, meta);
        item.source = CaptureSource::from_window("Synthetic".into(), "Q4 · Révision".into())
            .and_then(|source| source.for_image(&item.path));
        item.ocr_text = Some("Paid 發票".into());
        item
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn draft(tag: &str) -> Rule {
    Rule { tag: tag.into(), ocr: " PAID ".into(), title: "RÉVISION".into(), ..Rule::default() }
}

fn rules() -> Rules {
    let mut rules = Rules::default();
    rules.put(0, draft("Q4")).unwrap();
    rules.put(1, Rule { ocr: "發票".into(), tag: "Q4".into(), ..Rule::default() }).unwrap();
    rules.put(2, Rule { status: HistoryTagStatus::Tagged, tag: "review".into(), ..Rule::default() }).unwrap();
    rules.put(3, Rule { status: HistoryTagStatus::Untagged, ..draft("new") }).unwrap();
    rules
}

#[test]
fn limits_unicode_edits_and_local_round_trip_reject_bad_or_stale_files() {
    let dir = Library::new();
    let path = dir.0.join(RULES_FILE);
    let empty = Rules::load(&path).unwrap();
    assert!(empty.entries().is_empty());
    let mut set = empty.clone();
    for bad in [
        Rule { tag: "all".into(), ..Rule::default() },
        Rule { title: "a\nb".into(), ..draft("x") },
        Rule { ocr: "界".repeat(MAX_TEXT + 1), ..draft("x") },
        Rule { title: " ".repeat(MAX_TEXT + 1), ..draft("x") },
        draft("  "),
        draft("x\t"),
        draft(&"界".repeat(MAX_TAG + 1)),
    ] {
        assert_eq!(set.put(0, bad), Err(Invalid::Fields));
    }
    set.put(0, Rule { ocr: "界".repeat(MAX_TEXT), ..draft(&"籤".repeat(MAX_TAG)) }).unwrap();
    for i in 1..MAX_RULES {
        set.put(i, draft(&i.to_string())).unwrap();
    }
    assert_eq!(set.put(MAX_RULES, draft("overflow")), Err(Invalid::Limit));
    assert_eq!(set.put(0, draft(" 1 ")), Err(Invalid::Duplicate));
    set.save(&path, &empty).unwrap();
    let saved = Rules::load(&path).unwrap();
    assert!(saved == set);
    set.remove(1);
    set.put(1, draft("updated")).unwrap();
    set.save(&path, &saved).unwrap();
    assert!(empty.save(&path, &saved).is_err());
    assert!(Rules::load(&path).unwrap() == set);
    let mut too_many = saved.0;
    too_many.push(draft("one more"));
    for bad in [
        serde_json::to_vec(&too_many).unwrap(),
        serde_json::to_vec(&[draft(&"t".repeat(MAX_TAG + 1))]).unwrap(),
        vec![b' '; MAX_BYTES as usize + 1],
        b"[{}]".to_vec(),
    ] {
        fs::write(&path, &bad).unwrap();
        assert!(Rules::load(&path).is_err());
        assert!(set.save(&path, &empty).is_err());
        assert_eq!(fs::read(&path).unwrap(), bad);
    }
}

#[test]
fn preview_combines_literals_without_cascading_and_respects_scope() {
    let dir = Library::new();
    let mut data: Vec<_> = (0..9).map(|i| dir.shot(&format!("{i}.png"))).collect();
    data[1].tags.insert("Q4".into());
    data[2].source = None;
    data[3].ocr_text = None;
    data[3].details.title = "paid 發票".into();
    data[4].kind = ItemKind::Document;
    data[5].kind = ItemKind::Recording;
    data[6].archived = true;
    data[7].source =
        CaptureSource::from_window("Révision".into(), "Q4".into()).and_then(|source| source.for_image(&data[7].path));
    data[7].ocr_text = Some("paid".into());
    data[8].tags.extend(["Q4".into(), "review".into()]);
    let mut plan = rules().preview(&data);
    let rows = plan.rows();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].added(), &BTreeSet::from(["Q4".into(), "new".into()]));
    assert_eq!(rows[1].added(), &BTreeSet::from(["review".into()]));
    assert_eq!(rows[1].state(), State::Tagged);
    assert_eq!(rows[2].added(), &BTreeSet::from(["Q4".into()]));
    assert_eq!(rows[3].state(), State::Unchanged);
    plan.set_included(3, true);
    assert!(!plan.rows()[3].included());
    plan.review_page(0, |_| None::<()>);
    assert_eq!(plan.rows()[0].state(), State::Unavailable);
    plan.set_included(0, true);
    assert!(plan.finish().is_none());
}

#[test]
fn skipped_and_favorite_stay_untouched_opt_in_preserves_manual_tags_undo_keeps_notes() {
    let dir = Library::new();
    let path = dir.0.join("history.json");
    let mut index = HistoryIndex::default();
    index.items = (0..5).map(|i| dir.shot(&format!("{i}.png"))).collect();
    index.items[1].tags.insert("manual".into());
    index.items[2].favorite = true;
    index.items[3].tags.insert("manual".into());
    let mut plan = rules().preview(&index.items);
    assert_eq!(plan.rows().iter().map(Row::included).collect::<Vec<_>>(), [true, false, false, false, true]);
    plan.set_included(1, true);
    plan.set_included(2, true);
    plan.set_included(4, false);
    let batch = plan.finish().unwrap();
    let original = index.clone();
    index.save(&path).unwrap();
    let undo = batch.apply(&mut index, &path).unwrap().unwrap();
    assert_eq!(index.items[0].tags, BTreeSet::from(["Q4".into(), "new".into()]));
    assert_eq!(index.items[1].tags, BTreeSet::from(["manual".into(), "Q4".into(), "review".into()]));
    assert_eq!(index.items[2..], original.items[2..]);
    assert_eq!(undo.rows().len(), 2);
    index.items[0].details.title = "edited later".into();
    index.save(&path).unwrap();
    assert!(undo.apply(&mut index, &path).unwrap().is_none());
    let mut expected = original;
    expected.items[0].details.title = "edited later".into();
    assert_eq!(index, expected);
    assert_eq!(HistoryIndex::load(&path).unwrap(), expected);
}

#[test]
fn window_title_from_a_different_capture_cannot_supply_a_match() {
    let dir = Library::new();
    let mut shot = dir.shot("source.png");
    let another = dir.shot("another.png");
    shot.source = another.source;
    let mut rules = Rules::default();
    rules.put(0, draft("title")).unwrap();
    assert!(rules.preview(&[shot]).rows().is_empty());
}

#[test]
fn stale_review_or_undo_never_publishes_partial_changes() {
    let dir = Library::new();
    let path = dir.0.join("history.json");
    let mut index = HistoryIndex::default();
    index.items = vec![dir.shot("a.png"), dir.shot("b.png")];
    let batch = rules().preview(&index.items).finish().unwrap();
    let conflict = |batch: &Batch, mut current: HistoryIndex| {
        current.save(&path).unwrap();
        let old = current.clone();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(batch.apply(&mut current, &path).err(), Some(Error::Conflict));
        assert_eq!(current, old);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    };
    for mutate in 0..5 {
        let mut stale = index.clone();
        match mutate {
            0 => stale.items[1].favorite = true,
            1 => stale.items[1].archived = true,
            2 => stale.items[1].ocr_text = None,
            3 => stale.items.push(stale.items[1].clone()),
            _ => stale.items[1].tags = BTreeSet::from(["manual".into()]),
        }
        conflict(&batch, stale);
    }
    let mut disk = serde_json::to_value(&index).unwrap();
    disk["future"] = true.into();
    fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();
    assert_eq!(batch.apply(&mut index, &path).err(), Some(Error::Conflict));
    assert_eq!(fs::read(&path).unwrap(), serde_json::to_vec(&disk).unwrap());
    index.save(&path).unwrap();
    let undo = batch.apply(&mut index, &path).unwrap().unwrap();
    let mut edited = index.clone();
    edited.items[1].tags.insert("manual".into());
    conflict(&undo, edited);
    fs::write(&index.items[1].path, b"another synthetic file").unwrap();
    conflict(&undo, index);
}
