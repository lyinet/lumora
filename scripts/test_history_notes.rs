// Real menu, tag matching, source checks, confirmation text, queue and I/O.
// The native chooser and confirmation button are simulated.
pub mod mock_notes {
    use super::*;
    thread_local! {
        pub static CHOOSE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
        pub static OFFERED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        pub static CONFIRM: Cell<bool> = const { Cell::new(false) };
        pub static REVIEW: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
    }
    pub fn choose(_: (), tags: &[String]) -> Option<Vec<String>> {
        OFFERED.with(|v| v.replace(tags.to_vec()));
        let chosen = CHOOSE.with(|v| v.take())?;
        assert!(chosen.iter().all(|tag| tags.contains(tag)));
        Some(chosen)
    }
    pub fn confirm(_: (), preview: &history::NotePreview) -> bool {
        REVIEW.with(|r| r.replace(Some(note_labels::preview_text(preview))));
        CONFIRM.get() && preview.saved() > 0
    }
}

fn click_notes(app: &Rc<App>, s: &Rc<State>, tags: &[&str], confirm: bool) {
    mock_notes::CHOOSE.with(|v| v.replace(Some(tags.iter().map(|s| s.to_string()).collect())));
    mock_notes::CONFIRM.set(confirm);
    choose_organize(s, Msg::HistoryExportNotes);
    dispatch_export(app, s);
}

#[test]
fn history_notes_multi_tag_preview_whole_library_and_frozen_content() {
    use mock_notes::*;
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
        data[0] = package_item(dir, "a/same.png", PAGE as u64);
        data[0].tags.extend(["Review".into(), "進度".into(), "not chosen".into()]);
        data[0].details.title = "Report [one]".into();
        data[0].ocr_text = Some("newest\n全文".into());
        data[1] = package_item(dir, "blank.png", PAGE as u64 - 1);
        data[1].tags.insert("Review".into());
        data[1].ocr_text = Some("　\n".into());
        data[2] = package_item(dir, "stale.png", PAGE as u64 - 2);
        data[2].tags.insert("進度".into());
        data[2].ocr_text = Some("outdated".into());
        data[3].kind = ItemKind::Recording;
        data[3].tags.extend(["Review".into(), "Recording".into()]);
        data[4].kind = ItemKind::Document;
        data[4].tags.extend(["進度".into(), "Document".into()]);
        data[PAGE] = package_item(dir, "b/same.png", 0);
        data[PAGE].tags.insert("Review".into());
        data[PAGE].archived = true;
        data[PAGE].ocr_text = Some("earliest".into());
        app.history_loaded((data, 2));
        s.update_query("no-hits");
        assert!(s.search.borrow().is_empty());
        assert!(s.search.borrow().selected().is_empty());
        SAVE_TO.with(|v| v.replace(Some(dir.to_owned())));
        click_notes(&app, &s, &["進度", "Review"], true);
        assert_eq!(OFFERED.with(|v| v.take()), ["Review", "not chosen", "進度"]);
        assert!(s.ocr_export_busy.get());
        fs::write(dir.join("stale.png"), b"replacement").unwrap();
        finish_work();
        assert!(SAVE_PANELS.with(|p| p.borrow().is_empty()));
        deliver(&app, 0);
        let (summary, lines) = REVIEW.with(|r| r.take()).unwrap();
        assert_eq!(summary, trf(Msg::HistoryNotesCounts, &[&4, &2, &2]));
        assert_eq!(
            lines,
            [
                format!("Review  ·  {}", trf(Msg::HistoryNotesGroup, &[&3, &1])),
                format!("進度  ·  {}", trf(Msg::HistoryNotesGroup, &[&2, &1])),
            ]
        );
        assert_eq!(SAVE_PANELS.with(|p| p.take())[0].1, tr(Msg::HistoryNotesChoose));
        let root = dir.join("Lumora OCR");
        assert!(!root.exists());
        set_language(if lang == Language::En { Language::ZhHans } else { Language::En });
        finish_work();
        deliver(&app, 0);
        assert!(!s.ocr_export_busy.get());
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryNotesSaved), trf(Msg::HistoryNotesSummary, &[&"Lumora OCR", &2, &2, &2]))]
        );
        let index = fs::read_to_string(root.join("index.md")).unwrap();
        assert!(index.starts_with(&format!("# {}", Msg::HistoryNotesTitle.text(lang))));
        assert!(!index.contains("not chosen") && !index.contains("Recording"));
        let shared = fs::read_to_string(root.join("001-Review.md")).unwrap();
        assert_name_order(&shared, &["newest\n全文", "blank.png", Msg::HistoryNotesSkipped.text(lang), "earliest"]);
        assert!(shared.contains(r"## Report \[one\]") && shared.contains("## same.png"));
        assert!(shared.contains("1970-01-01 00:00:00Z"));
        let chinese = fs::read_to_string(root.join("002-進度.md")).unwrap();
        assert!(chinese.contains("newest\n全文") && !chinese.contains("earliest"));
        assert!(chinese.contains(Msg::HistoryNotesSkipped.text(lang)) && !chinese.contains("outdated"));
        assert_eq!(fs::read_dir(root).unwrap().count(), 3);
        assert!(WRITES.with(|writes| writes.borrow().is_empty()));
        assert!(!app.index_path.exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn history_notes_no_tags_no_selection_empty_text_cancel_and_busy() {
    use mock_notes::*;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        click_notes(&app, &s, &[], true);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesNoTags)]);
        let mut row = rows(&[1]).pop().unwrap();
        row.tags.insert("A".into());
        app.history_loaded((vec![row], 2));
        click_notes(&app, &s, &[], true);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesEmpty)]);
        choose_organize(&s, Msg::HistoryExportNotes);
        dispatch_export(&app, &s); // Cancel in the tag chooser.
        assert!(!s.ocr_export_busy.get());
        app.history.borrow_mut().pending_preferences = 1;
        click_notes(&app, &s, &["A"], true);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryArchiveBusy)]);
        app.history.borrow_mut().pending_preferences = 0;
        click_notes(&app, &s, &["A"], true);
        click_notes(&app, &s, &["A"], true);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageBusy)]);
        finish_work();
        deliver(&app, 0);
        let (summary, _) = REVIEW.with(|r| r.take()).unwrap();
        assert!(summary.contains(&trf(Msg::HistoryNotesCounts, &[&1, &0, &1])));
        assert!(summary.contains(tr(Msg::HistoryNotesNoText)));
        assert!(SAVE_PANELS.with(|p| p.take()).is_empty());
        assert!(!s.ocr_export_busy.get());
        assert!(WORK.with(|q| q.borrow().is_empty()));
        finish_tag_test(&app);
    }
}

#[test]
fn history_notes_single_tag_cancel_moved_source_changed_library_and_failed_write() {
    use std::fs;
    let (app, s) = tag_window(0, false);
    let dir = app.index_path.parent().unwrap();
    let mut row = package_item(dir, "shot.png", 1);
    row.tags.extend(["one".into(), "two".into()]);
    row.ocr_text = Some("current".into());
    app.history_loaded((vec![row.clone()], 2));
    let review = |confirm| {
        click_notes(&app, &s, &["one"], confirm);
        finish_work();
        deliver(&app, 0);
    };
    review(false);
    assert!(!s.ocr_export_busy.get());
    assert!(SAVE_PANELS.with(|p| p.take()).is_empty());
    review(true); // Cancel in the destination picker.
    assert_eq!(SAVE_PANELS.with(|p| p.take()).len(), 1);
    assert!(WORK.with(|q| q.borrow().is_empty()));
    click_notes(&app, &s, &["one"], true);
    finish_work();
    app.history_loaded((vec![row.clone()], 3));
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesChanged)]);
    assert!(SAVE_PANELS.with(|p| p.take()).is_empty());
    SAVE_TO.with(|v| v.replace(Some(row.path.clone())));
    review(true);
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesFailed)]);
    assert_eq!(fs::read(&row.path).unwrap(), PACKAGE_PNG);
    SAVE_TO.with(|v| v.replace(Some(dir.to_owned())));
    review(true);
    fs::write(&row.path, b"changed").unwrap();
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesChanged)]);
    assert!(!dir.join("Lumora OCR").exists());
    assert!(app.notices.borrow().is_empty());
    assert!(!s.ocr_export_busy.get());
    row.file_identity = history::SourceFile::of(&row.path);
    app.history_loaded((vec![row], 4));
    choose_organize(&s, Msg::HistoryArchiveView);
    SAVE_TO.with(|v| v.replace(Some(dir.to_owned())));
    review(true);
    finish_work();
    deliver(&app, 0);
    let root = dir.join("Lumora OCR");
    assert!(root.join("001-one.md").exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    assert!(!fs::read_to_string(root.join("index.md")).unwrap().contains("two"));
    assert!(!s.ocr_export_busy.get());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn history_notes_legacy_index_counts_indexed_text_but_exports_only_verified_sources() {
    use std::fs;
    // Older schema-1 records can carry indexed OCR without any file identity.
    // Missing tags, archive flags, annotations and details must remain optional.
    let legacy = r#"{"schema_version":1,"items":[
        {"path":"virtual/old.png","created_at":10,"kind":"screenshot","tags":["A","B"],"ocr_text":"unverified"},
        {"path":"virtual/plain.png","created_at":20,"kind":"screenshot"},
        {"path":"virtual/movie.mov","created_at":30,"kind":"recording","favorite":true,"tags":["A"]}
    ]}"#;
    for lang in Language::ALL {
        set_language(lang);
        let (app, state) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        fs::write(&app.index_path, legacy).unwrap();
        let mut old = HistoryIndex::parse(legacy).unwrap().items;
        assert!(old.iter().all(|row| !row.archived && row.annotation_template.is_none()));
        assert!(old.iter().all(|row| row.details.title.is_empty()));
        let mut current = package_item(dir, "current.png", 40);
        current.tags.insert("A".into());
        current.ocr_text = Some("verified text".into());
        current.archived = true;
        old.insert(0, current);
        app.history_loaded((old, 2));
        choose_organize(&state, Msg::HistoryStatistics);
        dispatch_export(&app, &state);
        let (summary, lines) = STATS_PANEL.with(|v| v.take()).unwrap();
        assert!(summary.contains(&trf(Msg::HistoryStatsTotals, &[&4, &1, &1])));
        assert!(summary.contains("66.7%") && summary.contains("2/3"));
        assert_eq!(&lines[1..3], ["3  ·  A", "1  ·  B"]);
        assert_eq!(lines.last().unwrap(), "1970-01  ·  3");

        SAVE_TO.with(|v| v.replace(Some(dir.to_owned())));
        click_notes(&app, &state, &["A", "B"], true);
        finish_work();
        deliver(&app, 0);
        let (summary, groups) = mock_notes::REVIEW.with(|v| v.take()).unwrap();
        assert_eq!(summary, trf(Msg::HistoryNotesCounts, &[&2, &1, &1]));
        assert_eq!(groups.len(), 2);
        assert!(groups[0].contains(&trf(Msg::HistoryNotesGroup, &[&2, &1])));
        assert!(groups[1].contains(&trf(Msg::HistoryNotesGroup, &[&1, &1])));
        finish_work();
        deliver(&app, 0);
        let root = dir.join("Lumora OCR");
        let a = fs::read_to_string(root.join("001-A.md")).unwrap();
        let b = fs::read_to_string(root.join("002-B.md")).unwrap();
        assert!(a.contains("verified text") && !b.contains("verified text"));
        for note in [&a, &b] {
            assert!(note.contains("## old.png") && note.contains("1970-01-01 00:00:10Z"));
            assert_eq!(note.matches(tr(Msg::HistoryNotesSkipped)).count(), 1);
            assert!(!note.contains("unverified") && !note.contains("movie.mov"));
        }
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryNotesSaved), trf(Msg::HistoryNotesSummary, &[&"Lumora OCR", &1, &2, &1]))]
        );
        assert_eq!(fs::read_to_string(&app.index_path).unwrap(), legacy);
        fs::remove_dir_all(dir).unwrap();
    }
}

// A damaged or older index can claim one primary path in both sections.
// A tag filter must not hide the second claim from the export conflict check.
#[test]
fn history_notes_archive_alias_cannot_hide_behind_an_unselected_tag() {
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        let mut shot = package_item(dir, "first/shared.png", 3);
        shot.tags.insert("shelf".into());
        shot.ocr_text = Some("older text".into());
        let mut other = package_item(dir, "other/shared.png", 1);
        other.tags.insert("independent".into());
        other.ocr_text = Some("separate capture".into());
        let original = vec![shot.clone(), other];
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = original.clone();
        app.history_loaded((original, 1));
        archive_setup(&app, &s, history::ArchiveRules::parse("", "shelf").unwrap(), Some(true));
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryArchiveDone));

        // Inject only the inconsistent second record, keeping the real
        // archive result, file identity and stored index format.
        let mut broken = HistoryIndex::load(&app.index_path).unwrap();
        assert!(broken.items[0].archived);
        shot.tags.clear();
        shot.tags.insert("desk".into());
        shot.ocr_text = Some("conflicting text".into());
        broken.items.push(shot);
        broken.save(&app.index_path).unwrap();
        let before = fs::read(&app.index_path).unwrap();
        let loaded = HistoryIndex::load(&app.index_path).unwrap();
        app.history.borrow().index.lock().unwrap().index = Some(loaded.clone());
        app.history_loaded((loaded.items, 3));
        choose_organize(&s, Msg::HistoryStatistics);
        dispatch_export(&app, &s);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryStatsConflict)]);
        let root = dir.join("Lumora OCR");
        for tags in [&["desk"][..], &["shelf"][..], &["desk", "shelf"][..]] {
            SAVE_TO.with(|p| p.replace(Some(dir.to_owned())));
            click_notes(&app, &s, tags, true);
            // Drain the simulated preview and writer if the action was accepted.
            for _ in 0..2 {
                if WORK.with(|q| q.borrow().is_empty()) {
                    break;
                }
                finish_work();
                deliver(&app, 0);
            }
            assert!(!root.join("index.md").exists(), "ambiguous archive path produced a note package for {tags:?}");
            assert!(!root.exists());
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryNotesConflict)]);
            assert!(mock_notes::REVIEW.with(|p| p.take()).is_none());
            assert!(SAVE_PANELS.with(|p| p.take()).is_empty());
            assert!(!s.ocr_export_busy.get());
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            choose_organize(&s, Msg::HistoryArchiveView);
        }
        // A distinct primary path with the same basename remains exportable.
        click_notes(&app, &s, &["independent"], true);
        finish_work();
        deliver(&app, 0);
        assert!(mock_notes::REVIEW.with(|p| p.take()).is_some());
        assert_eq!(SAVE_PANELS.with(|p| p.take()).len(), 1);
        finish_work();
        deliver(&app, 0);
        let note = fs::read_to_string(root.join("001-independent.md")).unwrap();
        assert!(
            note.contains("separate capture") && !note.contains("older text") && !note.contains("conflicting text")
        );
        assert_eq!(fs::read(&app.index_path).unwrap(), before);
        fs::remove_dir_all(dir).unwrap();
    }
}
