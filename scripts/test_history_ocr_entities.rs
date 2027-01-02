// Compile the production review text and button dispatch. Replace only the
// AppKit modal controls with a response and per-row checkbox states.
pub mod ocr_entities {
    include!("ocr_entities_dialog.rs");

    #[allow(non_upper_case_globals)]
    const NSAlertThirdButtonReturn: isize = 3;
    thread_local! {
        pub static INPUT: RefCell<(isize, Vec<bool>)> = RefCell::new((1, Vec::new()));
        pub static PREVIEW: RefCell<Vec<String>> = RefCell::new(Vec::new());
    }

    fn choose(_: (), summary: &str, labels: &[(String, String)]) -> (isize, Vec<bool>) {
        let mut lines = vec![summary.to_owned()];
        lines.extend(labels.iter().map(|(label, _)| label.clone()));
        PREVIEW.replace(lines);
        INPUT.take()
    }
}

mod history_entities {
    use super::*;
    use lumora_core::i18n::LanguagePref;
    use std::fs;

    #[test]
    fn calendar_and_entity_guides_follow_localized_menus_and_default_english() {
        assert_eq!(LanguagePref::default().resolve(&["zh-TW", "zh-CN"]), Language::En);
        for (lang, path) in [(Language::En, "README.md"), (Language::ZhHans, "README.zh-CN.md")] {
            let doc = fs::read_to_string(path).unwrap();
            let section = |title: &str| {
                let heading = format!("### {title}\n");
                let (_, rest) = doc.split_once(&heading).expect("missing guide");
                rest.split_once("\n### ").unwrap().0
            };
            let calendar = section(Msg::HistoryCalendarTitle.text(lang));
            for key in [
                Msg::HistoryTimeRangeAll,
                Msg::HistoryCalendar,
                Msg::HistoryCalendarPrevious,
                Msg::HistoryCalendarNext,
                Msg::HistoryCalendarCurrent,
            ] {
                assert!(calendar.contains(&format!("**{}**", key.text(lang))), "{path} {key:?}");
            }
            let entities = section(if lang == Language::En { "Extract OCR entities" } else { "提取 OCR 实体" });
            let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), Msg::HistoryEntities.text(lang));
            assert!(entities.contains(&menu), "{path}");
            for key in
                [Msg::HistoryEntitiesTitle, Msg::HistoryEntitiesCopy, Msg::HistoryEntitiesNotes, Msg::HistoryCancel]
            {
                assert!(entities.contains(&format!("**{}**", key.text(lang))), "{path} {key:?}");
            }
            for sample in ["2024-02-29", "2024年2月29日", "$12.50", "CNY 100", "30元", "history.json"] {
                assert!(entities.contains(&format!("`{sample}`")), "{path} {sample}");
            }
            let limit = history::ocr_entities::MAX_ENTITIES.to_string();
            for text in [entities, Msg::HistoryEntitiesLarge.text(lang)] {
                assert!(text.contains(&limit) && text.contains("4 MiB"));
            }
        }
    }

    fn open(app: &Rc<App>, s: &Rc<State>, button: isize, flags: &[bool]) {
        ocr_entities::INPUT.replace((button, flags.to_vec()));
        click_maintenance(app, s, Msg::HistoryEntities);
        finish_maintenance(app);
    }

    #[test]
    fn localized_menu_preview_exclusion_copy_and_notes_match_the_guides() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s) = tag_window(0, false);
            let path = app.index_path.with_file_name("sample.png");
            fs::write(&path, b"synthetic").unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.details.note = "Original".into();
            row.ocr_text = Some("https://example.test demo@example.test 2024-02-29 $12.50 $12.50".into());
            maintenance_rows(&app, vec![row]);
            app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
            app.relabel_history();
            let original = fs::read(&app.index_path).unwrap();
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryEntities).to_owned()));
            click_maintenance(&app, &s, Msg::HistoryEntities);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryEntitiesNone)]);
            s.select_all(true);
            open(&app, &s, 1, &[]);
            let preview = ocr_entities::PREVIEW.take();
            assert_eq!(preview[0], trf(Msg::HistoryEntitiesSummary, &[&1, &4]));
            assert_eq!(preview.len(), 5);
            let source = trf(Msg::HistoryEntitiesRow, &[&1, &"sample.png"]);
            for (line, (key, value)) in preview[1..].iter().zip([
                (Msg::HistoryEntitiesLink, "https://example.test"),
                (Msg::HistoryEntitiesEmail, "demo@example.test"),
                (Msg::HistoryEntitiesDate, "2024-02-29"),
                (Msg::HistoryEntitiesAmount, "$12.50"),
            ]) {
                assert_eq!(line, &format!("{source} · {} · {value}", tr(key)));
            }
            open(&app, &s, 3, &[false; 4]);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryEntitiesExcluded)]);
            assert!(WRITES.take().is_empty());
            open(&app, &s, 2, &[false, true, false, true]);
            finish_maintenance(&app);
            assert_eq!(WRITES.take(), ["demo@example.test\n$12.50"]);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryEntitiesCopied));
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            for key in [Msg::HistoryEntitiesSaved, Msg::HistoryEntitiesUnchanged] {
                open(&app, &s, 3, &[false, false, true, false]);
                finish_maintenance(&app);
                if key == Msg::HistoryEntitiesSaved {
                    assert_eq!(app.notices.take()[0].0, tr(key));
                } else {
                    assert_eq!(app.warnings.take(), [tr(key)]);
                }
                let saved = HistoryIndex::load(&app.index_path).unwrap();
                assert_eq!(saved.items[0].details.note, "Original\n2024-02-29");
            }
            fs::remove_file(path).unwrap();
            finish_tag_test(&app);
        }
    }
}
