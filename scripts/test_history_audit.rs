// Run the production report, queue, preference writes and undo against an
// isolated history index. Only native button and field input is substituted.
pub mod audit {
    include!("audit_ui.rs");

    mod dialog {
        use super::*;
        use std::collections::VecDeque;

        thread_local! {
            pub(super) static PAGES: RefCell<VecDeque<(Kind, Vec<usize>, Navigate)>> = RefCell::default();
            pub(super) static STEPS: RefCell<VecDeque<Decision>> = RefCell::default();
            pub(super) static REPORTS: RefCell<Vec<String>> = RefCell::default();
            pub(super) static PROMPTS: RefCell<Vec<String>> = RefCell::default();
            pub(super) static UNDO: Cell<bool> = const { Cell::new(true) };
        }

        pub(super) fn show(_: (), page: &Page<'_>, checks: &mut [bool], report: &Report) -> Navigate {
            let (kind, toggle, navigation) = PAGES.with(|p| p.borrow_mut().pop_front().expect("unexpected report"));
            assert_eq!(page.active, kind);
            assert!(page.title.contains(tr(Msg::AuditTitle)));
            assert_eq!(checks.len(), page.rows.len());
            for (k, title) in Kind::ALL.into_iter().zip(&page.groups) {
                assert!(title.contains(group_name(k)));
                assert!(title.ends_with(&report.count(k).to_string()));
            }
            REPORTS.with(|r| r.borrow_mut().push(page.summary.clone()));
            for (i, row) in page.rows.iter().enumerate() {
                assert_eq!(row.kind(), kind);
                assert!(lines(row)[0].contains(&row.item().file_name()));
                if toggle.contains(&i) {
                    assert!(row.action().selectable());
                    checks[i] = !checks[i];
                }
            }
            navigation
        }

        pub(super) fn step(_: (), title: &str, detail: &str, tag: Option<&str>) -> Decision {
            assert_eq!(tag.is_some(), title.contains(tr(Msg::HistoryAddTag)));
            PROMPTS.with(|p| p.borrow_mut().push(format!("{title}\n{detail}")));
            STEPS.with(|s| s.borrow_mut().pop_front().expect("unexpected action"))
        }

        pub(super) fn undo(_: (), summary: &str) -> bool {
            assert!(summary.contains(tr(Msg::AuditUndoConfirm)) && summary.contains(".png"));
            UNDO.get()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::dialog::*;
        use super::*;
        use std::fs;

        fn fixture(items: impl FnOnce(&Path) -> Vec<HistoryItem>) -> (Rc<App>, Rc<State>) {
            let (app, state) = tag_window(0, false);
            let rows = items(app.index_path.parent().unwrap());
            maintenance_rows(&app, rows);
            app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
            app.relabel_history();
            assert!(state.organize_menu.enabled.get());
            for key in [Msg::AuditMenu, Msg::AuditUndo] {
                assert!(state.organize_menu.items.borrow().iter().any(|t| t == tr(key)));
            }
            REPORTS.take();
            PROMPTS.take();
            (app, state)
        }

        fn finish(app: &App) {
            assert!(!app.history.borrow().reviewing_audit);
            assert_eq!(app.history.borrow().pending_preferences, 0);
            assert!(PAGES.take().is_empty() && STEPS.take().is_empty());
            assert!(WORK.take().is_empty() && MAIN.take().is_empty());
            for entry in fs::read_dir(app.index_path.parent().unwrap()).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|e| e == "png") {
                    fs::remove_file(path).unwrap();
                }
            }
            finish_tag_test(app);
        }

        #[cfg(long_png_tests)]
        fn round_trip() {
            use Kind::*;
            use Navigate::{Group, Review};
            let (app, state) = fixture(|dir| {
                let missing = package_item(dir, "missing.png", 4);
                fs::remove_file(&missing.path).unwrap();
                let copy = package_item(dir, "copy.png", 3);
                let mut keeper = package_item(dir, "keeper.png", 2);
                keeper.favorite = true;
                keeper.tags.insert("kept".into());
                let path = dir.join("big.png");
                let mut encoder = png::Encoder::new(fs::File::create(&path).unwrap(), 1, 1);
                encoder.set_color(png::ColorType::Rgb);
                let mut writer = encoder.write_header().unwrap();
                writer
                    .write_chunk(png::chunk::ChunkType(*b"vpAg"), &vec![0; history::audit::LARGE_BYTES as usize])
                    .unwrap();
                writer.write_image_data(&[1, 2, 3]).unwrap();
                writer.finish().unwrap();
                let mut big = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
                big.created_at = 1;
                big.tags.insert("large".into());
                vec![missing, copy, keeper, big]
            });
            state.update_query("no-such-file");
            let original = fs::read(&app.index_path).unwrap();
            let before = HistoryIndex::load(&app.index_path).unwrap();
            let large = fs::read(&before.items[3].path).unwrap();
            PAGES.replace(
                [
                    (Broken, vec![0], Group(Duplicate)),
                    (Duplicate, vec![0], Group(Large)),
                    (Large, vec![0], Group(Untagged)),
                    (Untagged, vec![0], Review),
                ]
                .into(),
            );
            STEPS.replace(["", "  ", "Reviewed", "", ""].map(|t| Decision::Apply(t.into())).into());
            click_maintenance(&app, &state, Msg::AuditMenu);
            finish_maintenance(&app);
            let reports = REPORTS.take();
            assert_eq!(reports.len(), 4);
            assert!(reports.iter().all(|r| r.contains(&trf(Msg::AuditTotals, &[&4, &4]))
                && r.contains(&trf(Msg::AuditGroups, &[&1, &1]))
                && r.contains("10 MiB")));
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            for n in 1..=4 {
                assert_eq!(app.history.borrow().pending_preferences, 1);
                finish_maintenance(&app);
                let saved = HistoryIndex::load(&app.index_path).unwrap();
                assert_eq!(saved.items.len(), 3);
                assert_eq!(saved.items[0].tags.contains("Reviewed"), n >= 2);
                assert_eq!(saved.items[0].archived, n >= 3);
                assert_eq!(saved.items[1], before.items[2]);
                assert_eq!(saved.items[2].archived, n == 4);
                assert_eq!(app.history.borrow().audit_undo.len(), n);
            }
            let prompts = PROMPTS.take();
            assert!(prompts[2].contains(tr(Msg::InboxTagHelp)));
            assert!(prompts[3].contains("keeper.png"));
            assert_eq!(app.notices.take(), [(tr(Msg::AuditDone), trf(Msg::AuditProgress, &[&0, &4, &0]))]);
            UNDO.set(false);
            click_maintenance(&app, &state, Msg::AuditUndo);
            assert_eq!(app.history.borrow().audit_undo.len(), 4);
            UNDO.set(true);
            for n in (0..4).rev() {
                click_maintenance(&app, &state, Msg::AuditUndo);
                finish_maintenance(&app);
                assert_eq!(app.history.borrow().audit_undo.len(), n);
                assert_eq!(app.notices.take()[0].0, tr(Msg::AuditUndone));
            }
            click_maintenance(&app, &state, Msg::AuditUndo);
            assert_eq!(app.warnings.take(), [tr(Msg::AuditUndoNone)]);
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            assert_eq!(fs::read(&before.items[1].path).unwrap(), PACKAGE_PNG);
            assert_eq!(fs::read(&before.items[2].path).unwrap(), PACKAGE_PNG);
            assert_eq!(fs::read(&before.items[3].path).unwrap(), large);
            assert!(!before.items[0].path.exists());
            finish(&app);
        }

        #[cfg(long_png_tests)]
        #[test]
        #[ignore = "fresh process with default language"]
        fn default_english_entry() {
            assert_eq!(language(), Language::En);
            assert_eq!(tr(Msg::HistoryOrganize), "Organize…");
            assert_eq!(tr(Msg::AuditMenu), "Screenshot Library Audit…");
            assert_eq!(tr(Msg::AuditUndo), "Undo Last Audit Action…");
            round_trip();
        }

        #[cfg(long_png_tests)]
        #[test]
        fn localized_four_groups_queue_and_undo() {
            for lang in Language::ALL {
                set_language(lang);
                round_trip();
            }
        }

        #[test]
        fn empty_png_is_report_only_and_valid_neighbor_can_still_be_tagged() {
            let (app, state) = fixture(|dir| {
                let path = dir.join("empty.png");
                fs::write(&path, []).unwrap();
                let mut empty = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
                empty.created_at = 2;
                vec![empty, package_item(dir, "valid.png", 1)]
            });
            let before = HistoryIndex::load(&app.index_path).unwrap();
            PAGES.replace(
                [(Kind::Broken, vec![], Navigate::Group(Kind::Untagged)), (Kind::Untagged, vec![0], Navigate::Review)]
                    .into(),
            );
            STEPS.replace([Decision::Apply("verified".into())].into());
            click_maintenance(&app, &state, Msg::AuditMenu);
            finish_maintenance(&app);
            let prompts = PROMPTS.take();
            assert_eq!(prompts.len(), 1);
            assert!(prompts[0].contains("valid.png"));
            finish_maintenance(&app);
            let after = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(after.items[0], before.items[0]);
            assert!(after.items[1].tags.contains("verified"));
            assert_eq!(fs::metadata(&before.items[0].path).unwrap().len(), 0);
            assert_eq!(fs::read(&before.items[1].path).unwrap(), PACKAGE_PNG);
            assert_eq!(app.history.borrow().audit_undo.len(), 1);
            click_maintenance(&app, &state, Msg::AuditUndo);
            finish_maintenance(&app);
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), before);
            finish(&app);
        }

        #[test]
        fn empty_png_never_queues_a_tag_or_document_repair() {
            let (app, _) = fixture(|dir| {
                let path = dir.join("empty.png");
                fs::write(&path, []).unwrap();
                let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
                row.document = Some(path.with_extension("lumora"));
                vec![row]
            });
            let index = HistoryIndex::load(&app.index_path).unwrap();
            let mut report = Report::scan(&index.items);
            for i in 0..report.rows().len() {
                report.set_queued(i, true);
            }
            let actions: Vec<_> = report.rows().iter().map(|r| (r.kind(), r.action(), r.queued())).collect();
            assert_eq!(actions, [(Kind::Broken, Action::Unavailable, false)]);
            assert_eq!(report.queue().remaining(), 0);
            finish(&app);
        }

        #[test]
        fn close_empty_report_leaves_the_index_untouched() {
            let (app, state) = fixture(|_| vec![]);
            let before = fs::read(&app.index_path).unwrap();
            PAGES.replace([(Kind::Broken, vec![], Navigate::Close)].into());
            click_maintenance(&app, &state, Msg::AuditMenu);
            finish_maintenance(&app);
            assert!(REPORTS.take()[0].contains(tr(Msg::AuditEmpty)));
            assert!(app.history.borrow().audit_undo.is_empty());
            assert_eq!(fs::read(&app.index_path).unwrap(), before);
            finish(&app);
        }

        #[test]
        fn both_history_tools_match_all_three_guides_and_qa() {
            let guide = fs::read_to_string("docs/history-keyboard.md").unwrap();
            let qa = fs::read_to_string("docs/inbox-metadata-qa.md").unwrap();
            let architecture = fs::read_to_string("ARCHITECTURE.md").unwrap();
            for (lang, heading, file) in [
                (Language::En, "English", "README.md"),
                (Language::ZhHans, "简体中文", "README.zh-CN.md"),
                (Language::ZhHant, "繁體中文", "README.zh-TW.md"),
            ] {
                let readme = fs::read_to_string(file).unwrap();
                let section = format!("## {heading}\n");
                let guide = guide.split_once(&section).unwrap().1.split("\n## ").next().unwrap();
                let qa = qa.split_once(&section).unwrap().1.split("\n## ").next().unwrap();
                for key in [Msg::MetadataMenu, Msg::AuditMenu] {
                    assert!(architecture.contains(key.text(lang)));
                }
                for (name, doc) in [(file, readme.as_str()), ("guide", guide), ("QA", qa)] {
                    for key in [Msg::MetadataMenu, Msg::AuditMenu, Msg::AuditUndo] {
                        let menu = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), key.text(lang));
                        assert!(doc.contains(&menu), "{heading} {name} missing {menu}");
                    }
                    for key in [
                        Msg::MetadataStrip,
                        Msg::MetadataKeep,
                        Msg::MetadataUnknown,
                        Msg::AuditReview,
                        Msg::AuditRun,
                        Msg::InboxSkip,
                        Msg::AuditStop,
                        Msg::AuditRestore,
                        Msg::AuditBroken,
                        Msg::AuditDuplicate,
                        Msg::AuditUntagged,
                        Msg::AuditLarge,
                    ] {
                        let expected = format!("**{}**", key.text(lang));
                        assert!(doc.contains(&expected), "{heading} {name} missing {expected}");
                    }
                    assert!(doc.contains(&format!("{LARGE_MIB} MiB")));
                }
            }
        }

        #[test]
        fn page_changes_preserve_choices_and_stop_keeps_the_completed_step() {
            use Kind::Untagged;
            let (app, state) = fixture(|dir| (0..8).map(|n| package_item(dir, &format!("{n}.png"), 8 - n)).collect());
            PAGES.replace(
                [
                    (Untagged, vec![], Navigate::Review),
                    (Untagged, vec![0], Navigate::Next),
                    (Untagged, vec![0, 1], Navigate::Previous),
                    (Untagged, vec![], Navigate::Review),
                ]
                .into(),
            );
            STEPS.replace([Decision::Skip, Decision::Apply("Keep".into()), Decision::Stop].into());
            click_maintenance(&app, &state, Msg::AuditMenu);
            finish_maintenance(&app);
            finish_maintenance(&app);
            assert!(REPORTS.take()[1].contains(tr(Msg::AuditNone)));
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert!(saved.items[0].tags.is_empty() && saved.items[7].tags.is_empty());
            assert!(saved.items[6].tags.contains("Keep"));
            assert_eq!(app.warnings.take(), [tr(Msg::AuditStopped)]);
            assert_eq!(app.history.borrow().audit_undo.len(), 1);
            finish(&app);
        }

        #[test]
        fn stale_window_and_external_write_preserve_index_and_undo() {
            let (app, state) = fixture(|dir| vec![package_item(dir, "single.png", 1)]);
            let original = fs::read(&app.index_path).unwrap();
            for stale in [true, false] {
                PAGES.replace([(Kind::Untagged, vec![0], Navigate::Review)].into());
                STEPS.replace([Decision::Apply("new".into())].into());
                click_maintenance(&app, &state, Msg::AuditMenu);
                click_maintenance(&app, &state, Msg::AuditMenu);
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryBatchPending)]);
                finish_maintenance(&app);
                if stale {
                    app.history.borrow().generation.fetch_add(1, Ordering::SeqCst);
                }
                finish_maintenance(&app);
                if stale {
                    assert_eq!(fs::read(&app.index_path).unwrap(), original);
                    assert!(app.history.borrow().audit_undo.is_empty());
                }
            }
            let saved = fs::read(&app.index_path).unwrap();
            click_maintenance(&app, &state, Msg::AuditUndo);
            fs::write(&app.index_path, &original).unwrap();
            finish_maintenance(&app);
            assert_eq!(app.warnings.take(), [tr(Msg::AuditConflict)]);
            assert_eq!(app.history.borrow().audit_undo.len(), 1);
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            fs::write(&app.index_path, saved).unwrap();
            click_maintenance(&app, &state, Msg::AuditUndo);
            finish_maintenance(&app);
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            finish(&app);
        }
    }
}
