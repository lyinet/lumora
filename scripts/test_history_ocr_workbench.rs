// Script only the modal buttons. Exercise the real menu, grouping, callback
// queues, clipboard adapter and index transaction on synthetic captures.
pub mod ocr_workbench {
    include!("ocr_workbench_dialog.rs");
    use std::collections::VecDeque;
    use std::fs;
    use Action::*;

    thread_local! {
        static ACTIONS: RefCell<VecDeque<Action>> = RefCell::default();
        static VIEWS: RefCell<Vec<Vec<String>>> = RefCell::default();
        static DURING: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
    }

    fn show(_: (), title: &str, help: &str, rows: &[(Option<&str>, &str)], _: Option<usize>) -> Action {
        let mut view = vec![title.to_owned(), help.to_owned()];
        for &(heading, text) in rows {
            if let Some(label) = heading {
                view.push(label.to_owned());
            }
            view.push(text.to_owned());
        }
        VIEWS.with_borrow_mut(|views| views.push(view));
        if let Some(hook) = DURING.take() {
            hook();
        }
        ACTIONS.with_borrow_mut(|actions| actions.pop_front().expect("unexpected workbench"))
    }

    const SAMPLE: &str = "费用 ￥9，2024-02-29 联系 user@example.test https://example.test\n\
        ~~~rust\nfn main() {\n    run();\n}\n~~~\n项目\tQty\n茶\t2";
    const ALL: &str =
        "https://example.test\nuser@example.test\n2024-02-29\n￥9\nfn main() {\n    run();\n}\n项目\tQty\n茶\t2";

    fn fixture(text: &str) -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, state) = tag_window(0, false);
        let path = app.index_path.with_file_name("demo.png");
        fs::write(&path, b"synthetic").unwrap();
        let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        item.ocr_text = Some(text.into());
        item.details.note = "Keep this".into();
        item.details.title = "Review".into();
        item.favorite = true;
        maintenance_rows(&app, vec![item]);
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        app.relabel_history();
        state.select_all(true);
        (app, state, path)
    }

    fn open(app: &Rc<App>, state: &Rc<State>, actions: &[Action]) {
        assert!(ACTIONS.take().is_empty());
        ACTIONS.replace(actions.iter().copied().collect());
        click_maintenance(app, state, Msg::WorkbenchMenu);
        finish_maintenance(app);
    }

    fn finish(app: &App, path: PathBuf) {
        assert!(ACTIONS.take().is_empty());
        assert!(WRITES.take().is_empty());
        VIEWS.take();
        fs::remove_file(path).unwrap();
        finish_tag_test(app);
    }

    #[test]
    #[ignore = "fresh process with default language"]
    fn default_english_entry() {
        use lumora_core::i18n::LanguagePref;
        assert_eq!(LanguagePref::default(), LanguagePref::English);
        for system in ["zh-Hans", "zh-Hant"] {
            assert_eq!(LanguagePref::default().resolve(&[system]), Language::En);
        }
        assert_eq!(language(), Language::En);
        let (app, state, path) = fixture(SAMPLE);
        let menu = state.organize_menu.items.borrow().clone();
        assert_eq!(menu[0], "Organize…");
        assert!(menu.contains(&"OCR Extraction Workbench…".to_owned()));
        assert_eq!(tr(Msg::WorkbenchCopyAll), "Copy All");
        assert_eq!(tr(Msg::WorkbenchSave), "Save to Note");
        open(&app, &state, &[Copy(1), CopyAll]);
        finish_maintenance(&app);
        finish_maintenance(&app);
        let views = VIEWS.take();
        assert_eq!(views[0][0], "OCR results · demo.png");
        assert_eq!(
            views[0][2..],
            [
                "Link",
                "https://example.test",
                "Email",
                "user@example.test",
                "Date",
                "2024-02-29",
                "Amount",
                "￥9",
                "Code block",
                "fn main() {\n    run();\n}",
                "Table row",
                "项目\tQty",
                "茶\t2"
            ]
        );
        assert!(views[1][1].ends_with("Copied result 2"));
        assert_eq!(WRITES.take(), ["user@example.test", ALL]);
        open(&app, &state, &[Save]);
        finish_maintenance(&app);
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert!(saved.items[0].details.note.contains("Code block\nfn main() {\n    run();\n}"));
        assert!(app.warnings.take().is_empty());
        finish(&app, path);
    }

    #[test]
    fn localized_groups_copy_multiple_rows_then_all_without_changing_history() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state, path) = fixture(SAMPLE);
            let before = fs::read(&app.index_path).unwrap();
            assert!(state.organize_menu.items.borrow().contains(&tr(Msg::WorkbenchMenu).to_owned()));
            open(&app, &state, &[Copy(4), Copy(6), CopyAll]);
            for _ in 0..3 {
                finish_maintenance(&app);
            }
            let views = VIEWS.take();
            assert_eq!(views.len(), 3);
            assert_eq!(views[0][1], trf(Msg::WorkbenchHelp, &[&7]));
            for (i, key) in [
                Msg::HistoryEntitiesLink,
                Msg::HistoryEntitiesEmail,
                Msg::HistoryEntitiesDate,
                Msg::HistoryEntitiesAmount,
                Msg::WorkbenchCode,
                Msg::WorkbenchTableRow,
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(views[0][2 + i * 2], tr(key));
            }
            assert!(views[2][1].ends_with(&trf(Msg::WorkbenchCopied, &[&7])));
            assert_eq!(WRITES.take(), ["fn main() {\n    run();\n}", "茶\t2", ALL]);
            assert_eq!(app.notices.take()[0].0, tr(Msg::WorkbenchCopiedAll));
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            finish(&app, path);
        }
    }

    #[test]
    fn saved_note_survives_reload_editor_reopen_and_repeat_save() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state, path) = fixture(SAMPLE);
            let mut expected = app.history.borrow().snapshot[0].clone();
            expected.details.note = format!("Keep this\n{}\nhttps://example.test\n\n{}\nuser@example.test\n\n{}\n2024-02-29\n\n{}\n￥9\n\n{}\nfn main() {{\n    run();\n}}\n\n{}\n项目\tQty\n茶\t2",
                tr(Msg::HistoryEntitiesLink), tr(Msg::HistoryEntitiesEmail), tr(Msg::HistoryEntitiesDate),
                tr(Msg::HistoryEntitiesAmount), tr(Msg::WorkbenchCode), tr(Msg::WorkbenchTableRow));
            open(&app, &state, &[Save]);
            finish_maintenance(&app);
            assert_eq!(app.notices.take()[0].0, tr(Msg::WorkbenchSaved));
            assert_eq!(app.history.borrow().snapshot[0], expected);
            let saved = fs::read(&app.index_path).unwrap();
            maintenance_rows(&app, vec![]);
            maintenance_rows(&app, HistoryIndex::load(&app.index_path).unwrap().items);
            app.history_reopen(&path, None);
            assert_eq!(app.opened.take(), [(path.clone(), false)]);
            state.select_all(true);
            choose_organize(&state, Msg::HistoryEditDetails);
            assert_eq!(state.tags.details_opened.take().unwrap().1, expected.details);
            open(&app, &state, &[Save]);
            finish_maintenance(&app);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryEntitiesUnchanged)]);
            assert_eq!(fs::read(&app.index_path).unwrap(), saved);
            assert_eq!(fs::read(&path).unwrap(), b"synthetic");
            finish(&app, path);
        }
    }

    #[test]
    fn cancel_empty_missing_selection_and_no_matches_have_no_side_effects() {
        for (text, warning) in
            [("  ", Some(Msg::WorkbenchEmpty)), ("no matches", Some(Msg::WorkbenchNoMatches)), (SAMPLE, None)]
        {
            let (app, state, path) = fixture(text);
            let before = fs::read(&app.index_path).unwrap();
            state.select_all(false);
            click_maintenance(&app, &state, Msg::WorkbenchMenu);
            assert_eq!(app.warnings.take(), [tr(Msg::WorkbenchSelect)]);
            state.select_all(true);
            if let Some(key) = warning {
                open(&app, &state, &[]);
                assert_eq!(app.warnings.take(), [tr(key)]);
            } else {
                open(&app, &state, &[Close]);
            }
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            finish(&app, path);
        }
    }

    #[test]
    fn stale_index_failed_copy_and_newer_clipboard_cannot_publish_results() {
        let (app, state, path) = fixture(SAMPLE);
        let before = fs::read(&app.index_path).unwrap();
        open(&app, &state, &[CopyAll]);
        WRITES.with_borrow_mut(|writes| writes.push("newer".into()));
        finish_maintenance(&app);
        assert_eq!(WRITES.take(), ["newer"]);
        open(&app, &state, &[Copy(0)]);
        FAIL_WRITE.set(true);
        finish_maintenance(&app);
        FAIL_WRITE.set(false);
        assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
        let shared = app.history.borrow().index.clone();
        DURING.replace(Some(Box::new(move || {
            shared.lock().unwrap().index.as_mut().unwrap().items[0].details.note = "new edit".into();
        })));
        open(&app, &state, &[Save]);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryEntitiesConflict)]);
        assert_eq!(fs::read(&app.index_path).unwrap(), before);
        finish(&app, path);
    }
}
