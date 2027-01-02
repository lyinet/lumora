use super::*;
use crate::history::{duplicates, matching_items, FileMeta, Filter, HistorySettings, Retention};
use std::fs;
use std::rc::Rc;

const DAY: u64 = 86400;
const NOW: u64 = 100 * DAY;

fn row(name: &str, age: u64, tag: &str, favorite: bool) -> HistoryItem {
    let mut item =
        HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta { created: NOW - age, ..Default::default() });
    if !tag.is_empty() {
        item.tags.insert(tag.into());
    }
    item.favorite = favorite;
    item
}

fn rows() -> Vec<HistoryItem> {
    vec![
        row("tag.png", 1, "待归档", false),
        row("exact.png", 30 * DAY, "other", false),
        row("old.png", 30 * DAY + 1, "", false),
        row("both.png", 48 * DAY, "待归档", false),
        row("favorite.png", 50 * DAY, "待归档", true),
    ]
}

fn scratch() -> PathBuf {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("archive-{}-{stamp}", std::process::id()));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn strict_age_tag_or_union_and_protected_favorites() {
    let mut data = rows();
    let mut future = row("future.png", 0, "", false);
    future.created_at = NOW + 1;
    data.push(future);
    data.push(row("unknown.png", NOW, "", false));
    for (days, tag, count, protected) in [
        ("", "", 0, 0),
        ("30", "", 2, 1),
        ("", "待归档", 2, 1),
        ("30", " 待归档 ", 3, 1),
        ("", "待归", 0, 0),
        ("4294967295", "OTHER", 0, 0),
        ("", "other", 1, 0),
    ] {
        let plan = ArchiveRules::parse(days, tag).unwrap().preview(&data, NOW);
        assert_eq!((plan.count(), plan.protected()), (count, protected));
    }
    for invalid in ["0", "-1", "1.5", "4294967296", "days"] {
        assert_eq!(ArchiveRules::parse(invalid, ""), Err(ArchiveError::InvalidDays));
    }
    assert_eq!(ArchiveRules::parse("", "a\nb"), Err(ArchiveError::InvalidTag));
}

#[test]
fn archive_reload_search_and_checked_restore_preserve_metadata() {
    let dir = scratch();
    let file = dir.join("history.json");
    let mut index = HistoryIndex { items: rows(), ..Default::default() };
    let rules = ArchiveRules::parse("30", "待归档").unwrap();
    let old = index.to_json();
    assert!(!old.contains("archive_rules") && !old.contains("archived"));
    index = HistoryIndex::parse(&old).unwrap();
    index.items[0].details.note = "review".into();
    index.items[0].ocr_text = Some("待审".into());
    let plan = rules.preview(&index.items, NOW);
    assert_eq!(plan.commit(&mut index, &file, Some(&ArchiveRules::default())), Ok(3));
    index = HistoryIndex::load(&file).unwrap();
    assert_eq!(index.archive_rules, rules);
    assert_eq!(rules.preview(&index.items, NOW).count(), 0);
    assert_eq!(matching_items(&index.items, Filter::All, "png").count(), 2);
    let mut s = HistorySearch::new(Rc::new(index.items.clone()), Filter::All, "");
    assert_eq!(s.len(), 2);
    s.set_all_selected(true);
    s.set_query("exact");
    s.set_archive(true);
    assert!(s.selected().is_empty());
    assert_eq!(s.len(), 3);
    assert_eq!(s.status_counts()[1].1, 0);
    assert_eq!(s.library_tags(), ["待归档"]);
    s.set_query("待审 OR review");
    assert_eq!(s.len(), 1);
    s.set_all_selected(true);
    assert_eq!(s.restore_checked().commit(&mut index, &file, None), Ok(1));
    s.replace_items(Rc::new(index.items.clone()), 120);
    assert!(s.in_archive() && s.is_empty() && s.selected().is_empty());
    s.set_archive(false);
    assert_eq!(s.len(), 3);
    assert_eq!(s.get(0).unwrap().details.note, "review");
    assert_eq!(s.get(0).unwrap().ocr_text.as_deref(), Some("待审"));
    assert_eq!(HistoryIndex::load(&file).unwrap(), index);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn changed_favorite_or_selection_and_write_failure_keep_original_state() {
    let dir = scratch();
    let file = dir.join("history.json");
    let mut index = HistoryIndex { items: rows(), ..Default::default() };
    let rules = ArchiveRules::parse("30", "待归档").unwrap();
    let plan = rules.preview(&index.items, NOW);
    let original = index.clone();
    let expected = Some(&original.archive_rules);
    assert_eq!(plan.clone().commit(&mut index, &dir, expected), Err(ArchiveError::Write));
    assert_eq!(index, original);
    index.items[0].favorite = true;
    assert_eq!(plan.clone().commit(&mut index, &file, expected), Err(ArchiveError::Changed));
    index.items[0].favorite = false;
    assert_eq!(plan.clone().commit(&mut index, &file, Some(&rules)), Err(ArchiveError::Changed));
    assert!(!file.exists());
    assert_eq!(plan.commit(&mut index, &file, expected), Ok(3));
    let mut s = HistorySearch::new(Rc::new(index.items.clone()), Filter::All, "");
    s.set_archive(true);
    s.set_all_selected(true);
    let before = index.clone();
    assert_eq!(s.restore_checked().commit(&mut index, &dir, None), Err(ArchiveError::Write));
    assert_eq!(index, before);
    index.items[0].size_bytes += 1;
    assert_eq!(s.restore_checked().commit(&mut index, &file, None), Err(ArchiveError::Changed));
    assert_eq!(HistoryIndex::load(&file).unwrap(), before);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rescan_cleanup_duplicates_and_live_ocr_respect_archive() {
    let dir = scratch();
    let mut index = HistoryIndex::default();
    for name in ["a.png", "b.png"] {
        let p = dir.join(name);
        fs::write(&p, b"same").unwrap();
        let mut item = HistoryItem::new(p.clone(), ItemKind::Screenshot, FileMeta::of(&p).unwrap());
        item.created_at = 1;
        index.items.push(item);
    }
    assert_eq!(duplicates::find(&index.items).len(), 1);
    index.items[0].archived = true;
    let mut scanned = index.items.clone();
    scanned[0].archived = false;
    index.refresh(scanned, FileMeta::of);
    assert!(index.items[0].archived);
    let cleanup = HistorySettings { retention: Retention::Days30, protect_tagged: false, protect_favorites: false };
    assert_eq!(cleanup.cleanup_count_sorted(&index.items, NOW), 1);
    assert_eq!(cleanup.cleanup_preview(&index.items, NOW).unwrap().count(), 1);
    assert!(duplicates::find(&index.items).is_empty());
    let mut snapshot = Rc::new(index.items.clone());
    let mut s = HistorySearch::new(snapshot.clone(), Filter::All, "backfill");
    let batch = vec![(0, index.items[0].clone(), "backfill".into())];
    let (_, patch) = index.backfill_ocr_batch(batch, true);
    assert!(s.try_patch_ocr(&mut snapshot, patch.unwrap()));
    assert!(s.is_empty());
    s.set_archive(true);
    s.set_query("backfill");
    assert_eq!(s.len(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn empty_library_can_save_and_disable_rules_without_creating_rows() {
    let dir = scratch();
    let file = dir.join("history.json");
    let mut index = HistoryIndex::default();
    let rules = ArchiveRules::parse("7", "").unwrap();
    assert_eq!(rules.preview(&[], NOW).count(), 0);
    assert_eq!(ArchivePlan::save_only(rules.clone()).commit(&mut index, &file, Some(&ArchiveRules::default())), Ok(0));
    assert_eq!(HistoryIndex::load(&file).unwrap().archive_rules, rules);
    assert_eq!(ArchivePlan::save_only(ArchiveRules::default()).commit(&mut index, &file, Some(&rules)), Ok(0));
    assert_eq!(HistoryIndex::load(&file).unwrap(), HistoryIndex::default());
    let mut s = HistorySearch::default();
    s.set_archive(true);
    assert!(!s.has_items());
    assert_eq!(s.restore_checked().commit(&mut index, &file, None), Err(ArchiveError::Changed));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restore_rejects_duplicate_path_masking_a_missing_checked_item() {
    let dir = scratch();
    let file = dir.join("history.json");
    let mut data = rows();
    data.truncate(2);
    for item in &mut data {
        item.archived = true;
    }
    let mut search = HistorySearch::new(Rc::new(data.clone()), Filter::All, "");
    search.set_archive(true);
    search.set_all_selected(true);
    let plan = search.restore_checked();
    let mut index = HistoryIndex { items: vec![data[0].clone(), data[0].clone()], ..Default::default() };
    assert_eq!(plan.commit(&mut index, &file, None), Err(ArchiveError::Changed));
    assert!(index.items.iter().all(|r| r.archived));
    assert!(!file.exists());
    fs::remove_dir_all(dir).unwrap();
}
