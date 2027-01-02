use super::*;
use crate::history::{FileMeta, Filter, HistorySearch, ItemKind};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

fn scan(text: &str) -> Vec<(Kind, &str)> {
    scan::entities(text).collect()
}

#[test]
fn extracts_links_email_dates_and_amounts_in_original_order_without_nested_matches() {
    use Kind::*;
    let text = "参见（https://example.test/a_(b)?at=2024-02-29&mail=x@y.test），\n\
        user+tag@docs.example.test, WWW.Example.test/path.  2024年2月29日 ￥1,024.50元";
    assert_eq!(
        scan(text),
        [
            (Link, "https://example.test/a_(b)?at=2024-02-29&mail=x@y.test"),
            (Email, "user+tag@docs.example.test"),
            (Link, "WWW.Example.test/path"),
            (Date, "2024年2月29日"),
            (Amount, "￥1,024.50元"),
        ]
    );
    assert_eq!(scan("(HTTP://192.0.2.1:8080/文档)."), [(Link, "HTTP://192.0.2.1:8080/文档")]);
}

#[test]
fn comma_separated_dates_reach_preview_in_source_order() {
    let checked = CheckedOcr(vec![row("table.png", "2024-02-29,2024/03/01,2024.03.02")]);
    let preview = EntityPlan::preview(checked);
    assert_eq!(preview.as_ref().err(), None);
    let preview = preview.unwrap();
    assert_eq!(
        preview.rows().map(|(_, _, kind, value)| (kind, value)).collect::<Vec<_>>(),
        [(Kind::Date, "2024-02-29"), (Kind::Date, "2024/03/01"), (Kind::Date, "2024.03.02")]
    );
}

#[test]
fn comma_before_date_can_follow_a_numeric_column() {
    assert_eq!(scan("42,2024-02-29"), [(Kind::Date, "2024-02-29")]);
}

#[test]
fn comma_after_date_can_precede_a_numeric_column() {
    assert_eq!(scan("2024-02-29,42"), [(Kind::Date, "2024-02-29")]);
}

#[test]
fn comma_boundaries_preserve_amount_grouping_and_reject_numeric_fragments() {
    assert_eq!(scan("USD 1,234.50"), [(Kind::Amount, "USD 1,234.50")]);
    for text in ["12,34 USD", "$12,34", "1.2024-02-29", "2024.02.29.3", "X2024-02-29", "42,2023-02-29"] {
        assert!(scan(text).is_empty(), "{text}");
    }
}

#[test]
fn validates_calendar_days_and_currency_grouping_without_guessing_plain_numbers() {
    for value in ["1904-2-29", "2000/02/29", "2025.12.31", "2026年1月2日"] {
        assert_eq!(scan(value), [(Kind::Date, value)]);
    }
    for value in ["-$15.90", "£-2", "USD 1,234,567.80", "100.20 EUR", "¥25", "30元", "NT$900", "人民币 15.6元"] {
        assert_eq!(scan(value), [(Kind::Amount, value)]);
    }
    for value in [
        "1900-02-29",
        "2023年2月29日",
        "2024-13-01",
        "2026/4/31",
        "2024.01.011",
        "2026-1/2",
        "0000-01-01",
        "1,000.00",
        "1.2.3",
        "$12,34",
        "$3.141",
        "USD 1,2,3",
        "USD 4oops",
        "1234567890",
        "name@localhost",
        "x..y@example.test",
        "test@example..test",
        "a@-a.test",
        "https://",
        "https://bad..test",
        "www.x",
    ] {
        assert!(scan(value).is_empty(), "{value}");
    }
}

fn row(name: &str, text: &str) -> HistoryItem {
    let mut item = HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta::default());
    item.ocr_text = Some(text.to_owned());
    item
}

#[test]
fn preview_uses_only_indexed_ocr_and_deduplicates_per_capture() {
    let mut blank = row("https://ignored.test", "  ");
    blank.details.note = "$35".into();
    blank.tags.insert("test@example.test".into());
    let mut movie = row("clip.mov", "2025-03-02");
    movie.kind = ItemKind::Recording;
    assert_eq!(EntityPlan::preview(CheckedOcr(vec![blank, movie])).err(), Some(Msg::HistoryEntitiesNoMatches));
    let make = || EntityPlan::preview(CheckedOcr(vec![row("a", "$4 $4 2024-3-2"), row("b", "$4")])).unwrap();
    assert_eq!(make().rows().map(|(i, _, _, v)| (i, v)).collect::<Vec<_>>(), [(1, "$4"), (1, "2024-3-2"), (2, "$4")]);
    assert_eq!(make().confirm(&[true]).err(), Some(Msg::HistoryEntitiesConflict));
    assert_eq!(make().confirm(&[false; 3]).err(), Some(Msg::HistoryEntitiesExcluded));
    let chosen = make().confirm(&[false, true, true]).unwrap();
    assert_eq!(chosen.0[0].1, ["2024-3-2"]);
    assert_eq!(chosen.0[1].1, ["$4"]);
}

#[test]
fn refuses_oversized_reviews_without_returning_a_partial_plan() {
    let many = (0..=MAX_ENTITIES).map(|i| format!(" ${i}")).collect::<String>();
    for text in [many, "a".repeat(MAX_INPUT + 1)] {
        assert_eq!(
            EntityPlan::preview(CheckedOcr(vec![row("synthetic", &text)])).err(),
            Some(Msg::HistoryEntitiesLarge)
        );
    }
}

struct Library {
    index: HistoryIndex,
    file: PathBuf,
}

impl Library {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("entities-{}-{id}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut index = HistoryIndex::default();
        for (i, text) in ["$4 x@example.test", "https://example.test 2024/01/02", "€2"].iter().enumerate() {
            let path = root.join(format!("image-{i}.png"));
            fs::write(&path, b"synthetic").unwrap();
            let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            item.ocr_text = Some(text.to_string());
            item.details.note = "原文\n$4".into();
            item.details.title = "Sample".into();
            index.items.push(item);
        }
        let file = root.join("history.json");
        index.save(&file).unwrap();
        Self { index, file }
    }

    fn confirm(&self) -> Confirmed {
        let mut search = HistorySearch::new(Rc::new(self.index.items.clone()), Filter::All, "");
        search.set_selected(0, true);
        search.set_selected(1, true);
        EntityPlan::preview(search.checked_ocr().unwrap()).unwrap().confirm(&[true, true, false, true]).unwrap()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(self.file.parent().unwrap()).unwrap();
    }
}

#[test]
fn confirmed_copy_and_append_keep_original_notes_and_no_op_on_repeat() {
    let mut lib = Library::new();
    let mut expected = lib.index.clone();
    let plan = lib.confirm();
    assert_eq!(plan.copy_text(&lib.index).unwrap(), "$4\nx@example.test\n2024/01/02");
    assert_eq!(plan.append_notes(&mut lib.index, &lib.file), Ok(2));
    expected.items[0].details.note.push_str("\nx@example.test");
    expected.items[1].details.note.push_str("\n2024/01/02");
    assert_eq!(lib.index, expected);
    assert_eq!(HistoryIndex::load(&lib.file).unwrap(), expected);
    let bytes = fs::read(&lib.file).unwrap();
    assert_eq!(lib.confirm().append_notes(&mut lib.index, &lib.file), Ok(0));
    assert_eq!(fs::read(&lib.file).unwrap(), bytes);
}

#[test]
fn changed_note_duplicate_path_and_replaced_source_block_both_actions() {
    for change in 0..3 {
        let mut lib = Library::new();
        let plan = lib.confirm();
        match change {
            0 => lib.index.items[1].details.note.push_str(" external"),
            1 => lib.index.items.push(lib.index.items[1].clone()),
            _ => fs::write(&lib.index.items[1].path, b"new synthetic source").unwrap(),
        }
        let before = lib.index.clone();
        let bytes = fs::read(&lib.file).unwrap();
        assert_eq!(plan.copy_text(&lib.index), Err(Msg::HistoryEntitiesConflict));
        assert_eq!(plan.append_notes(&mut lib.index, &lib.file), Err(Msg::HistoryEntitiesConflict));
        assert_eq!(lib.index, before);
        assert_eq!(fs::read(&lib.file).unwrap(), bytes);
    }
}

#[test]
fn disk_extension_and_missing_index_prevent_any_note_mutation() {
    let mut lib = Library::new();
    let plan = lib.confirm();
    let before = lib.index.clone();
    let mut disk = serde_json::to_value(&lib.index).unwrap();
    disk["future_setting"] = true.into();
    let bytes = serde_json::to_vec(&disk).unwrap();
    fs::write(&lib.file, &bytes).unwrap();
    assert_eq!(plan.append_notes(&mut lib.index, &lib.file), Err(Msg::HistoryEntitiesConflict));
    assert_eq!(fs::read(&lib.file).unwrap(), bytes);
    fs::remove_file(&lib.file).unwrap();
    assert_eq!(plan.append_notes(&mut lib.index, &lib.file), Err(Msg::HistoryEntitiesConflict));
    assert!(!lib.file.exists());
    assert_eq!(lib.index, before);
}
