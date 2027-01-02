// Simulate only AppKit input. Production menu dispatch, project rendering,
// workspace operations, preference queue, snapshot publication and disk I/O.
pub mod projects {
    include!("project_ui.rs");
    use std::collections::VecDeque;
    use std::fs;
    use Action::*;

    thread_local! {
        static ACTIONS: RefCell<VecDeque<Action>> = RefCell::default();
        static NAMES: RefCell<VecDeque<String>> = RefCell::default();
        static HINTS: RefCell<Vec<Msg>> = RefCell::default();
        static CONFIRM: Cell<bool> = const { Cell::new(false) };
        static PAGES: RefCell<Vec<(String, String, String, String, bool, bool)>> = RefCell::default();
    }

    mod dialog {
        use super::*;

        pub(super) fn name(_: (), _: &str, hint: Msg) -> Option<String> {
            HINTS.with_borrow_mut(|h| h.push(hint));
            NAMES.with_borrow_mut(VecDeque::pop_front)
        }

        pub(super) fn confirm(_: (), title: &str) -> bool {
            assert_eq!(title, trf(Msg::ProjectDeleteTitle, &[&"Launch"]));
            CONFIRM.get()
        }

        pub(super) fn show(_: (), page: &Page) -> Action {
            let action = ACTIONS.with_borrow_mut(VecDeque::pop_front).expect("unexpected project dialog");
            match action {
                Save => assert!(page.changed),
                Add => assert!(page.can_add),
                Remove => assert!(page.can_remove),
                Pin => assert!(!page.pinned && !page.archived),
                Choose(i) => assert!(i < page.names.len()),
                _ => {}
            }
            PAGES.with_borrow_mut(|pages| {
                pages.push((
                    page.names.get(page.active).cloned().unwrap_or_default(),
                    page.summary.clone(),
                    page.members.clone(),
                    page.selection.clone(),
                    page.can_add,
                    page.can_remove,
                ))
            });
            action
        }
    }

    fn fixture(empty: bool) -> (Rc<App>, Rc<State>) {
        let (app, state) = tag_window(0, false);
        if !empty {
            let mut rows = vec![];
            for (file, t, bytes, kind) in [
                ("later.png", 200, "abc", ItemKind::Screenshot),
                ("first.png", 100, "de", ItemKind::Screenshot),
                ("clip.mov", 50, "ignore", ItemKind::Recording),
            ] {
                let path = app.index_path.with_file_name(file);
                fs::write(&path, bytes).unwrap();
                let mut item = HistoryItem::new(path.clone(), kind, FileMeta::of(&path).unwrap());
                item.created_at = t;
                rows.push(item);
            }
            maintenance_rows(&app, rows);
        }
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        app.relabel_history();
        state.select_all(true);
        (app, state)
    }

    fn open(app: &Rc<App>, state: &Rc<State>, actions: &[Action], names: &[&str]) {
        assert!(state.organize_menu.enabled.get());
        assert_eq!(state.organize_menu.items.borrow()[1], tr(Msg::ProjectMenu));
        ACTIONS.replace(actions.iter().copied().collect());
        NAMES.replace(names.iter().map(|s| s.to_string()).collect());
        PAGES.take();
        HINTS.take();
        click_maintenance(app, state, Msg::ProjectMenu);
        finish_maintenance(app);
        assert!(ACTIONS.take().is_empty());
        assert!(NAMES.take().is_empty());
        if app.history.borrow().pending_preferences != 0 {
            finish_maintenance(app);
        }
    }

    fn reload(app: &Rc<App>) -> HistoryIndex {
        let disk = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(app.history.borrow().snapshot.as_ref(), &disk.items);
        let shared = app.history.borrow().index.clone();
        *shared.lock().unwrap().index.as_mut().unwrap() = disk.clone();
        maintenance_rows(app, disk.items.clone());
        disk
    }

    fn finish(app: &App) {
        assert!(app.warnings.take().is_empty());
        for item in app.history.borrow().snapshot.iter() {
            fs::remove_file(&item.path).unwrap();
        }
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
        let (app, state) = fixture(false);
        assert_eq!(state.organize_menu.items.borrow()[..2], ["Organize…", "Project Workspace…"]);
        assert_eq!(tr(Msg::ProjectNew), "New Project…");
        assert_eq!(tr(Msg::ProjectAdd), "Add Checked Screenshots");
        assert_eq!(tr(Msg::ProjectRemove), "Remove Checked Screenshots");
        open(&app, &state, &[New, Add, Pin, Save], &["Launch"]);
        let saved = reload(&app);
        assert!(saved.projects[0].pinned);
        assert_eq!(app.notices.take()[0].0, "Projects saved");
        state.update_query("later");
        state.select_all(true);
        open(&app, &state, &[Remove, Save], &[]);
        let pages = PAGES.take();
        assert_eq!(pages[0].0, "1. Pinned · Launch");
        assert_eq!(pages[0].1, "Screenshots · 2    Total size · 5 B    Newest first");
        assert_eq!(pages[0].3, "Checked screenshots · 1");
        assert!(pages[0].2.find("later.png").unwrap() < pages[0].2.find("first.png").unwrap());
        assert!(!pages[1].2.contains("later.png"));
        let saved = reload(&app);
        assert!(saved.items[0].project_ids.is_empty());
        assert_eq!(saved.items[1].project_ids, [1].into());
        assert!(saved.items[2].project_ids.is_empty());
        finish(&app);
    }

    #[test]
    fn localized_multi_project_actions_persist_and_delete_only_the_chosen_links() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state) = fixture(false);
            open(
                &app,
                &state,
                &[New, Add, New, Add, Rename, Pin, Archive, Save],
                &["Launch", "Beta", "launch", "Review"],
            );
            assert_eq!(HINTS.take().last(), Some(&Msg::ProjectDuplicate));
            let pages = PAGES.take();
            assert_eq!(pages[2].1, trf(Msg::ProjectSummary, &[&2, &"5 B"]));
            assert_eq!(pages[6].0, format!("1. {}", trf(Msg::ProjectPinned, &[&"Review"])));
            assert_eq!(pages[7].0, format!("2. {}", trf(Msg::ProjectArchived, &[&"Review"])));
            assert_eq!(pages[7].3, tr(Msg::ProjectReadOnly));
            assert!(!pages[7].4 && !pages[7].5);
            let disk = reload(&app);
            assert_eq!(disk.items[0].project_ids, [1, 2].into());
            assert_eq!(disk.items[1].project_ids, [1, 2].into());
            assert!(disk.items[2].project_ids.is_empty());
            let before = fs::read(&app.index_path).unwrap();
            CONFIRM.set(false);
            open(&app, &state, &[Delete, Cancel], &[]);
            assert_eq!(PAGES.take()[1].0, "1. Launch");
            CONFIRM.set(true);
            open(&app, &state, &[Delete, Cancel], &[]);
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            open(&app, &state, &[Choose(1), Archive, Choose(1), Delete, Save], &[]);
            let disk = reload(&app);
            assert_eq!(disk.projects.len(), 1);
            assert!(disk.projects[0].pinned && !disk.projects[0].archived);
            assert_eq!(disk.items[0].project_ids, [2].into());
            assert_eq!(disk.items[1].project_ids, [2].into());
            assert_eq!(fs::read(&disk.items[0].path).unwrap(), b"abc");
            assert_eq!(fs::read(&disk.items[1].path).unwrap(), b"de");
            finish(&app);
        }
    }

    #[test]
    fn empty_library_can_create_and_zero_matches_show_the_whole_project() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state) = fixture(true);
            open(&app, &state, &[New, Save], &["空"]);
            assert_eq!(PAGES.take()[0].1, tr(Msg::ProjectNone));
            assert_eq!(reload(&app).projects[0].name, "空");
            finish(&app);
            let (app, state) = fixture(false);
            open(&app, &state, &[New, Add, Save], &["All"]);
            state.update_query("unmatched");
            open(&app, &state, &[Cancel], &[]);
            let page = PAGES.take().pop().unwrap();
            assert_eq!(page.1, trf(Msg::ProjectSummary, &[&2, &"5 B"]));
            assert!(!page.4 && !page.5);
            finish(&app);
        }
    }

    #[test]
    fn external_index_change_preserves_disk_and_live_snapshot() {
        let (app, state) = fixture(false);
        let before = app.history.borrow().snapshot.clone();
        fs::write(&app.index_path, b"other writer").unwrap();
        open(&app, &state, &[New, Add, Save], &["Launch"]);
        assert_eq!(app.warnings.take(), [tr(Msg::ProjectConflict)]);
        assert_eq!(app.history.borrow().snapshot, before);
        assert!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().projects.is_empty());
        assert_eq!(fs::read(&app.index_path).unwrap(), b"other writer");
        finish(&app);
    }
}
