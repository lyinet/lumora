// Drive the production card controller, menu, worker callbacks and atomic
// writer. Only AppKit input and the thumbnail decoder use stand-ins.
pub mod inbox {
    include!("inbox_ui.rs");
    use std::collections::VecDeque;
    use std::fs;

    thread_local! {
        static KEYS: RefCell<VecDeque<char>> = RefCell::default();
        static INPUT: RefCell<VecDeque<Option<&'static str>>> = RefCell::default();
        static DISCARD: RefCell<VecDeque<bool>> = RefCell::default();
        static CARDS: RefCell<Vec<(String, String, String, bool)>> = RefCell::default();
        static HINTS: RefCell<Vec<Msg>> = RefCell::default();
    }

    mod dialog {
        use super::*;
        pub type Image = Vec<u8>;

        pub(super) fn show(_: (), card: &Card, image: Option<&Image>) -> Action {
            if let Some(image) = image {
                assert_eq!(image, PACKAGE_PNG);
            }
            assert_eq!(image.is_some(), card.preview);
            CARDS.with_borrow_mut(|log| {
                log.push((
                    card.title.clone(),
                    card.progress.clone(),
                    card.caption.clone().unwrap_or_default(),
                    card.preview,
                ))
            });
            let key = KEYS.with_borrow_mut(VecDeque::pop_front).expect("unexpected inbox card");
            let action = match key {
                '\r' => Action::Save,
                '\u{1b}' => Action::Close,
                _ => SHORTCUTS.iter().find(|(_, k, _)| *k == key.to_string()).unwrap().0,
            };
            assert!(card.enabled(action), "{action:?} disabled on {}", card.title);
            if !card.preview {
                for action in [Action::Project, Action::Tag, Action::Favorite, Action::Archive] {
                    assert!(!card.enabled(action));
                }
            }
            action
        }

        pub(super) fn name(_: (), title: Msg, hint: Msg, names: &[&str], _: &str) -> Option<String> {
            if title == Msg::InboxProject {
                assert!(!names.contains(&"Closed"));
                assert_eq!(names.first(), Some(&"Launch"));
            } else {
                assert_eq!(title, Msg::InboxTag);
                assert!(names.contains(&"existing"));
            }
            HINTS.with_borrow_mut(|log| log.push(hint));
            INPUT.with_borrow_mut(VecDeque::pop_front).expect("unexpected name dialog").map(str::to_owned)
        }

        pub(super) fn discard(_: ()) -> bool {
            DISCARD.with_borrow_mut(VecDeque::pop_front).expect("unexpected discard")
        }
    }

    fn fixture() -> (Rc<App>, Rc<State>) {
        use history::projects::Project;
        let (app, state) = tag_window(0, false);
        let dir = app.index_path.parent().unwrap();
        let mut rows = (0..11).map(|i| package_item(dir, &format!("shot-{i}.png"), 100 - i)).collect::<Vec<_>>();
        rows[5].tags.insert("existing".into());
        rows[6].favorite = true;
        rows[7].archived = true;
        rows[8].project_ids.insert(8);
        rows[9].kind = ItemKind::Recording;
        rows[10].kind = ItemKind::Document;
        {
            let h = app.history.borrow();
            let mut shared = h.index.lock().unwrap();
            let index = shared.index.as_mut().unwrap();
            index.projects = vec![
                Project { id: 7, name: "Launch".into(), pinned: true, archived: false },
                Project { id: 8, name: "Closed".into(), pinned: false, archived: true },
            ];
        }
        maintenance_rows(&app, rows);
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        app.relabel_history();
        (app, state)
    }

    fn open(app: &Rc<App>, state: &Rc<State>, keys: &str, names: &[Option<&'static str>]) {
        assert!(state.organize_menu.enabled.get());
        assert_eq!(state.organize_menu.items.borrow()[2], tr(Msg::InboxMenu));
        KEYS.replace(keys.chars().collect());
        INPUT.replace(names.iter().copied().collect());
        CARDS.take();
        HINTS.take();
        click_maintenance(app, state, Msg::InboxMenu);
        while app.history.borrow().reviewing_inbox {
            finish_maintenance(app);
        }
        assert!(KEYS.take().is_empty() && INPUT.take().is_empty() && DISCARD.take().is_empty());
        if app.history.borrow().pending_preferences > 0 {
            finish_maintenance(app);
        }
    }

    fn finish(app: &App) {
        assert!(!app.history.borrow().reviewing_inbox);
        assert!(app.warnings.take().is_empty());
        for row in app.history.borrow().snapshot.iter() {
            fs::remove_file(&row.path).unwrap();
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
        let (app, state) = fixture();
        assert_eq!(state.organize_menu.items.borrow()[..3], ["Organize…", "Project Workspace…", "Screenshot Inbox…"]);
        assert_eq!(
            SHORTCUTS.map(|(_, key, label)| (key, tr(label))),
            [
                ("p", "Add to Project…"),
                ("t", "Add Tag…"),
                ("f", "Favorite"),
                ("a", "Archive"),
                ("s", "Skip"),
                ("u", "Undo Last Step"),
            ]
        );
        let before = app.history.borrow().snapshot.clone();
        state.update_query("no matching rows");
        open(&app, &state, "ptfasus\r", &[Some("launch"), Some("  work  ")]);
        let cards = CARDS.take();
        assert_eq!(cards[0].0, "Screenshot Inbox · 1 of 5");
        assert_eq!(cards[0].1, "Sorted · 0    Skipped · 0    Remaining · 5");
        assert_eq!(cards[5].0, "Screenshot Inbox · Review complete");
        assert_eq!(cards[5].1, "Sorted · 4    Skipped · 1    Remaining · 0");
        assert_eq!(cards[4], cards[6]);
        assert!(cards[6].2.ends_with("shot-4.png"));
        assert_eq!(cards[5], cards[7]);
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items[0].project_ids, [7].into());
        assert_eq!(saved.items[1].tags, ["work".to_owned()].into());
        assert!(saved.items[2].favorite && saved.items[3].archived);
        assert_eq!(saved.items[4..], before[4..]);
        assert_eq!(&saved.items, app.history.borrow().snapshot.as_ref());
        assert_eq!(app.notices.take(), [("Saved", "Screenshots sorted · 4".to_owned())]);
        for row in &saved.items {
            assert_eq!(fs::read(&row.path).unwrap(), PACKAGE_PNG);
        }
        open(&app, &state, "a\r", &[]);
        assert_eq!(CARDS.take()[0].0, "Screenshot Inbox · 1 of 1");
        open(&app, &state, "\u{1b}", &[]);
        assert_eq!(CARDS.take()[0].0, "Screenshot Inbox");
        finish(&app);
    }

    #[test]
    fn localized_shortcuts_and_entry_match_the_guides() {
        let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
        let qa = fs::read_to_string("docs/inbox-metadata-qa.md").unwrap();
        for (lang, heading, readme) in [
            (Language::En, "English", Some("README.md")),
            (Language::ZhHans, "简体中文", Some("README.zh-CN.md")),
            (Language::ZhHant, "繁體中文", None),
        ] {
            set_language(lang);
            let section = format!("\n## {heading}\n");
            let entry = format!("{} → {}", tr(Msg::HistoryOrganize), tr(Msg::InboxMenu));
            let check = |text: &str| {
                assert!(text.contains(&entry), "{entry}");
                for (_, key, label) in SHORTCUTS {
                    let shortcut = format!("**{}**", key.to_ascii_uppercase());
                    assert!(
                        text.lines().any(|line| line.contains(&shortcut) && line.contains(tr(label))),
                        "{label:?} {lang:?}"
                    );
                }
                assert!(text.contains(tr(Msg::Save)));
            };
            for doc in [&guide, &qa] {
                check(doc.split_once(&section).unwrap().1.split("\n## ").next().unwrap());
            }
            if let Some(path) = readme {
                check(&fs::read_to_string(path).unwrap());
            }
        }
    }

    #[test]
    fn localized_undo_and_retry_then_save_a_prefix() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, state) = fixture();
            open(&app, &state, "ptfuausup\r", &[Some("Closed"), Some("New"), Some("  "), Some("tag"), Some("NEW")]);
            assert_eq!(
                HINTS.take(),
                [
                    Msg::InboxProjectHelp,
                    Msg::ProjectReadOnly,
                    Msg::HistoryTagName,
                    Msg::InboxTagHelp,
                    Msg::InboxProjectHelp
                ]
            );
            let cards = CARDS.take();
            assert_eq!(cards[0].0, trf(Msg::InboxTitle, &[&1, &5]));
            assert_eq!(cards[2], cards[4]);
            assert_eq!(cards[2], cards[6]);
            assert_eq!(cards[2], cards[8]);
            assert_eq!(cards[9].1, trf(Msg::InboxProgress, &[&3, &0, &2]));
            assert_eq!(app.notices.take()[0].1, trf(Msg::InboxSaved, &[&3]));
            let disk = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(disk.projects[2].name, "New");
            assert_eq!(disk.items[0].project_ids, [9].into());
            assert_eq!(disk.items[1].tags, ["tag".to_owned()].into());
            assert!(!disk.items[2].favorite && !disk.items[2].archived);
            assert_eq!(disk.items[2].project_ids, [9].into());
            assert_eq!(Inbox::new(&disk).unwrap().total(), 2);
            assert_eq!(&disk.items, app.history.borrow().snapshot.as_ref());
            finish(&app);
        }
    }

    #[test]
    fn cancel_editor_resume_discard_and_skip_only_leave_disk_and_revision_unchanged() {
        let (app, state) = fixture();
        let original = fs::read(&app.index_path).unwrap();
        let revision = app.history.borrow().snapshot_revision;
        DISCARD.replace([false, true].into());
        open(&app, &state, "tp\u{1b}\u{1b}", &[None, Some("Temporary")]);
        let cards = CARDS.take();
        assert_eq!(cards[0], cards[1]);
        assert_eq!(cards[2], cards[3]);
        open(&app, &state, "sssss\u{1b}", &[]);
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        assert_eq!(fs::read(&app.index_path).unwrap(), original);
        assert!(app.notices.take().is_empty());
        finish(&app);
    }

    #[test]
    fn unavailable_image_is_skippable_and_external_index_write_wins() {
        let (app, state) = fixture();
        let before = app.history.borrow().snapshot.clone();
        fs::write(&before[0].path, b"new synthetic image").unwrap();
        fs::write(&app.index_path, b"external update").unwrap();
        open(&app, &state, "sf\r", &[]);
        let cards = CARDS.take();
        assert!(!cards[0].3 && cards[1].3);
        assert_eq!(app.warnings.take(), [tr(Msg::InboxConflict)]);
        assert_eq!(app.history.borrow().snapshot, before);
        assert_eq!(fs::read(&app.index_path).unwrap(), b"external update");
        finish(&app);
    }

    #[cfg(unix)]
    fn move_and_link_back(path: &Path) -> PathBuf {
        let moved = path.with_extension("moved.png");
        fs::rename(path, &moved).unwrap();
        std::os::unix::fs::symlink(moved.file_name().unwrap(), path).unwrap();
        moved
    }

    #[cfg(unix)]
    #[test]
    fn moved_png_link_before_preview_is_skipped_without_blocking_the_next_card() {
        let (app, state) = fixture();
        let before = app.history.borrow().snapshot.clone();
        let moved = move_and_link_back(&before[0].path);
        open(&app, &state, "sf\r", &[]);
        let cards = CARDS.take();
        let disk = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(disk.items[0], before[0]);
        assert!(disk.items[1].favorite && cards[1].3);
        assert_eq!(fs::read(&moved).unwrap(), PACKAGE_PNG);
        fs::remove_file(moved).unwrap();
        finish(&app);
        assert!(!cards[0].3, "a moved PNG was still offered for sorting through a link");
    }

    #[cfg(unix)]
    #[test]
    fn moved_png_link_after_review_prevents_the_entire_pending_save() {
        let (app, state) = fixture();
        let before = app.history.borrow().snapshot.clone();
        let revision = app.history.borrow().snapshot_revision;
        let bytes = fs::read(&app.index_path).unwrap();
        KEYS.replace("pf\r".chars().collect());
        INPUT.replace([Some("Draft")].into());
        click_maintenance(&app, &state, Msg::InboxMenu);
        while app.history.borrow().reviewing_inbox {
            finish_maintenance(&app);
        }
        assert_eq!(app.history.borrow().pending_preferences, 1);
        let moved = move_and_link_back(&before[1].path);
        finish_maintenance(&app);
        let warnings = app.warnings.take();
        let unchanged = bytes == fs::read(&app.index_path).unwrap();
        assert_eq!(fs::read(&moved).unwrap(), PACKAGE_PNG);
        fs::remove_file(moved).unwrap();
        finish(&app);
        assert!(unchanged, "a moved PNG allowed the pending project and favorite to commit");
        assert_eq!(warnings, [tr(Msg::InboxConflict)]);
        assert!(app.notices.take().is_empty());
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        assert_eq!(app.history.borrow().snapshot, before);
        let h = app.history.borrow();
        let shared = h.index.lock().unwrap();
        let index = shared.index.as_ref().unwrap();
        assert_eq!(index.projects.len(), 2);
        assert_eq!(&index.items, before.as_ref());
    }

    #[test]
    fn repeated_open_and_closed_window_cannot_deliver_a_stale_card() {
        let (app, state) = fixture();
        click_maintenance(&app, &state, Msg::InboxMenu);
        click_maintenance(&app, &state, Msg::InboxMenu);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchPending)]);
        finish_work();
        let window = app.history.borrow_mut().close_window();
        app.history.borrow_mut().window = window;
        click_maintenance(&app, &state, Msg::InboxMenu);
        deliver(&app, 0);
        assert!(app.history.borrow().reviewing_inbox);
        KEYS.replace(['\u{1b}'].into());
        finish_maintenance(&app);
        assert!(KEYS.take().is_empty());
        finish(&app);
    }
}
