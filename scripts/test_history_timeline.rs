// Production selection, routing, pair presentation, navigation and timestamp
// targets. Substitute the date formatter and modal controls on Linux.
pub mod timeline {
    include!("timeline_ui.rs");

    use std::fs;
    thread_local! {
        static STEPS: RefCell<Vec<Navigation>> = RefCell::default();
        static OPEN: Cell<Option<bool>> = const { Cell::new(None) };
        static PAGES: RefCell<Vec<Page>> = RefCell::default();
        static PAIRS: RefCell<Vec<Vec<String>>> = RefCell::default();
        static BEFORE_OPEN: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
    }

    pub fn show(_: (), mut series: Timeline) -> Option<HistoryItem> {
        let date = |t: u64| format!("T{t}");
        let record = |series: &Timeline| {
            PAIRS.with(|labels| labels.borrow_mut().push(pair_labels(series, &date)));
            PAGES.with(|pages| pages.borrow_mut().push(page(series, &date)));
        };
        record(&series);
        for action in STEPS.take() {
            navigate(&mut series, action);
            record(&series);
        }
        if let Some(hook) = BEFORE_OPEN.take() {
            hook();
        }
        target(&series, OPEN.take()?)
    }

    fn capture(dir: &Path, t: u64, title: &str, value: Option<&str>) -> HistoryItem {
        let mut item = package_item(dir, &format!("frame-{t}.png"), t);
        item.source = history::CaptureSource::from_window("Synthetic".into(), title.into())
            .and_then(|source| source.for_image(&item.path));
        item.ocr_text = value.map(str::to_owned);
        item
    }

    fn fixture() -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, state) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap().to_owned();
        let mut first = capture(&dir, 1, "Inbox", Some("🚀\n旧行\ncommon"));
        let document = first.path.with_extension("lumora");
        fs::write(&document, b"synthetic editable").unwrap();
        first.document = Some(document);
        maintenance_rows(
            &app,
            vec![
                capture(&dir, 4, "Inbox", Some("🚀\n新增\ncommon\nmore")),
                capture(&dir, 3, "Other", None),
                capture(&dir, 2, "Inbox", Some("🚀\n新增\ncommon")),
                first,
            ],
        );
        app.relabel_history();
        state.update_query("frame-2");
        assert_eq!(state.search.borrow().len(), 1);
        state.toggle_selection(0, true);
        (app, state, dir)
    }

    fn click(app: &Rc<App>, state: &Rc<State>, moves: &[Navigation], open_later: Option<bool>) -> Vec<Page> {
        STEPS.replace(moves.to_vec());
        OPEN.set(open_later);
        PAIRS.take();
        choose_organize(state, Msg::TimelineMenu);
        let action = state.list_export.take().unwrap();
        assert!(matches!(action, HistoryAction::WindowTimeline(_)));
        app.dispatch_maintenance(action);
        PAGES.take()
    }

    fn highlighted(page: &Page) -> Vec<(Change, String)> {
        let utf16: Vec<_> = page.body.encode_utf16().collect();
        page.highlights
            .iter()
            .map(|span| {
                let units = &utf16[span.start..span.start + span.length];
                (span.change, String::from_utf16(units).unwrap())
            })
            .collect()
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
        let (app, state, dir) = fixture();
        let menu = state.organize_menu.items.borrow().clone();
        assert_eq!(menu[0], "Organize…");
        assert!(menu.contains(&"Window Timeline…".to_string()));
        assert_eq!(tr(Msg::TimelineOpenEarlier), "Open Earlier");
        assert_eq!(tr(Msg::TimelineOpenLater), "Open Later");
        let pages = click(&app, &state, &[Navigation::Next], Some(true));
        let pairs = PAIRS.take();
        assert_eq!(pairs[0], ["Pair 1 of 2 · T1 → ★ T2", "Pair 2 of 2 · ★ T2 → T4"]);
        assert_eq!(pages[0].summary, "OCR lines · −1 removed   +1 added");
        assert_eq!(highlighted(&pages[0]), [(Change::Removed, "− 旧行".into()), (Change::Added, "+ 新增".into())]);
        assert_eq!(highlighted(&pages[1]), [(Change::Added, "+ more".into())]);
        assert_eq!(app.opened.take(), [(dir.join("frame-4.png"), false)]);
        assert_eq!(state.search.borrow().selected().len(), 1);
        assert!(app.warnings.take().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_moment_reopens_through_editor_across_filters_and_scopes() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state, dir) = fixture();
            use Navigation::*;
            let pages = click(&app, &state, &[Previous, Next, Previous], Some(false));
            assert!(pages[0].earlier.contains("frame-1.png"));
            assert!(pages[0].later.as_deref().unwrap().contains("frame-2.png"));
            assert_eq!(pages[0].body, pages[1].body);
            assert_eq!(pages[0].body, pages[3].body);
            assert_eq!(app.opened.take(), [(dir.join("frame-1.lumora"), true)]);
            click(&app, &state, &[Pair(1)], Some(false));
            assert_eq!(app.opened.take(), [(dir.join("frame-2.png"), false)]);
            let pages = click(&app, &state, &[Group(Scope::Application), Next, Next, Previous], Some(true));
            assert_eq!(PAIRS.take()[1].len(), 3);
            assert_eq!(pages[2].summary, tr(Msg::TimelineMissingLater));
            assert_eq!(pages[3].summary, tr(Msg::TimelineMissingEarlier));
            assert_eq!(pages[3].body, "🚀\n新增\ncommon\nmore");
            assert!(pages[2].highlights.is_empty() && pages[3].highlights.is_empty());
            assert_eq!(app.opened.take(), [(dir.join("frame-3.png"), false)]);
            click(&app, &state, &[Next, Next], Some(true));
            assert_eq!(app.opened.take(), [(dir.join("frame-4.png"), false)]);
            assert!(app.warnings.take().is_empty());
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn empty_single_unchanged_missing_source_and_wrong_selection() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state) = tag_window(0, false);
            let dir = app.index_path.parent().unwrap();
            let mut one = capture(dir, 1, "Title", None);
            maintenance_rows(&app, vec![one.clone()]);
            assert!(click(&app, &state, &[], None).is_empty());
            assert_eq!(app.warnings.take(), [tr(Msg::TimelineSelect)]);
            state.toggle_selection(0, true);
            let single = click(&app, &state, &[], Some(false));
            assert_eq!(single[0].summary, tr(Msg::TimelineSingle));
            assert_eq!(single[0].body, tr(Msg::TimelineMissing));
            assert!(single[0].later.is_none());
            assert_eq!(app.opened.take(), [(one.path.clone(), false)]);
            let mut two = capture(dir, 2, "Title", Some("  "));
            maintenance_rows(&app, vec![two.clone(), one.clone()]);
            state.select_all(true);
            assert!(click(&app, &state, &[], None).is_empty());
            assert_eq!(app.warnings.take(), [tr(Msg::TimelineSelect)]);
            state.toggle_selection(0, false);
            let blank = click(&app, &state, &[], None);
            assert_eq!(blank[0].summary, tr(Msg::TimelineMissing));
            assert!(blank[0].highlights.is_empty());
            one.ocr_text = Some("same".into());
            two.ocr_text = Some("same\n".into());
            maintenance_rows(&app, vec![two, one.clone()]);
            let equal = click(&app, &state, &[], None);
            assert_eq!(equal[0].summary, tr(Msg::TimelineUnchanged));
            assert!(equal[0].highlights.is_empty());
            one.source = None;
            maintenance_rows(&app, vec![one.clone()]);
            state.select_all(true);
            assert!(click(&app, &state, &[], None).is_empty());
            assert_eq!(app.warnings.take(), [tr(Msg::TimelineNoSource)]);
            one.kind = ItemKind::Recording;
            maintenance_rows(&app, vec![one]);
            state.select_all(true);
            assert!(click(&app, &state, &[], None).is_empty());
            assert_eq!(app.warnings.take(), [tr(Msg::TimelineSelect)]);
            assert!(app.opened.take().is_empty());
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn duplicate_path_arriving_during_review_blocks_jump_in_either_snapshot() {
        // The index and the window snapshot can be published at different
        // times. The first row still matches exactly in both cases.
        for index_only in [true, false] {
            let (app, state, dir) = fixture();
            let during_review = app.clone();
            BEFORE_OPEN.replace(Some(Box::new(move || {
                let mut h = during_review.history.borrow_mut();
                let mut alias = h.snapshot[0].clone();
                assert_eq!(alias.file_name(), "frame-4.png");
                alias.archived = true;
                if index_only {
                    h.index.lock().unwrap().index.as_mut().unwrap().items.push(alias);
                } else {
                    Rc::make_mut(&mut h.snapshot).push(alias);
                }
            })));
            click(&app, &state, &[Navigation::Next], Some(true));
            fs::remove_dir_all(dir).unwrap();
            assert!(app.opened.take().is_empty(), "ambiguous timeline jump opened the editor, index_only={index_only}");
            assert_eq!(app.warnings.take(), [tr(Msg::TimelineChanged)]);
        }
    }

    #[test]
    fn a_closed_window_changed_index_or_replaced_file_cannot_redirect_a_jump() {
        let (app, state, dir) = fixture();
        let live = app.history.borrow().generation.clone();
        BEFORE_OPEN.replace(Some(Box::new(move || {
            live.fetch_add(1, Ordering::SeqCst);
        })));
        click(&app, &state, &[], Some(true));
        assert!(app.opened.take().is_empty() && app.warnings.take().is_empty());
        let shared = app.history.borrow().index.clone();
        BEFORE_OPEN.replace(Some(Box::new(move || {
            shared.lock().unwrap().index.as_mut().unwrap().items[0].archived = true;
        })));
        click(&app, &state, &[Navigation::Next], Some(true));
        assert!(app.opened.take().is_empty());
        assert_eq!(app.warnings.take(), [tr(Msg::TimelineChanged)]);
        let file = dir.join("frame-2.png");
        BEFORE_OPEN.replace(Some(Box::new(move || fs::write(&file, b"replacement").unwrap())));
        click(&app, &state, &[], Some(true));
        assert!(app.opened.take().is_empty());
        assert_eq!(app.warnings.take(), [tr(Msg::TimelineChanged)]);
        fs::remove_dir_all(dir).unwrap();
    }
}
