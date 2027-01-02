use super::*;
use crate::history::{FileMeta, Filter, HistorySearch, ItemKind};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

struct Case {
    root: PathBuf,
    path: PathBuf,
    index: HistoryIndex,
}

impl Case {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("ocr-replace-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("history.json");
        let mut index = HistoryIndex::default();
        for (i, (name, kind, text)) in [
            ("a.png", ItemKind::Screenshot, Some("票.票.\nRECEIPT receipt")),
            ("b.lumora", ItemKind::Document, Some("票.")),
            ("c.png", ItemKind::Screenshot, Some("unmatched")),
            ("d.png", ItemKind::Screenshot, None),
            ("e.mov", ItemKind::Recording, Some("票.")),
        ]
        .into_iter()
        .enumerate()
        {
            let source = root.join(name);
            fs::write(&source, b"synthetic").unwrap();
            let mut item = HistoryItem::new(source.clone(), kind, FileMeta::of(&source).unwrap());
            item.created_at = 100 - i as u64;
            item.ocr_text = text.map(str::to_owned);
            item.tags.insert("票.".into());
            index.items.push(item);
        }
        index.save(&path).unwrap();
        Self { root, path, index }
    }

    fn checked(&self) -> CheckedOcr {
        let mut search = HistorySearch::new(Rc::new(self.index.items.clone()), Filter::All, "");
        search.set_all_selected(true);
        search.checked_ocr().unwrap()
    }

    fn plan(&self) -> ReplacePlan {
        ReplacePlan::preview(self.checked(), "票.", "$1").unwrap()
    }

    fn reject(&mut self, plan: &ReplacePlan) {
        let memory = self.index.clone();
        let disk = fs::read(&self.path).unwrap();
        assert_eq!(plan.apply(&mut self.index, &self.path).unwrap_err(), ReplaceError::Conflict);
        assert_eq!(self.index, memory);
        assert_eq!(fs::read(&self.path).unwrap(), disk);
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn previews_each_literal_hit_and_round_trips_only_changed_ocr() {
    let mut case = Case::new();
    let original = case.index.clone();
    let bytes = fs::read(&case.path).unwrap();
    let plan = case.plan();
    assert_eq!(plan.rows().iter().map(|r| r.hits).collect::<Vec<_>>(), [2, 1, 0, 0, 0]);
    assert_eq!((plan.changed(), plan.hits()), (2, 3));
    assert_eq!(plan.rows()[0].result.as_deref(), Some("$1$1\nRECEIPT receipt"));
    assert_eq!(plan.rows()[1].result.as_deref(), Some("$1"));
    assert!(!format!("{plan:?}").contains("RECEIPT"));
    assert_eq!(case.index, original);
    assert_eq!(fs::read(&case.path).unwrap(), bytes);
    let undo = plan.apply(&mut case.index, &case.path).unwrap();
    assert_eq!(undo.rows().len(), 2);
    assert_eq!(undo.rows()[0].result, original.items[0].ocr_text);
    let mut expected = original.clone();
    for (row, expected) in plan.rows().iter().zip(&mut expected.items).take(2) {
        expected.ocr_text.clone_from(&row.result);
        assert_eq!(fs::read(&expected.path).unwrap(), b"synthetic");
    }
    assert_eq!(case.index, expected);
    assert_eq!(HistoryIndex::load(&case.path).unwrap(), expected);
    undo.apply(&mut case.index, &case.path).unwrap();
    assert_eq!(case.index, original);
    assert_eq!(fs::read(&case.path).unwrap(), bytes);
}

#[test]
fn blank_replacement_is_an_indexed_empty_string_and_undo_preserves_whitespace() {
    let mut case = Case::new();
    let plan = ReplacePlan::preview(case.checked(), "票.", "").unwrap();
    let undo = plan.apply(&mut case.index, &case.path).unwrap();
    assert_eq!(case.index.items[0].ocr_text.as_deref(), Some("\nRECEIPT receipt"));
    assert_eq!(case.index.items[1].ocr_text.as_deref(), Some(""));
    assert!(!case.index.items[1].wants_ocr());
    undo.apply(&mut case.index, &case.path).unwrap();
    let plan = ReplacePlan::preview(case.checked(), "receipt", "receipt receipt").unwrap();
    assert_eq!(plan.hits(), 1);
    assert_eq!(plan.rows()[0].result.as_deref(), Some("票.票.\nRECEIPT receipt receipt"));
}

#[test]
fn invalid_fields_no_hits_and_oversized_expansion_never_write_a_prefix() {
    let mut case = Case::new();
    for (find, replace) in [("", "a"), ("x", "x"), ("\n", ""), ("x", "a\nb"), ("x", &"字".repeat(257))] {
        assert_eq!(ReplacePlan::preview(case.checked(), find, replace).unwrap_err(), ReplaceError::Invalid);
    }
    let no_hits = ReplacePlan::preview(case.checked(), "absent", "x").unwrap();
    assert_eq!(no_hits.apply(&mut case.index, &case.path).unwrap_err(), ReplaceError::NoChanges);
    let bytes = fs::read(&case.path).unwrap();
    case.index.items[1].ocr_text = Some("字".repeat(OCR_TEXT_MAX_CHARS));
    assert_eq!(ReplacePlan::preview(case.checked(), "字", "文文").unwrap_err(), ReplaceError::TooLarge);
    assert!(ReplacePlan::preview(case.checked(), "字", "🧾").is_ok());
    assert_eq!(fs::read(&case.path).unwrap(), bytes);
}

#[test]
fn late_text_deletion_duplicate_and_new_ocr_are_whole_batch_conflicts() {
    for change in 0..4 {
        let mut case = Case::new();
        let plan = case.plan();
        match change {
            0 => case.index.items[1].ocr_text = Some("new".into()),
            1 => {
                case.index.items.remove(1);
            }
            2 => case.index.items.push(case.index.items[1].clone()),
            _ => case.index.items[3].ocr_text = Some("票.".into()),
        }
        case.index.save(&case.path).unwrap();
        case.reject(&plan);
    }
}

#[test]
fn replaced_source_and_missing_identity_cannot_authorize_writes() {
    let mut case = Case::new();
    let plan = case.plan();
    let path = case.index.items[1].path.clone();
    let temp = case.root.join("swap");
    fs::write(&temp, b"different").unwrap();
    fs::rename(&temp, &path).unwrap();
    case.reject(&plan);
    case.index.items[1].file_identity = None;
    case.index.save(&case.path).unwrap();
    case.reject(&case.plan());
}

#[test]
fn divergent_or_unreadable_disk_index_is_never_overwritten() {
    let mut case = Case::new();
    let plan = case.plan();
    let mut external = case.index.clone();
    external.items[2].favorite = true;
    external.save(&case.path).unwrap();
    case.reject(&plan);
    fs::write(&case.path, b"{").unwrap();
    case.reject(&plan);
}

#[test]
fn disk_extension_on_unchecked_item_blocks_the_entire_replacement() {
    let mut case = Case::new();
    let mut checked = case.checked();
    checked.0.truncate(2);
    let plan = ReplacePlan::preview(checked, "票.", "章").unwrap();
    assert_eq!(plan.changed(), 2);

    // A newer writer added a field unknown to this version after review.
    let mut disk: serde_json::Value = serde_json::from_slice(&fs::read(&case.path).unwrap()).unwrap();
    disk["items"][2]["extra_caption"] = "synthetic caption".into();
    fs::write(&case.path, serde_json::to_vec_pretty(&disk).unwrap()).unwrap();
    assert_eq!(HistoryIndex::load(&case.path).unwrap(), case.index);
    case.reject(&plan);
}

#[test]
fn disk_extension_at_root_blocks_undo_and_preserves_retry() {
    let mut case = Case::new();
    let original = case.index.clone();
    let undo = case.plan().apply(&mut case.index, &case.path).unwrap();
    let committed = fs::read(&case.path).unwrap();
    let mut disk: serde_json::Value = serde_json::from_slice(&committed).unwrap();
    disk["extra_library_settings"] = serde_json::json!({"synthetic": true});
    fs::write(&case.path, serde_json::to_vec(&disk).unwrap()).unwrap();
    case.reject(&undo);

    fs::write(&case.path, committed).unwrap();
    undo.apply(&mut case.index, &case.path).unwrap();
    assert_eq!(case.index, original);
}

#[test]
fn disk_formatting_and_key_order_alone_do_not_block_replacement() {
    let mut case = Case::new();
    let disk: serde_json::Value = serde_json::from_slice(&fs::read(&case.path).unwrap()).unwrap();
    fs::write(&case.path, serde_json::to_vec(&disk).unwrap()).unwrap();
    let undo = case.plan().apply(&mut case.index, &case.path).unwrap();
    assert_eq!(undo.changed(), 2);
}

#[test]
fn failed_save_and_undo_conflict_leave_values_intact_and_undo_retryable() {
    let mut case = Case::new();
    let plan = case.plan();
    let before = case.index.clone();
    let failed = plan.commit(&mut case.index, |current, candidate| {
        assert_ne!(current.items[0].ocr_text, candidate.items[0].ocr_text);
        assert_ne!(current.items[1].ocr_text, candidate.items[1].ocr_text);
        Err(ReplaceError::Write)
    });
    assert_eq!(failed.unwrap_err(), ReplaceError::Write);
    assert_eq!(case.index, before);
    assert_eq!(HistoryIndex::load(&case.path).unwrap(), before);
    let undo = plan.apply(&mut case.index, &case.path).unwrap();
    let committed = case.index.clone();
    case.index.items[1].ocr_text = Some("newer correction".into());
    case.index.save(&case.path).unwrap();
    case.reject(&undo);
    case.index = committed;
    case.index.save(&case.path).unwrap();
    undo.apply(&mut case.index, &case.path).unwrap();
    assert_eq!(case.index, before);
    case.reject(&undo);
}
