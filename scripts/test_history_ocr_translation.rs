// Exercise the production menu, dispatch, panel state, local glossary
// storage, source guards and pasteboard delivery. Only AppKit is scripted.
pub mod ocr_translation {
    include!("ocr_translation_dialog.rs");

    mod dialog {
        use super::*;
        use std::collections::VecDeque;

        pub(super) struct View {
            pub title: String,
            pub summary: String,
            pub first: usize,
            pub lines: Vec<(String, String)>,
        }

        thread_local! {
            pub(super) static ACTIONS: RefCell<VecDeque<Action>> = RefCell::new(VecDeque::new());
            pub(super) static VIEWS: RefCell<Vec<View>> = RefCell::new(Vec::new());
            pub(super) static DRAFTS: RefCell<VecDeque<Option<&'static str>>> = RefCell::new(VecDeque::new());
            pub(super) static EDITS: RefCell<Vec<(String, String, Msg)>> = RefCell::new(Vec::new());
            pub(super) static CONFLICT: RefCell<Option<PathBuf>> = RefCell::new(None);
        }

        pub(super) fn show(_: (), p: &Panel, title: &str, summary: &str) -> Action {
            let lines = p.translation.rows()[p.first..p.end()]
                .iter()
                .map(|row| (row.original.clone(), row.translated.clone()))
                .collect();
            VIEWS.with_borrow_mut(|v| {
                v.push(View { title: title.into(), summary: summary.into(), first: p.first, lines })
            });
            ACTIONS.with_borrow_mut(|queue| queue.pop_front().expect("unscripted comparison"))
        }

        pub(super) fn edit(_: (), draft: &str, details: &str, button: Msg) -> Option<String> {
            EDITS.with_borrow_mut(|edits| edits.push((draft.into(), details.into(), button)));
            if let Some(file) = CONFLICT.take() {
                std::fs::write(file, "Save = 外部修改").unwrap();
            }
            DRAFTS.with_borrow_mut(|queue| queue.pop_front().expect("unscripted glossary edit")).map(String::from)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::dialog::*;
        use super::*;
        use std::fs;

        fn fixture(text: &str) -> (Rc<App>, Rc<State>, PathBuf) {
            let (mut app, state) = tag_window(0, false);
            let settings = app.index_path.with_file_name("virtual-settings.json");
            Rc::get_mut(&mut app).unwrap().settings_path = Some(settings);
            let path = app.index_path.with_file_name("synthetic.png");
            fs::write(&path, b"generated image placeholder").unwrap();
            let mut item = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            item.ocr_text = Some(text.into());
            maintenance_rows(&app, vec![item]);
            app.relabel_history();
            state.select_all(true);
            (app, state, path)
        }

        fn open(app: &Rc<App>, state: &Rc<State>, actions: &[Action]) {
            ACTIONS.replace(actions.iter().copied().collect());
            click_maintenance(app, state, Msg::HistoryTranslate);
            finish_maintenance(app);
        }

        fn close(app: &App, path: &Path) {
            assert!(!app.index_path.exists());
            assert!(!app.settings_path.as_ref().unwrap().exists());
            assert!(ACTIONS.take().is_empty());
            assert!(DRAFTS.take().is_empty());
            VIEWS.take();
            EDITS.take();
            let glossary = path.with_file_name(FILE_NAME);
            if glossary.exists() {
                fs::remove_file(glossary).unwrap();
            }
            fs::remove_file(path).unwrap();
            finish_tag_test(app);
        }

        #[test]
        fn localized_menu_switches_from_original_and_copies_rows_then_all_pages() {
            use Action::*;
            for lang in Language::ALL {
                set_language(lang);
                let source = format!("Save\r\n\r\n你好世界\r{}", "📷\n".repeat(PAGE_ROWS - 3)) + "Save\n42";
                let (app, s, path) = fixture(&source);
                assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryTranslate).to_owned()));
                let before = app.history.borrow().index.lock().unwrap().index.clone();
                open(&app, &s, &[Switch, Line(2), Switch, Next, Line(PAGE_ROWS), Previous, All]);
                assert!(WRITES.take().is_empty());
                finish_maintenance(&app);
                finish_maintenance(&app);
                finish_maintenance(&app);
                let save = if lang == Language::ZhHant { "儲存" } else { "保存" };
                let full = format!("{save}\n\n你好世界\n{}{save}\n42", "📷\n".repeat(PAGE_ROWS - 3));
                assert_eq!(WRITES.take(), ["hello world", save, &full]);
                let views = VIEWS.take();
                assert_eq!(views.len(), 7);
                assert!(views.iter().all(|v| v.summary.contains(tr(Msg::HistoryTranslateOffline))));
                assert!(views[0].title.contains(tr(Msg::HistoryTranslateChinese)));
                assert!(views[1].title.contains(tr(Msg::HistoryTranslateEnglish)));
                assert_eq!(views[0].lines[1], (String::new(), String::new()));
                assert_eq!(views[1].lines[0], ("Save".into(), "Save".into()));
                assert_eq!(views[1].lines[2], ("你好世界".into(), "hello world".into()));
                assert!(views[2].summary.contains(&trf(Msg::HistoryTranslateCopiedRow, &[&3])));
                assert_eq!(views[4].first, PAGE_ROWS);
                assert_eq!(views[5].first, PAGE_ROWS);
                assert_eq!(views[5].lines, [("Save".into(), save.into()), ("42".into(), "42".into())]);
                assert_eq!(views[6].first, 0);
                assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryTranslateCopied));
                assert!(app.warnings.take().is_empty());
                assert_eq!(app.history.borrow().index.lock().unwrap().index, before);
                close(&app, &path);
            }
        }

        #[test]
        fn invalid_glossary_retries_then_persists_overrides_and_clears() {
            for lang in Language::ALL {
                set_language(lang);
                let (app, s, path) = fixture("Save changes\n存盘");
                let terms = path.with_file_name(FILE_NAME);
                DRAFTS.replace([Some("Save"), Some("save=存盘\nSAVE=另存"), Some("Save = 存盘")].into());
                open(&app, &s, &[Action::Glossary, Action::All]);
                finish_maintenance(&app);
                let edits = EDITS.take();
                assert_eq!(edits[0].2, Msg::Save);
                assert_eq!(edits[1].0, "Save");
                assert!(edits[1].1.contains(&trf(Msg::HistoryTranslateInvalid, &[&1, &MAX_TERM_CHARS])));
                assert!(edits[2].1.contains(&trf(Msg::HistoryTranslateDuplicate, &[&2])));
                assert_eq!(fs::read_to_string(&terms).unwrap(), "Save = 存盘");
                let result = if lang == Language::ZhHant { "存盘變更\n存盘" } else { "存盘更改\n存盘" };
                assert_eq!(WRITES.take(), [result]);
                open(&app, &s, &[Action::Switch, Action::All]);
                finish_maintenance(&app);
                assert_eq!(WRITES.take(), ["Save changes\nSave"]);
                DRAFTS.replace([None, Some("")].into());
                open(&app, &s, &[Action::Glossary, Action::Glossary, Action::All]);
                finish_maintenance(&app);
                assert_eq!(EDITS.take()[1].0, "Save = 存盘");
                assert_eq!(fs::read_to_string(&terms).unwrap(), "");
                let original = if lang == Language::ZhHant { "儲存變更\n存盘" } else { "保存更改\n存盘" };
                assert_eq!(WRITES.take(), [original]);
                close(&app, &path);
            }
        }

        #[test]
        fn unicode_url_survives_both_directions_and_clipboard_scopes() {
            use Action::*;
            let link = "https://example.invalid/截图/Save?next=保存#文件";
            for lang in Language::ALL {
                set_language(lang);
                let chinese = format!("打开 {link}，保存");
                let english = format!("Open {link}，Save");
                let (app, s, path) = fixture(&format!("{chinese}\n{english}"));
                open(&app, &s, &[Line(0), Switch, Line(1), All]);
                for _ in 0..3 {
                    finish_maintenance(&app);
                }
                let to_en = format!("open {link}，save");
                let to_zh = if lang == Language::ZhHant { format!("開啟 {link}，儲存") } else { chinese.clone() };
                assert_eq!(WRITES.take(), [to_en, to_zh.clone(), format!("{chinese}\n{to_zh}")]);
                let views = VIEWS.take();
                assert_eq!(views[0].lines[0].0, chinese);
                assert_eq!(views[2].lines[1], (english, to_zh));
                close(&app, &path);
            }
        }

        #[test]
        fn dotted_terms_override_only_complete_identifiers() {
            set_language(Language::En);
            let (app, s, path) =
                fixture("Node.js!\nNode.js.org\nfile name.txt\nOpen file.png\nfile\nhttps://example.invalid/file");
            DRAFTS.replace([Some("Node.js = 节点平台\nfile = 档案")].into());
            open(&app, &s, &[Action::Glossary, Action::All]);
            finish_maintenance(&app);
            assert_eq!(
                WRITES.take(),
                ["节点平台!\nNode.js.org\n档案 name.txt\n打开 file.png\n档案\nhttps://example.invalid/file"]
            );
            close(&app, &path);
        }

        #[test]
        fn unavailable_and_concurrently_changed_glossaries_are_never_replaced() {
            let (app, s, path) = fixture("Save");
            let terms = path.with_file_name(FILE_NAME);
            CONFLICT.replace(Some(terms.clone()));
            DRAFTS.replace([Some("Save = 存盘"), None].into());
            open(&app, &s, &[Action::Glossary, Action::Close]);
            assert!(EDITS.take()[1].1.contains(tr(Msg::HistoryTranslateChanged)));
            assert_eq!(fs::read_to_string(&terms).unwrap(), "Save = 外部修改");
            fs::write(&terms, [0xff, 0xfe]).unwrap();
            DRAFTS.replace([Some("Save = 仅本次")].into());
            open(&app, &s, &[Action::Glossary, Action::All]);
            finish_maintenance(&app);
            assert_eq!(WRITES.take(), ["仅本次"]);
            assert_eq!(EDITS.take()[0].2, Msg::HistoryTranslateApply);
            assert!(VIEWS.take().last().unwrap().summary.contains(tr(Msg::HistoryTranslateTemporary)));
            assert_eq!(fs::read(&terms).unwrap(), [0xff, 0xfe]);
            close(&app, &path);
        }

        #[test]
        fn empty_multiple_cancel_and_index_limit_do_not_silently_copy() {
            for lang in Language::ALL {
                set_language(lang);
                let (app, s) = tag_window(2, false);
                for all in [false, true] {
                    s.select_all(all);
                    click_maintenance(&app, &s, Msg::HistoryTranslate);
                    assert_eq!(app.warnings.take(), [tr(Msg::HistoryTranslateSelect)]);
                }
                finish_tag_test(&app);
                let (app, s, path) = fixture(" \t\n");
                open(&app, &s, &[]);
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryTranslateEmpty)]);
                assert!(VIEWS.take().is_empty());
                close(&app, &path);
                let (app, s, path) = fixture(&"A".repeat(OCR_TEXT_MAX_CHARS));
                open(&app, &s, &[Action::Close]);
                assert!(VIEWS.take()[0].summary.contains(tr(Msg::HistoryTranslateLimit)));
                assert!(WRITES.take().is_empty());
                close(&app, &path);
            }
        }

        #[test]
        fn stale_file_changed_index_newer_clipboard_close_and_write_failure_block_delivery() {
            for case in 0..5 {
                let (app, s, path) = fixture("Save");
                open(&app, &s, &[Action::Line(0)]);
                match case {
                    0 => fs::write(&path, b"new file").unwrap(),
                    1 => app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items[0].ocr_text = None,
                    2 => assert!(lumora_capture::clipboard::copy_text("newer")),
                    3 => {
                        app.history.borrow_mut().close_window();
                    }
                    _ => FAIL_WRITE.set(true),
                }
                finish_maintenance(&app);
                FAIL_WRITE.set(false);
                if case == 2 {
                    assert_eq!(WRITES.take(), ["newer"]);
                } else {
                    assert!(WRITES.take().is_empty());
                }
                assert!(app.notices.take().is_empty());
                assert_eq!(VIEWS.take().len(), 1);
                match case {
                    0 | 1 => assert_eq!(app.warnings.take(), [tr(Msg::HistoryTextChanged)]),
                    4 => assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]),
                    _ => assert!(app.warnings.take().is_empty()),
                }
                close(&app, &path);
            }
        }
    }
}
