// Use the real activation, worker, geometry and counter. Only the modal
// controls and the Vision/image boundary use synthetic fixtures.
pub mod ocr_hits {
    use super::*;
    use history::ocr_hits::Hits;
    use lumora_core::Rect;
    include!("ocr_hits_geometry.rs");

    thread_local! {
        pub static FRAMES: RefCell<Vec<(String, Rect, Rect)>> = const { RefCell::new(Vec::new()) };
        pub static MOVES: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
        pub static EDIT: Cell<bool> = const { Cell::new(false) };
    }

    pub fn show(_: (), _: &(), mut hits: Hits) -> bool {
        let image = Rect::new(0., 0., 1200., 900.);
        let viewport = Rect::new(0., 0., 600., 300.);
        let record = |hits: &Hits| {
            let (frames, visible) = focus(hits, image, viewport);
            assert!(frames.iter().all(|frame| image.contains_rect(frame)));
            let frame = frames[0];
            assert!(visible.intersection(&hits.current().fragments[0]).is_some());
            FRAMES.with(|v| v.borrow_mut().push((counter(hits), frame, visible)));
        };
        record(&hits);
        for forward in MOVES.take() {
            hits.advance(forward);
            record(&hits);
        }
        EDIT.take()
    }
}

mod history_hits {
    use super::*;
    use lumora_core::{ocr::TextBox, Rect};
    use ocr_hits::{EDIT, FRAMES, MOVES};
    use std::fs;

    fn fixture() -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, s) = tag_window(0, false);
        let mut item = package_item(app.index_path.parent().unwrap(), "metadata.png", 1);
        item.ocr_text = Some("Find first\n\nfind\n\nFIND".into());
        let path = item.path.clone();
        maintenance_rows(&app, vec![item]);
        app.relabel_history();
        s.update_query("first");
        s.update_query("find AND first OR find");
        (app, s, path)
    }

    fn boxes() {
        ocr_table::BOXES.replace(Some(vec![
            TextBox::new("FIND", Rect::new(1160., 890., 40., 10.)),
            TextBox::new("Find first", Rect::new(0., 0., 100., 10.)),
            TextBox::new("find", Rect::new(580., 445., 40., 10.)),
        ]));
    }

    fn open(app: &Rc<App>, s: &Rc<State>) {
        s.item_action(0, HistoryAction::Reopen);
        let action = s.preset_event.take().unwrap();
        assert!(matches!(action, HistoryAction::LocateOcr(_)));
        app.dispatch_preset(action);
    }

    fn close(app: &App, path: PathBuf) {
        assert_eq!(fs::read(&path).unwrap(), PACKAGE_PNG);
        fs::remove_file(path).unwrap();
        finish_tag_test(app);
    }

    #[test]
    fn wide_split_match_scrolls_to_recognized_pixels_instead_of_the_empty_gap() {
        let mut item = HistoryItem::new("wide.png".into(), ItemKind::Screenshot, FileMeta::default());
        item.ocr_text = Some("截圖".into());
        let path = item.path.clone();
        let search = HistorySearch::new(Rc::new(vec![item]), Filter::All, "截圖");
        let boxes =
            [TextBox::new("截", Rect::new(8., 24., 20., 20.)), TextBox::new("圖", Rect::new(1172., 24., 20., 20.))];
        let hits = search.ocr_request(&path).unwrap().locate(&boxes, 1200, 900).unwrap();
        assert_eq!(hits.position(), (1, 1));
        let bounds = Rect::new(0., 0., 1200., 900.);
        let viewport = Rect::new(0., 0., 600., 300.);
        let (frames, visible) = ocr_hits::focus(&hits, bounds, viewport);
        assert!(visible.contains_rect(&boxes[0].rect), "no first glyph in {visible:?}");
        assert_eq!(frames, [Rect::new(5., 21., 26., 26.), Rect::new(1169., 21., 26., 26.)]);
        assert!(frames.iter().all(|frame| !frame.contains(hits.current().rect.mid())));
        let (_, full) = ocr_hits::focus(&hits, bounds, bounds);
        assert_eq!(full, bounds);
    }

    #[test]
    fn oversized_single_run_starts_at_its_first_visible_pixel() {
        let term = "a".repeat(300);
        let mut item = HistoryItem::new("long.png".into(), ItemKind::Screenshot, FileMeta::default());
        item.ocr_text = Some(term.clone());
        let path = item.path.clone();
        let search = HistorySearch::new(Rc::new(vec![item]), Filter::All, &term);
        let boxes = [TextBox::new(term, Rect::new(75., 400., 1210., 24.))];
        let hits = search.ocr_request(&path).unwrap().locate(&boxes, 1200, 900).unwrap();
        let (frames, visible) = ocr_hits::focus(&hits, Rect::new(0., 0., 1200., 900.), Rect::new(0., 0., 600., 300.));
        assert_eq!(frames[0].max_x(), 1200.);
        assert_eq!(visible.min_x(), 75.);
        assert_eq!(visible.mid().y, 412.);
    }

    #[test]
    fn current_query_wraps_and_centers_with_translated_counters() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s, path) = fixture();
            s.update_query("find");
            boxes();
            MOVES.replace(vec![false, true, true, true, true]);
            open(&app, &s);
            finish_maintenance(&app);
            let frames = FRAMES.take();
            assert_eq!(frames.len(), 6);
            for ((count, _, _), i) in frames.iter().zip([1, 3, 1, 2, 3, 1]) {
                assert_eq!(count, &trf(Msg::HistoryHitCount, &[&i, &3]));
            }
            assert_eq!(frames[0].1.min_x(), 0.);
            assert!(frames[0].1.width() < 100.);
            assert_eq!(frames[1].1, Rect::new(1157., 887., 43., 13.));
            assert_eq!(frames[1].2, Rect::new(600., 600., 600., 300.));
            assert_eq!(frames[3].2, Rect::new(300., 300., 600., 300.));
            assert!(app.opened.borrow().is_empty());
            assert!(!app.index_path.exists());
            boxes();
            EDIT.set(true);
            s.emit(HistoryAction::Reopen(path.clone()));
            app.dispatch_preset(s.preset_event.take().unwrap());
            finish_maintenance(&app);
            assert_eq!(FRAMES.take().len(), 1);
            assert_eq!(app.opened.take(), [(path.clone(), false)]);
            close(&app, path);
        }
    }

    #[test]
    fn missing_coordinates_or_different_text_fall_back_and_metadata_bypasses_vision() {
        let (app, s, path) = fixture();
        for input in [None, Some(vec![]), Some(vec![TextBox::new("Find", Rect::new(1., 1., 80., 10.))])] {
            ocr_table::BOXES.replace(input);
            open(&app, &s);
            finish_maintenance(&app);
            assert_eq!(app.opened.take(), [(path.clone(), false)]);
            assert!(FRAMES.take().is_empty());
        }
        for query in ["metadata", ""] {
            s.update_query(query);
            s.item_action(0, HistoryAction::Reopen);
            let event = s.preset_event.take().unwrap();
            assert!(matches!(event, HistoryAction::Reopen(_)));
            app.dispatch_preset(event);
            assert_eq!(app.opened.take(), [(path.clone(), false)]);
            assert!(WORK.with(|q| q.borrow().is_empty()));
        }
        close(&app, path);
    }

    #[test]
    fn close_newer_open_and_index_change_discard_late_results() {
        let (app, s, path) = fixture();
        boxes();
        open(&app, &s);
        finish_work();
        app.history.borrow().generation.fetch_add(1, Ordering::SeqCst);
        deliver(&app, 0);
        assert!(app.opened.take().is_empty() && FRAMES.take().is_empty());
        boxes();
        open(&app, &s);
        finish_work();
        app.dispatch_preset(HistoryAction::Reopen(path.clone()));
        deliver(&app, 0);
        assert_eq!(app.opened.take(), [(path.clone(), false)]);
        assert!(FRAMES.take().is_empty());
        boxes();
        open(&app, &s);
        finish_work();
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items[0].ocr_text = Some("corrected".into());
        deliver(&app, 0);
        assert!(app.opened.take().is_empty() && FRAMES.take().is_empty());
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryTextChanged)]);
        close(&app, path);
    }

    #[test]
    #[ignore = "run with --ignored --exact in a fresh process before any language switches"]
    fn default_english_entry() {
        use lumora_core::i18n::LanguagePref;
        assert_eq!(LanguagePref::default(), LanguagePref::English);
        for system in ["zh-Hans", "zh-Hant"] {
            assert_eq!(LanguagePref::default().resolve(&[system]), Language::En);
        }
        assert_eq!(language(), Language::En);
        let (app, s, path) = fixture();
        assert_eq!(tr(Msg::HistoryHitPrevious), "Previous Match");
        assert_eq!(tr(Msg::HistoryHitNext), "Next Match");
        assert_eq!(tr(Msg::HistoryHitTitle), "OCR search matches");
        s.update_query("find");
        boxes();
        MOVES.replace(vec![true, true]);
        open(&app, &s);
        finish_maintenance(&app);
        let counts: Vec<_> = FRAMES.take().into_iter().map(|frame| frame.0).collect();
        assert_eq!(counts, ["Match 1/3", "Match 2/3", "Match 3/3"]);
        close(&app, path);
    }
}

#[test]
fn history_templates_and_ocr_hits_guides_match_localized_controls() {
    use std::fs;

    let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
    for (lang, heading, readme) in [
        (Language::En, "English", Some("README.md")),
        (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
        (Language::ZhHant, "繁體中文", None),
    ] {
        let section = guide.split_once(&format!("## {heading}\n")).unwrap().1.split("\n## ").next().unwrap();
        let mut pages = vec![("docs/history-keyboard.md", section.to_owned())];
        if let Some(path) = readme {
            pages.push((path, fs::read_to_string(path).unwrap()));
        }
        set_language(lang);
        let count = trf(Msg::HistoryHitCount, &[&3, &12]);
        let menu = format!("{} → {}", tr(Msg::HistoryAnnotateWith), tr(Msg::HistoryBatchTemplates));
        let undo = format!("{} → {}", tr(Msg::HistoryAnnotateWith), tr(Msg::HistoryBatchUndo));
        for (path, page) in pages {
            for label in [
                menu.as_str(),
                undo.as_str(),
                tr(Msg::HistoryBatchReview),
                tr(Msg::HistoryBatchApply),
                tr(Msg::HistoryBatchUndoConfirm),
                tr(Msg::HistoryHitTitle),
                tr(Msg::HistoryHitPrevious),
                tr(Msg::HistoryHitNext),
                count.as_str(),
                tr(Msg::HistoryReopen),
            ] {
                assert!(page.contains(label), "{path} ({heading}) missing {label}");
            }
        }
    }
}
