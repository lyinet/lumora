use super::*;
use crate::history::{FileMeta, Filter, HistorySearch, HistoryStatus, ItemKind, OcrPatch};
use std::rc::Rc;

fn item(created: u64, text: &str) -> HistoryItem {
    let mut item = HistoryItem::new(
        format!("virtual/invoice-{created}.png").into(),
        ItemKind::Screenshot,
        FileMeta { created, ..Default::default() },
    );
    item.ocr_text = Some(text.into());
    item.tags.insert("Review".into());
    item
}

fn draft(name: &str, keywords: &str) -> AlbumDraft {
    AlbumDraft { name: name.into(), keywords: keywords.into(), ..Default::default() }
}

#[test]
fn ocr_is_not_metadata_and_all_conditions_include_the_last_second() {
    let start = 1_709_164_800; // 2024-02-29 UTC
    let mut rule = draft(" Travel ", "invoice AND USD OR 收据");
    rule.tag = " Review ".into();
    rule.from = "2024-02-29".into();
    rule.through = rule.from.clone();
    let mut rows = vec![
        item(start - 1, "invoice usd"),
        item(start, "USD invoice"),
        item(start + DAY - 1, "收据"),
        item(start + DAY, "收据"),
        item(start + 1, "USD"), // invoice only in the filename
        item(start + 2, "invoice USD"),
        item(start + 3, "收据"),
    ];
    rows[5].tags = ["review".into()].into();
    rows[6].kind = ItemKind::Recording;
    let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "missing");
    assert_eq!(search.preview_album(rule.clone()), Ok(2));
    let mut book = SmartAlbums::default();
    book.put(None, rule).unwrap();
    search.set_albums(book, Some(0));
    assert_eq!(search.albums().entries().next().unwrap().name, "Travel");
    assert_eq!(search.album_counts(), [2]);
    assert_eq!(search.iter().map(|r| r.created_at).collect::<Vec<_>>(), [start, start + DAY - 1]);
}

#[test]
fn date_only_and_tag_only_allow_unrecognized_rows_and_one_sided_ranges() {
    let mut row = item(DAY, "");
    row.ocr_text = None;
    let search = HistorySearch::new(Rc::new(vec![row]), Filter::All, "");
    let mut rule = draft("One", "");
    rule.from = "1970-01-02".into();
    assert_eq!(search.preview_album(rule.clone()), Ok(1));
    rule.from.clear();
    rule.through = "1970-01-01".into();
    assert_eq!(search.preview_album(rule.clone()), Ok(0));
    rule.through.clear();
    rule.tag = "Review".into();
    assert_eq!(search.preview_album(rule), Ok(1));
    for date in ["1970-01-01", "2000-02-29", "2024-02-29", "2100-03-01", "9999-12-31"] {
        assert_eq!(&crate::format::format_utc(midnight(date).unwrap())[..10], date);
    }
    for date in ["2100-02-29", "2026-02-29", "2024-01-00", "2024-04-31", "2024-13-01", "2024-2-01", "年024-5-01"] {
        assert_eq!(midnight(date), Err(AlbumError::Date));
    }
}

#[test]
fn invalid_edits_leave_names_rules_and_order_intact() {
    let mut book = SmartAlbums::default();
    book.put(None, draft("First", "one")).unwrap();
    book.put(None, draft("第二", "two")).unwrap();
    let before = book.clone();
    for (rule, expected) in [
        (draft(" FIRST ", "two"), AlbumError::Duplicate),
        (draft("  ", "one"), AlbumError::Name),
        (draft("Space", " "), AlbumError::Empty),
        (draft("Long", &"图".repeat(257)), AlbumError::Field),
        (
            AlbumDraft { from: "2026-02-02".into(), through: "2026-02-01".into(), ..draft("X", "") },
            AlbumError::Reversed,
        ),
    ] {
        assert_eq!(book.put(Some(1), rule), Err(expected));
    }
    assert_eq!(book.put(Some(2), draft("Third", "three")), Err(AlbumError::Conflict));
    assert_eq!(book.remove(2), Err(AlbumError::Conflict));
    assert!(book == before);
    book.put(Some(0), draft("FIRST", "one OR two")).unwrap();
    assert_eq!(book.entries().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["FIRST", "第二"]);
    for i in 2..MAX_ALBUMS {
        book.put(None, draft(&i.to_string(), "entry")).unwrap();
    }
    assert_eq!(book.put(None, draft("Overflow", "extra")), Err(AlbumError::Full));
}

#[test]
fn counts_follow_all_pages_snapshots_and_archive_independently_of_grid_filters() {
    let mut rows: Vec<_> = (1..=140).rev().map(|i| item(i, "hit")).collect();
    rows[0].favorite = true;
    rows[139].archived = true;
    let mut book = SmartAlbums::default();
    book.put(None, draft("Hits", "hit")).unwrap();
    book.put(None, AlbumDraft { tag: "Review".into(), ..draft("Tag", "") }).unwrap();
    let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::All, "");
    search.set_albums(book, Some(0));
    search.set_all_selected(true);
    search.set_status(HistoryStatus::Favorites);
    assert_eq!(search.len(), 1);
    assert_eq!(search.album_counts(), [139, 139]);
    rows[135].ocr_text = None;
    rows[136].tags.clear();
    assert!(!search.replace_items(Rc::new(rows.clone()), 120));
    assert_eq!(search.album_counts(), [138, 138]);
    assert_eq!(search.status_counts()[0].1, 138);
    assert_eq!(search.selected().len(), 1);
    rows[0].ocr_text = None;
    assert!(search.replace_items(Rc::new(rows), 120));
    assert!(search.is_empty() && search.selected().is_empty());
    search.set_archive(true);
    assert_eq!(search.active_album(), None);
    assert_eq!(search.album_counts(), [1, 1]);
    search.open_album(Some(0));
    assert!(search.reset_filters());
    assert_eq!(search.active_album(), None);
    search.set_archive(false);
    assert_eq!(search.album_counts(), [137, 138]);
}

#[test]
fn ocr_patch_adds_and_removes_album_hits_without_pinning_the_snapshot() {
    let mut snapshot = Rc::new(vec![item(3, ""), item(2, "old"), item(1, "keep")]);
    let mut book = SmartAlbums::default();
    book.put(None, draft("Matches", "old OR keep")).unwrap();
    book.put(None, draft("New", "new")).unwrap();
    let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
    search.set_albums(book, Some(0));
    search.set_all_selected(true);
    let patch = OcrPatch(vec![(0, snapshot[0].clone(), "old".into()), (1, snapshot[1].clone(), "new".into())]);
    assert!(search.try_patch_ocr(&mut snapshot, patch));
    assert_eq!(search.album_counts(), [2, 1]);
    assert_eq!(search.iter().map(|r| r.created_at).collect::<Vec<_>>(), [3, 1]);
    assert_eq!(search.selected().len(), 1);
    assert!(search.selected().contains(&snapshot[2].path));
    assert!(search.replace_items(snapshot, 120));
    assert_eq!(search.album_counts(), [2, 1]);
}

#[test]
fn stale_writes_corrupt_files_and_blocked_destinations_do_not_replace_rules() {
    let root = std::env::temp_dir().join(format!("album-test-{}", std::process::id()));
    let path = root.join(FILE_NAME);
    let empty = SmartAlbums::load(&path).unwrap();
    let mut book = empty.clone();
    book.put(None, draft("One", "one")).unwrap();
    book.save(&path, &empty).unwrap();
    assert!(SmartAlbums::load(&path).unwrap() == book);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(empty.save(&path, &empty), Err(AlbumError::Conflict));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(book.save(&path.join("blocked"), &empty).is_err());
    for invalid in [b"[".to_vec(), b"[{}]".to_vec(), vec![b' '; MAX_BYTES as usize + 1]] {
        fs::write(&path, &invalid).unwrap();
        assert_eq!(book.save(&path, &empty), Err(AlbumError::Load));
        assert_eq!(fs::read(&path).unwrap(), invalid);
    }
    fs::remove_dir_all(root).unwrap();
}
