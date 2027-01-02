// Keep selection, detection, review dispatch, formatting and clipboard
// guards in production code. Only the native controls and Vision are fakes.
pub mod ocr_table {
    include!("ocr_table_dialog.rs");
    thread_local! {
        pub static BOXES: RefCell<Option<Vec<lumora_core::ocr::TextBox>>> = RefCell::new(None);
        pub static INPUT: RefCell<Option<(isize, Vec<(usize, String)>)>> = RefCell::new(None);
        pub static PREVIEW: RefCell<Option<(String, String)>> = RefCell::new(None);
    }

    fn edit(_: (), summary: &str, table: &Table) -> Option<(isize, Vec<String>)> {
        PREVIEW.replace(Some((summary.into(), table.render(Format::Tsv))));
        let (format, changes) = INPUT.take()?;
        let mut fields: Vec<_> = table.rows().iter().flatten().cloned().collect();
        for (i, value) in changes {
            fields[i] = value;
        }
        Some((format, fields))
    }
}

mod history_table {
    use super::*;
    use lumora_core::{ocr::TextBox, Rect};
    use std::fs;

    fn fixture(text: &str) -> (Rc<App>, Rc<State>, PathBuf) {
        let (app, s) = tag_window(0, false);
        let path = app.index_path.with_file_name("table.png");
        fs::write(&path, b"synthetic").unwrap();
        let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        item.ocr_text = Some(text.into());
        maintenance_rows(&app, vec![item]);
        app.relabel_history();
        s.select_all(true);
        (app, s, path)
    }

    fn open(app: &Rc<App>, s: &Rc<State>) {
        ocr_table::PREVIEW.take();
        click_maintenance(app, s, Msg::HistoryTable);
        finish_maintenance(app);
    }

    fn close(app: &App, path: &Path) {
        fs::remove_file(path).unwrap();
        finish_tag_test(app);
    }

    #[test]
    fn localized_menu_grid_corrections_and_three_formats_leave_index_intact() {
        for lang in Language::ALL {
            set_language(lang);
            let text = "Name      Qty    Cost\nOolong           42";
            let (app, s, path) = fixture(text);
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryTable).to_owned()));
            let before = app.history.borrow().index.lock().unwrap().index.clone();
            open(&app, &s);
            let (summary, cells) = ocr_table::PREVIEW.take().unwrap();
            assert_eq!(summary, trf(Msg::HistoryTableSummary, &[&"table.png", &2, &3]));
            assert_eq!(cells, "Name\tQty\tCost\nOolong\t\t42");
            assert!(WRITES.take().is_empty());
            for (format, output) in [
                (0, "Name\tQty\tCost\nTea|茶\t2\t42"),
                (1, "| Name | Qty | Cost |\n| --- | --- | --- |\n| Tea\\|茶 | 2 | 42 |"),
                (2, "Name,Qty,Cost\r\nTea|茶,2,42"),
            ] {
                ocr_table::INPUT.replace(Some((format, vec![(3, "Tea|茶".into()), (4, "2".into())])));
                open(&app, &s);
                finish_maintenance(&app);
                assert_eq!(WRITES.take(), [output]);
                assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryTableCopied));
                assert!(app.warnings.take().is_empty());
                assert_eq!(app.history.borrow().index.lock().unwrap().index, before);
                assert!(!app.index_path.exists());
            }
            close(&app, &path);
        }
    }

    #[test]
    fn sparse_vision_grid_can_be_filled_and_exported_after_review() {
        let boxes = vec![
            TextBox::new("3", Rect::new(120., 40., 10., 10.)),
            TextBox::new("Tea", Rect::new(0., 20., 20., 10.)),
            TextBox::new("Qty", Rect::new(60., 20., 20., 10.)),
            TextBox::new("2", Rect::new(60., 40., 10., 10.)),
            TextBox::new("Name", Rect::new(0., 0., 22., 10.)),
            TextBox::new("Cost", Rect::new(120., 0., 24., 10.)),
        ];
        let (app, s, path) = fixture(&lumora_core::ocr::assemble(&boxes));
        ocr_table::BOXES.replace(Some(boxes));
        ocr_table::INPUT.replace(Some((2, vec![(1, "Count".into()), (6, "Tea,iced".into())])));
        open(&app, &s);
        assert_eq!(ocr_table::PREVIEW.take().unwrap().1, "Name\t\tCost\nTea\tQty\t\n\t2\t3");
        assert!(WRITES.take().is_empty());
        finish_maintenance(&app);
        assert_eq!(WRITES.take(), ["Name,Count,Cost\r\nTea,Qty,\r\n\"Tea,iced\",2,3"]);
        assert_eq!(fs::read(&path).unwrap(), b"synthetic");
        close(&app, &path);
    }

    #[test]
    fn selection_and_empty_states_do_not_touch_the_clipboard() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s) = tag_window(2, false);
            for all in [false, true] {
                s.select_all(all);
                click_maintenance(&app, &s, Msg::HistoryTable);
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryTableSelect)]);
            }
            finish_tag_test(&app);
            for text in ["", "ordinary text\non two lines"] {
                let (app, s, path) = fixture(text);
                ocr_table::BOXES.replace(Some(Vec::new()));
                open(&app, &s);
                assert!(ocr_table::PREVIEW.take().is_none());
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryTableEmpty)]);
                assert!(WRITES.take().is_empty());
                close(&app, &path);
            }
        }
    }

    #[test]
    fn vision_can_restore_spacing_but_cannot_reverse_a_saved_correction() {
        let boxes = vec![
            TextBox::new("2", Rect::new(100., 16., 12., 10.)),
            TextBox::new("Tea", Rect::new(0., 16., 24., 10.)),
            TextBox::new("Name", Rect::new(0., 0., 32., 10.)),
            TextBox::new("Qty", Rect::new(100., 0., 24., 10.)),
        ];
        let text = lumora_core::ocr::assemble(&boxes);
        assert_eq!(text, "Name Qty\nTea 2");
        let (app, s, path) = fixture(&text);
        ocr_table::BOXES.replace(Some(boxes.clone()));
        open(&app, &s);
        assert_eq!(ocr_table::PREVIEW.take().unwrap().1, "Name\tQty\nTea\t2");
        close(&app, &path);
        let (app, s, path) = fixture("Name Qty\nTea 3");
        ocr_table::BOXES.replace(Some(boxes));
        open(&app, &s);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryTableEmpty)]);
        assert!(ocr_table::PREVIEW.take().is_none());
        close(&app, &path);
    }

    #[test]
    fn replacement_newer_copy_index_edit_and_close_cancel_pending_writes() {
        for case in 0..4 {
            let (app, s, path) = fixture("A\tB\nC\tD");
            ocr_table::INPUT.replace(Some((0, Vec::new())));
            open(&app, &s);
            assert!(ocr_table::PREVIEW.take().is_some());
            match case {
                0 => fs::write(&path, b"changed length").unwrap(),
                1 => WRITES.with(|w| w.borrow_mut().push("newer".into())),
                2 => {
                    finish_work();
                    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items[0].ocr_text = None;
                }
                _ => {
                    app.history.borrow_mut().close_window();
                }
            }
            if case == 2 {
                deliver(&app, 0);
            } else {
                finish_maintenance(&app);
            }
            if case == 1 {
                assert_eq!(WRITES.take(), ["newer"]);
            } else {
                assert!(WRITES.take().is_empty());
            }
            if case == 0 || case == 2 {
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryTextChanged)]);
            }
            assert!(app.notices.take().is_empty());
            close(&app, &path);
        }
    }

    #[test]
    fn busy_index_and_failed_clipboard_write_do_not_report_success() {
        let (app, s, path) = fixture("A\tB\n1\t2");
        let shared = app.history.borrow().index.clone();
        let guard = shared.lock().unwrap();
        open(&app, &s);
        drop(guard);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryOcrReplaceBusy)]);
        assert!(ocr_table::PREVIEW.take().is_none());

        ocr_table::INPUT.replace(Some((1, Vec::new())));
        open(&app, &s);
        FAIL_WRITE.set(true);
        finish_maintenance(&app);
        FAIL_WRITE.set(false);
        assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
        assert!(app.notices.take().is_empty());
        assert!(WRITES.take().is_empty());
        close(&app, &path);
    }

    #[test]
    fn guides_use_the_actual_menu_and_format_labels() {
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
            let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), Msg::HistoryTable.text(lang));
            for (path, page) in pages {
                let table = page.split_once(&menu).unwrap_or_else(|| panic!("{path} {menu}")).1;
                let table = table.split("\n### ").next().unwrap().split("\n\n**").next().unwrap();
                for key in [
                    Msg::HistoryTableTitle,
                    Msg::HistoryTableFormat,
                    Msg::HistoryTableTsv,
                    Msg::HistoryTableMarkdown,
                    Msg::HistoryTableCsv,
                    Msg::HistoryTableCopy,
                ] {
                    assert!(table.contains(&format!("**{}**", key.text(lang))), "{path} {lang:?} {key:?}");
                }
                assert!(table.contains("`Tea,,4.50`"), "{path} {lang:?}");
            }
        }
    }
}
