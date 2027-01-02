// Exercise the production review queue, keeper suggestions, Finder receipts,
// index commit and both undo entry points with the local Trash adapter.
mod history_cleanup {
    use super::near_dialog::*;
    use super::*;
    use std::fs;

    fn fixture() -> (Rc<App>, Rc<State>, HistoryIndex) {
        let (app, state) = tag_window(0, false);
        let mut index = HistoryIndex::default();
        for (i, name) in ["new", "sharp", "old", "star", "text", "keeper", "copy"].into_iter().enumerate() {
            let path = app.index_path.with_file_name(format!("{name}.png"));
            let mut pixels = Vec::new();
            for y in 0..16 {
                for x in 0..18 {
                    let delta = if i == 1 { 110 } else { 40 + i as u8 };
                    let v = if (x < 9) ^ (y < 8) ^ (i >= 5) { 128 + delta } else { 128 - delta };
                    pixels.extend_from_slice(&[v, v, v, 255]);
                }
            }
            fs::write(&path, pixels).unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.favorite = name == "star";
            row.created_at = 10 - i as u64;
            row.details.note = format!("Keep metadata {name}");
            row.ocr_text = Some(
                if name == "text" { "Completely different transcript" } else { "项目 January invoice 2027" }.into(),
            );
            if name == "copy" {
                let doc = path.with_extension("lumora");
                fs::write(&doc, b"synthetic layers").unwrap();
                row.document = Some(doc);
            }
            index.items.push(row);
        }
        index.save(&app.index_path).unwrap();
        maintenance_rows(&app, index.items.clone());
        app.relabel_history();
        state.update_query("keeper.png");
        assert_eq!(state.search.borrow().len(), 1);
        (app, state, index)
    }

    fn review(app: &Rc<App>, state: &Rc<State>, accept: bool) {
        // Select even the protected favorite and both keepers. Core must
        // independently exclude them regardless of the state of controls.
        ANSWERS.replace([Choice::Checked(2, vec![true; 4]), Choice::Checked(0, vec![true; 2])].into());
        CONFIRM.set(accept);
        click_maintenance(app, state, Msg::CleanupMenu);
        finish_maintenance(app);
        finish_maintenance(app);
        let views = PREVIEWS.take();
        assert_eq!(views.len(), 2);
        assert!(views[0].0.contains(&trf(Msg::CleanupScores, &[&100, &100])));
        assert!(views[0].0.contains(&trf(Msg::CleanupRule, &[&1])));
        assert_eq!(
            views[0].1,
            [
                (0, trf(Msg::HistoryNearFavorite, &[&1])),
                (2, trf(Msg::CleanupSharpest, &[&3])),
                (1, trf(Msg::HistoryDuplicatesNewest, &[&2])),
            ]
        );
        assert_eq!(TARGETS.take(), ["new.png", "old.png", "copy.png"]);
    }

    fn finish(app: &App, original: HistoryIndex) {
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), original);
        assert_eq!(*app.history.borrow().snapshot, original.items);
        assert!(app.history.borrow().last_cleanup.is_none());
        assert!(!app.history.borrow().cleanup_running);
        for item in original.items {
            for file in item.files() {
                assert!(file.is_file());
                fs::remove_file(file).unwrap();
            }
        }
        finish_tag_test(app);
    }

    fn move_and_restore() {
        let (app, state, original) = fixture();
        let menu = state.organize_menu.items.borrow().clone();
        for key in [Msg::CleanupMenu, Msg::CleanupUndo] {
            assert!(menu.contains(&tr(key).to_owned()));
        }
        let before = fs::read(&app.index_path).unwrap();
        let bytes: Vec<_> = original
            .items
            .iter()
            .flat_map(HistoryItem::files)
            .map(|file| (file.clone(), fs::read(&file).unwrap()))
            .collect();
        review(&app, &state, true);
        finish_maintenance(&app);
        assert_eq!(CLEANED.take(), Some(3));
        assert!(state.duplicates.enabled.get());
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items, *app.history.borrow().snapshot);
        assert_eq!(
            saved.items.iter().map(HistoryItem::file_name).collect::<Vec<_>>(),
            ["sharp.png", "star.png", "text.png", "keeper.png"]
        );
        assert!(saved.items[1].favorite);
        for (file, data) in &bytes {
            if saved.get(file).is_some() {
                assert_eq!(fs::read(file).unwrap(), *data);
            } else {
                assert!(!file.exists());
                let ext = if file.extension().unwrap() == "lumora" { "synthetic-doc-trash" } else { "synthetic-trash" };
                assert_eq!(fs::read(file.with_extension(ext)).unwrap(), *data);
            }
        }
        click_maintenance(&app, &state, Msg::CleanupUndo);
        assert_eq!(RESTORE_PATHS.take(), ["new.png", "old.png", "copy.png"]);
        assert!(app.history.borrow().last_cleanup.is_some());
        UNDO.set(true);
        click_maintenance(&app, &state, Msg::CleanupUndo);
        finish_maintenance(&app);
        assert_eq!(fs::read(&app.index_path).unwrap(), before);
        for (file, data) in bytes {
            assert_eq!(fs::read(file).unwrap(), data);
        }
        assert_eq!(app.notices.take()[0].1, trf(Msg::CleanupRestored, &[&3]));
        click_maintenance(&app, &state, Msg::CleanupUndo);
        assert_eq!(MESSAGE.take(), Some(Msg::CleanupNoUndo));
        finish(&app, original);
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
        assert_eq!(tr(Msg::HistoryOrganize), "Organize…");
        assert_eq!(tr(Msg::CleanupMenu), "Similar Screenshot Cleanup…");
        assert_eq!(tr(Msg::CleanupUndo), "Undo Last Screenshot Cleanup…");
        move_and_restore();
    }

    #[test]
    fn localized_two_groups_protect_favorite_and_restore_from_menu() {
        for lang in Language::ALL {
            set_language(lang);
            move_and_restore();
        }
    }

    #[test]
    fn declined_confirmation_does_nothing_and_immediate_undo_restores_all() {
        let (app, state, original) = fixture();
        review(&app, &state, false);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), original);
        assert!(app.history.borrow().last_cleanup.is_none());
        IMMEDIATE.set(true);
        review(&app, &state, true);
        finish_maintenance(&app);
        assert_eq!(CLEANED.take(), Some(3));
        finish_maintenance(&app);
        finish(&app, original);
    }
}
