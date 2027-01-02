// The menu, manager loop, review model, writer queue and index are production
// code. Only the native controls and thumbnail decoder use synthetic input.
pub mod tag_rules {
    include!("tag_rules_ui.rs");

    mod dialog {
        use super::*;
        use std::collections::VecDeque;

        pub(super) struct Page {
            pub start: usize,
            pub toggle: Vec<usize>,
            pub answer: Choice,
        }

        thread_local! {
            pub(super) static MENU: RefCell<VecDeque<Command>> = RefCell::default();
            pub(super) static EDITS: RefCell<VecDeque<Edit>> = RefCell::default();
            pub(super) static ERRORS: RefCell<Vec<Msg>> = RefCell::default();
            pub(super) static PAGES: RefCell<VecDeque<Page>> = RefCell::default();
            pub(super) static PREVIEWS: RefCell<Vec<([String;3], bool)>> = RefCell::default();
            pub(super) static SUMMARY: RefCell<Option<(String, Vec<String>)>> = RefCell::default();
            pub(super) static CONFIRM: Cell<bool> = const { Cell::new(true) };
        }

        pub(super) fn choose(_: (), rules: &Rules, _: usize) -> Command {
            assert!(rules.entries().len() <= MAX_RULES);
            for row in rules.entries() {
                assert!(description(row).ends_with(&row.tag));
            }
            MENU.with(|m| m.borrow_mut().pop_front().unwrap())
        }

        pub(super) fn edit(_: (), draft: &Rule, _: bool, error: Option<Msg>) -> Edit {
            if let Some(error) = error {
                assert!(draft.tag.len() > MAX_TAG || draft.ocr.len() > MAX_TEXT);
                ERRORS.with(|e| e.borrow_mut().push(error));
            }
            EDITS.with(|e| e.borrow_mut().pop_front().unwrap())
        }

        pub(super) fn delete(_: (), _: &Rule) -> bool {
            true
        }

        pub fn review(_: (), plan: &mut Plan, start: usize, images: &[Option<Vec<u8>>]) -> Choice {
            let page = PAGES.with(|p| p.borrow_mut().pop_front().unwrap());
            assert_eq!(page.start, start);
            assert!(!images.is_empty() && images.len() <= Plan::PAGE);
            for (i, image) in images.iter().enumerate() {
                let row = &plan.rows()[start + i];
                assert_eq!(image.is_some(), row.state() != RowState::Unavailable);
                PREVIEWS.with(|p| p.borrow_mut().push((lines(start + i, row), row.included())));
            }
            for i in page.toggle {
                assert!((start..start + images.len()).contains(&i));
                plan.set_included(i, !plan.rows()[i].included());
            }
            page.answer
        }

        pub fn confirm(_: (), batch: &Batch) -> bool {
            SUMMARY.with(|s| s.replace(Some(summary(batch))));
            CONFIRM.get()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::dialog::*;
        use super::*;
        use history::tag_rules::RULES_FILE;
        use std::fs;

        fn fixture(n: usize) -> (Rc<App>, Rc<State>, PathBuf) {
            let (app, state) = tag_window(0, false);
            let dir = app.index_path.parent().unwrap().to_owned();
            let mut items: Vec<_> = (0..n)
                .map(|i| {
                    let mut row = package_item(&dir, &format!("shot-{i}.png"), (n - i) as u64);
                    row.source = history::CaptureSource::from_window("Fixture".into(), "Inbox".into())
                        .and_then(|source| source.for_image(&row.path));
                    row.ocr_text = Some("Synthetic INVOICE".into());
                    row
                })
                .collect();
            if n >= 4 {
                items[1].favorite = true;
                items[2].tags.insert("manual".into());
            }
            {
                let h = app.history.borrow();
                let mut shared = h.index.lock().unwrap();
                let index = shared.index.as_mut().unwrap();
                index.items = items.clone();
                index.save(&app.index_path).unwrap();
                shared.revision = 2;
            }
            app.history_loaded((items, 2));
            state.configure_organize();
            (app, state, dir)
        }

        fn rule(tag: &str) -> Rule {
            Rule { ocr: "invoice".into(), title: "inbox".into(), tag: tag.into(), ..Rule::default() }
        }

        fn click(app: &Rc<App>, state: &Rc<State>, key: Msg) {
            choose_organize(state, key);
            app.dispatch_maintenance(state.list_export.take().unwrap());
        }

        fn respond(page: usize, toggle: &[usize], answer: Choice) {
            PAGES
                .with(|p| p.borrow_mut().push_back(Page { start: page * Plan::PAGE, toggle: toggle.to_vec(), answer }));
        }

        fn tick(app: &Rc<App>) {
            finish_work();
            deliver(app, 0);
        }

        #[test]
        #[ignore = "fresh process with default language"]
        fn default_english_entry() {
            use lumora_core::i18n::LanguagePref;
            let pref = LanguagePref::default();
            assert_eq!(pref, LanguagePref::English);
            for system in ["zh-Hant", "zh-Hans"] {
                assert_eq!(pref.resolve(&[system]), Language::En);
            }
            assert_eq!(language(), Language::En);
            let (app, state, dir) = fixture(4);
            let labels = state.organize_menu.items.borrow().clone();
            assert_eq!(labels[0], "Organize…");
            assert!(labels.iter().any(|s| s == "Auto-Tag Rules…"));
            assert!(labels.iter().any(|s| s == "Undo Last Auto-Tag Batch…"));
            let before = app.history.borrow().snapshot.clone();
            state.update_query("shot-0");
            MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Edit(1), Command::Preview]));
            EDITS.with(|e| e.borrow_mut().extend([Edit::Save(rule("Bills")), Edit::Save(rule("Inbox"))]));
            respond(0, &[1, 2, 3], Choice::Confirm);
            click(&app, &state, Msg::TagRulesMenu);
            assert_eq!(Rules::load(&dir.join(RULES_FILE)).unwrap().entries().len(), 2);
            tick(&app);
            let rows = PREVIEWS.take();
            assert_eq!(rows.len(), 4);
            assert_eq!(rows[0].0[2], "New tags · “Bills” · “Inbox”");
            assert_eq!(rows[1].0[1], "Favorite · always skipped");
            assert_eq!(rows[2].0[1], "Existing tags · check to opt in");
            assert_eq!(rows.iter().map(|r| r.1).collect::<Vec<_>>(), [true, false, false, true]);
            assert_eq!(SUMMARY.take().unwrap().1.len(), 2);
            assert_eq!(&HistoryIndex::load(&app.index_path).unwrap().items, before.as_ref());
            tick(&app);
            let after = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(after.items[0].tags.len(), 2);
            assert_eq!(after.items[1], before[1]);
            assert_eq!(after.items[2].tags.len(), 3);
            assert!(after.items[2].tags.contains("manual"));
            assert_eq!(after.items[3], before[3]);
            assert_eq!(app.history.borrow().snapshot.as_ref(), &after.items);
            click(&app, &state, Msg::TagRulesUndo);
            assert!(SUMMARY.take().unwrap().0.contains("2 screenshots"));
            tick(&app);
            assert_eq!(&HistoryIndex::load(&app.index_path).unwrap().items, before.as_ref());
            assert_eq!(app.history.borrow().snapshot, before);
            assert_eq!(
                app.notices.take().iter().map(|n| n.0).collect::<Vec<_>>(),
                [tr(Msg::TagRulesDone), tr(Msg::TagRulesUndone)]
            );
            click(&app, &state, Msg::TagRulesUndo);
            assert_eq!(app.warnings.take(), [tr(Msg::TagRulesUndoNone)]);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn editor_validates_reopens_updates_deletes_and_keeps_invalid_files() {
            for lang in Language::ALL {
                set_language(lang);
                let (app, state, dir) = fixture(0);
                let path = dir.join(RULES_FILE);
                MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Close]));
                EDITS.with(|e| {
                    e.borrow_mut().extend([Edit::Save(rule(&"x".repeat(MAX_TAG + 1))), Edit::Save(rule("saved"))])
                });
                click(&app, &state, Msg::TagRulesMenu);
                assert_eq!(ERRORS.take(), [Msg::TagRulesInvalid]);
                assert_eq!(Rules::load(&path).unwrap().entries()[0].tag, "saved");
                MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Edit(0), Command::Preview]));
                EDITS.with(|e| e.borrow_mut().extend([Edit::Save(rule("updated")), Edit::Cancel]));
                click(&app, &state, Msg::TagRulesMenu);
                tick(&app);
                assert_eq!(app.warnings.take(), [tr(Msg::TagRulesEmpty)]);
                assert_eq!(Rules::load(&path).unwrap().entries()[0].tag, "updated");
                MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Close]));
                EDITS.with(|e| e.borrow_mut().push_back(Edit::Delete));
                click(&app, &state, Msg::TagRulesMenu);
                assert!(Rules::load(&path).unwrap().entries().is_empty());
                fs::write(&path, b"incomplete").unwrap();
                click(&app, &state, Msg::TagRulesMenu);
                assert_eq!(app.warnings.take(), [tr(Msg::TagRulesFileError)]);
                assert_eq!(fs::read(&path).unwrap(), b"incomplete");
                assert!(!app.history.borrow().reviewing_auto_tags);
                fs::remove_dir_all(dir).unwrap();
            }
        }

        #[test]
        fn page_back_skip_and_cancel_preserve_last_successful_undo() {
            let (app, state, dir) = fixture(Plan::PAGE + 1);
            MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Preview]));
            EDITS.with(|e| e.borrow_mut().push_back(Edit::Save(rule("Bills"))));
            respond(0, &[0], Choice::Next);
            respond(1, &[8], Choice::Previous);
            respond(0, &[], Choice::Next);
            respond(1, &[], Choice::Confirm);
            click(&app, &state, Msg::TagRulesMenu);
            for _ in 0..4 {
                tick(&app);
            }
            let rows = PREVIEWS.take();
            assert!(!rows[9].1 && !rows[17].1);
            assert_eq!(SUMMARY.take().unwrap().1.len(), 5);
            tick(&app);
            let saved = fs::read(&app.index_path).unwrap();
            for (choice, skip, expect_warning) in
                [(Choice::Cancel, false, false), (Choice::Confirm, true, true), (Choice::Confirm, false, false)]
            {
                CONFIRM.set(false);
                SUMMARY.take();
                MENU.with(|m| m.borrow_mut().push_back(Command::Preview));
                respond(0, if skip { &[0] } else { &[] }, Choice::Next);
                respond(1, if skip { &[8] } else { &[] }, choice);
                click(&app, &state, Msg::TagRulesMenu);
                tick(&app);
                tick(&app);
                if expect_warning {
                    assert_eq!(app.warnings.take(), [tr(Msg::TagRulesSkipped)]);
                    assert!(SUMMARY.take().is_none());
                } else {
                    assert!(app.warnings.take().is_empty());
                }
                assert_eq!(fs::read(&app.index_path).unwrap(), saved);
                let h = app.history.borrow();
                assert!(h.last_auto_tags.is_some() && !h.reviewing_auto_tags && h.pending_preferences == 0);
            }
            assert_eq!(SUMMARY.take().unwrap().1.len(), 2);
            CONFIRM.set(true);
            click(&app, &state, Msg::TagRulesUndo);
            tick(&app);
            assert!(app.history.borrow().last_auto_tags.is_none());
            assert_eq!(app.history.borrow().snapshot[2].tags.len(), 1);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn index_removed_after_preview_is_not_recreated() {
            let (app, state, dir) = fixture(2);
            let before = app.history.borrow().snapshot.clone();
            MENU.with(|m| m.borrow_mut().extend([Command::Edit(0), Command::Preview]));
            EDITS.with(|e| e.borrow_mut().push_back(Edit::Save(rule("saved"))));
            respond(0, &[], Choice::Confirm);
            click(&app, &state, Msg::TagRulesMenu);
            tick(&app);
            fs::rename(&app.index_path, dir.join("moved.json")).unwrap();
            tick(&app);
            assert!(!app.index_path.exists());
            assert_eq!(app.history.borrow().snapshot, before);
            assert!(app.history.borrow().last_auto_tags.is_none());
            assert_eq!(app.warnings.take(), [tr(Msg::TagRulesConflict)]);
            fs::remove_dir_all(dir).unwrap();
        }

        #[test]
        fn stale_window_and_conflicting_undo_do_not_overwrite_edits() {
            let (app, state, dir) = fixture(2);
            let original = fs::read(&app.index_path).unwrap();
            MENU.with(|m| {
                m.borrow_mut().extend([Command::Edit(0), Command::Preview, Command::Preview, Command::Preview])
            });
            EDITS.with(|e| e.borrow_mut().push_back(Edit::Save(rule("saved"))));
            for close_after_preview in [false, true] {
                click(&app, &state, Msg::TagRulesMenu);
                click(&app, &state, Msg::TagRulesUndo);
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchPending)]);
                if close_after_preview {
                    respond(0, &[], Choice::Confirm);
                    tick(&app);
                }
                app.history.borrow().generation.fetch_add(1, Ordering::SeqCst);
                tick(&app);
                assert_eq!(fs::read(&app.index_path).unwrap(), original);
                let h = app.history.borrow();
                assert!(!h.reviewing_auto_tags && h.last_auto_tags.is_none() && h.pending_preferences == 0);
            }
            respond(0, &[], Choice::Confirm);
            click(&app, &state, Msg::TagRulesMenu);
            tick(&app);
            tick(&app);
            let mut changed = HistoryIndex::load(&app.index_path).unwrap();
            changed.items[1].tags.insert("later".into());
            changed.save(&app.index_path).unwrap();
            click(&app, &state, Msg::TagRulesUndo);
            tick(&app);
            assert_eq!(app.warnings.take(), [tr(Msg::TagRulesConflict)]);
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), changed);
            assert!(app.history.borrow().last_auto_tags.is_some());
            fs::remove_dir_all(dir).unwrap();
        }
    }
}
