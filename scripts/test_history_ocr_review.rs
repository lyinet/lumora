// Simulate only AppKit input and Vision observations. Use the real menu,
// context/highlight, validation, summary, index transaction and undo.
pub mod ocr_review {
    include!("ocr_review_dialog.rs");

    thread_local! {
        static ANSWERS: RefCell<std::collections::VecDeque<String>> = RefCell::new(Default::default());
        pub(super) static PROMPTS: RefCell<Vec<(String, String, String)>> = RefCell::new(Vec::new());
    }

    pub(super) fn answers(values: &[&str]) {
        assert!(ANSWERS.take().is_empty());
        ANSWERS.replace(values.iter().map(|s| s.to_string()).collect());
        PROMPTS.take();
    }

    fn edit(_: (), progress: &str, details: &str, value: &str) -> Option<Choice> {
        PROMPTS.with(|p| p.borrow_mut().push((progress.into(), details.into(), value.into())));
        let answer = ANSWERS.with(|a| a.borrow_mut().pop_front().expect("unexpected review step"));
        match answer.as_str() {
            "<cancel>" => None,
            "<ignore>" => Some(Choice::Ignore),
            "<accept>" => Some(Choice::AcceptRemaining),
            "<confirm>" => Some(Choice::Confirm(value.into())),
            _ => Some(Choice::Confirm(answer)),
        }
    }
}

mod history_review {
    use super::*;
    use lumora_core::{ocr::TextBox, Rect};
    use std::fs;

    fn fixture(value: &str) -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, s) = tag_window(0, false);
        let path = app.index_path.with_file_name("proof.png");
        fs::write(&path, b"synthetic scan").unwrap();
        let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        item.ocr_text = Some(value.into());
        item.favorite = true;
        maintenance_rows(&app, vec![item]);
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        app.relabel_history();
        s.select_all(true);
        (app, s, path)
    }

    fn open(app: &Rc<App>, s: &Rc<State>, edits: &[&str], summary: &[isize]) {
        responses(summary);
        ocr_review::answers(edits);
        click_maintenance(app, s, Msg::HistoryReview);
        finish_maintenance(app);
    }

    fn close(app: &App, path: &Path) {
        ocr_review::answers(&[]);
        assert!(WORK.with(|w| w.borrow().is_empty()));
        assert!(MAIN.with(|m| m.borrow().is_empty()));
        fs::remove_file(path).unwrap();
        finish_tag_test(app);
    }

    #[test]
    fn guides_match_the_localized_queue_actions_and_limits() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
        for (lang, heading, readme) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            let route = |key: Msg| format!("**{} → {}**", Msg::HistoryOrganize.text(lang), key.text(lang));
            let entry = route(Msg::HistoryReview);
            let undo = route(Msg::HistoryOcrReplaceUndo);
            assert!(architecture.contains(&entry) && architecture.contains(&undo));
            let check = |section: &str| {
                let after = section.split_once(&entry).expect("OCR review entry").1;
                let review = after.split_once(&undo).expect("review undo route").0;
                for key in [
                    Msg::HistoryReviewConfirm,
                    Msg::HistoryReviewIgnore,
                    Msg::HistoryReviewAccept,
                    Msg::HistoryOcrReplaceApply,
                ] {
                    assert!(review.contains(&format!("**{}**", key.text(lang))), "{lang:?} {key:?}");
                }
                for value in ["80%", "256", "20,000", "history.json"] {
                    assert!(review.contains(value), "{lang:?} {value}");
                }
            };
            let section = guide.split_once(&format!("## {heading}\n")).unwrap().1;
            check(section.split("\n## ").next().unwrap());
            if let Some(path) = readme {
                let doc = fs::read_to_string(path).unwrap();
                check(doc.split("\n### ").find(|part| part.contains(&entry)).unwrap());
            }
        }
    }

    #[test]
    fn localized_menu_highlights_occurrences_and_updates_search_disk_and_undo() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s, path) = fixture("字� w0rd w0rd 1O2 □");
            let old = fs::read(&app.index_path).unwrap();
            let rev = app.history.borrow().snapshot_revision;
            s.update_query("字�");
            s.select_all(true);
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryReview).to_owned()));
            open(&app, &s, &["文字", "<confirm>", "<ignore>", "<accept>"], &[2]);
            let prompts = ocr_review::PROMPTS.take();
            assert_eq!(prompts.len(), 4);
            for (i, (progress, details, word)) in prompts.iter().enumerate() {
                assert_eq!(*progress, trf(Msg::HistoryReviewProgress, &[&"proof.png", &i, &5]));
                assert!(details.contains(&format!("【{word}】")));
                assert!(details.contains(tr(Msg::HistoryReviewRule)));
            }
            assert!(prompts[2].1.contains("文字 w0rd 【w0rd】 1O2"));
            let summary = ALERTS.take().pop().unwrap();
            assert_eq!(summary[0], trf(Msg::HistoryReviewSummary, &[&5, &3, &1, &1]));
            assert!(summary.iter().any(|line| line == "文字 w0rd w0rd 1O2 □"));
            assert_eq!(fs::read(&app.index_path).unwrap(), old);
            finish_maintenance(&app);
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items[0].ocr_text.as_deref(), Some("文字 w0rd w0rd 1O2 □"));
            assert!(saved.items[0].favorite);
            assert_eq!(fs::read(&path).unwrap(), b"synthetic scan");
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            assert_eq!(app.history.borrow().snapshot_revision, rev + 1);
            assert_eq!(s.search.borrow().len(), 0);
            s.update_query("文字");
            assert_eq!(s.search.borrow().len(), 1);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryOcrReplaceDone));
            responses(&[2]);
            click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
            finish_maintenance(&app);
            assert_eq!(s.search.borrow().len(), 0);
            assert_eq!(fs::read(&app.index_path).unwrap(), old);
            assert!(app.warnings.take().is_empty());
            close(&app, &path);
        }
    }

    #[test]
    fn actual_scored_run_flags_only_the_low_confidence_occurrence() {
        let (app, s, path) = fixture("tea tea");
        let mut run = TextBox::new("tea", Rect::new(40., 0., 24., 12.));
        run.confidence = Some(0.45);
        ocr_table::BOXES.replace(Some(vec![run, TextBox::new("tea", Rect::new(0., 0., 24., 12.))]));
        open(&app, &s, &["", "leaf"], &[2]);
        let prompts = ocr_review::PROMPTS.take();
        assert_eq!(prompts.len(), 2);
        assert!(prompts[0].1.contains("tea 【tea】"));
        assert!(prompts[0].1.contains(&trf(Msg::HistoryReviewScore, &[&"45.0"])));
        assert!(prompts[1].1.contains(tr(Msg::HistoryReviewInvalid)));
        assert_eq!(prompts[0].0, prompts[1].0);
        finish_maintenance(&app);
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items[0].ocr_text.as_deref(), Some("tea leaf"));
        close(&app, &path);
    }

    #[test]
    fn no_selection_multiple_empty_or_clean_do_not_enter_review() {
        let (app, s) = tag_window(2, false);
        for selected in [false, true] {
            s.select_all(selected);
            click_maintenance(&app, &s, Msg::HistoryReview);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryReviewSelect)]);
        }
        finish_tag_test(&app);
        for (value, key) in [("", Msg::HistoryReviewNoText), ("normal", Msg::HistoryReviewEmpty)] {
            let (app, s, path) = fixture(value);
            open(&app, &s, &[], &[]);
            assert_eq!(app.warnings.take(), [tr(key)]);
            assert!(ocr_review::PROMPTS.take().is_empty());
            close(&app, &path);
        }
    }

    #[test]
    fn unchanged_or_cancelled_queue_never_writes_or_creates_undo() {
        let (app, s, path) = fixture("h0t 1O2");
        let old = fs::read(&app.index_path).unwrap();
        let rev = app.history.borrow().snapshot_revision;
        open(&app, &s, &["hot", "<cancel>"], &[]);
        assert!(ALERTS.take().is_empty());
        open(&app, &s, &["hot", "<accept>"], &[1]);
        open(&app, &s, &["<accept>"], &[1]);
        let summary = ALERTS.take().pop().unwrap();
        assert_eq!(summary[0], trf(Msg::HistoryReviewSummary, &[&2, &2, &0, &0]));
        assert!(!summary.contains(&tr(Msg::HistoryOcrReplaceApply).to_string()));
        assert!(app.history.borrow().last_ocr_replace.is_none());
        assert_eq!(app.history.borrow().snapshot_revision, rev);
        assert_eq!(fs::read(&app.index_path).unwrap(), old);
        close(&app, &path);
    }

    #[test]
    fn pending_save_checks_disk_source_and_window_lifetime() {
        for case in 0..3 {
            let (app, s, path) = fixture("h0t");
            open(&app, &s, &["hot"], &[2]);
            match case {
                0 => fs::write(&path, b"changed").unwrap(),
                1 => {
                    let mut external = HistoryIndex::load(&app.index_path).unwrap();
                    external.items[0].ocr_text = Some("newer".into());
                    external.save(&app.index_path).unwrap();
                }
                _ => {
                    app.history.borrow_mut().close_window();
                }
            }
            let before = fs::read(&app.index_path).unwrap();
            finish_maintenance(&app);
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            assert!(app.history.borrow().last_ocr_replace.is_none());
            if case == 2 {
                assert!(app.warnings.take().is_empty());
            } else {
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryOcrReplaceConflict)]);
            }
            close(&app, &path);
        }
    }

    #[test]
    fn newer_index_while_recognizing_drops_stale_prompt() {
        let (app, s, path) = fixture("h0t");
        ocr_review::answers(&[]);
        click_maintenance(&app, &s, Msg::HistoryReview);
        finish_work();
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items[0].ocr_text = Some("hot".into());
        deliver(&app, 0);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryTextChanged)]);
        assert!(ocr_review::PROMPTS.take().is_empty());
        close(&app, &path);
    }
}
