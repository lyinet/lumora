// Keep the actual preview, confirmation, queue and index commit. Only the
// two input fields and the AppKit alert boundary use synthetic responses.
pub mod ocr_replace {
    include!("ocr_replace_dialog.rs");
    thread_local! {
        pub static INPUT: RefCell<Option<(String, String)>> = RefCell::new(None);
    }
    fn edit(_: ()) -> Option<(String, String)> {
        INPUT.take()
    }
}

mod history_ocr_replace {
    use super::*;
    use std::fs;

    fn library(count: usize) -> (Rc<App>, Rc<State>) {
        let (app, s) = tag_window(0, false);
        let root = app.index_path.parent().unwrap();
        let mut data = Vec::new();
        for i in 0..count {
            let path = root.join(format!("scan-{i:03}.png"));
            fs::write(&path, b"synthetic image").unwrap();
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.created_at = MIDNIGHT - i as u64;
            row.ocr_text = match i {
                0 => Some("旧章\n旧章 invoice".into()),
                1 => Some("different".into()),
                2 => None,
                _ => Some("旧章".into()),
            };
            data.push(row);
        }
        maintenance_rows(&app, data);
        app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().save(&app.index_path).unwrap();
        (app, s)
    }

    fn cleanup(app: &App) {
        for row in &*app.history.borrow().snapshot {
            fs::remove_file(&row.path).unwrap();
        }
        assert!(WORK.with(|w| w.borrow().is_empty()));
        assert!(MAIN.with(|m| m.borrow().is_empty()));
        finish_tag_test(app);
    }

    fn replace(app: &Rc<App>, s: &Rc<State>, find: &str, text: &str) {
        ocr_replace::INPUT.replace(Some((find.into(), text.into())));
        click_maintenance(app, s, Msg::HistoryOcrReplace);
    }

    #[test]
    fn menu_shows_each_before_after_and_commits_only_after_confirmation_then_undo() {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s) = library(5);
            app.relabel_history();
            assert!(s.organize_menu.items.borrow().contains(&tr(Msg::HistoryOcrReplace).to_owned()));
            s.select_all(true);
            s.toggle_selection(4, false);
            let original = fs::read(&app.index_path).unwrap();
            let revision = app.history.borrow().snapshot_revision;
            responses(&[1, 2]);
            replace(&app, &s, "旧章", "新章");
            let preview = ALERTS.with(|alerts| alerts.take().pop().unwrap());
            assert_eq!(preview[0], tr(Msg::HistoryOcrReplaceReview));
            assert_eq!(preview[1], trf(Msg::HistoryOcrReplaceSummary, &[&4, &2, &3]));
            let rows = &app.history.borrow().snapshot.clone();
            for (i, hits) in [2, 0, 0, 1].into_iter().enumerate() {
                assert!(preview.contains(&trf(Msg::HistoryOcrReplaceRow, &[&(i + 1), &rows[i].path.display(), &hits])));
            }
            for line in ["旧章\n旧章 invoice", "新章\n新章 invoice", "旧章", "新章",
                tr(Msg::HistoryOcrReplaceSkipped), tr(Msg::HistoryOcrReplaceUnchanged)] {
                assert!(preview.iter().any(|v| v == line));
            }
            assert_eq!(preview.last().unwrap(), tr(Msg::HistoryOcrReplaceApply));
            assert!(WORK.with(|w| w.borrow().is_empty()));
            assert!(app.history.borrow().last_ocr_replace.is_none());
            replace(&app, &s, "旧章", "新章");
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            s.select_all(false);
            finish_maintenance(&app);
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items[0].ocr_text.as_deref(), Some("新章\n新章 invoice"));
            assert_eq!(saved.items[3].ocr_text.as_deref(), Some("新章"));
            for i in [1, 2, 4] {
                assert_eq!(saved.items[i], rows[i]);
            }
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            assert_eq!(app.history.borrow().snapshot_revision, revision + 1);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryOcrReplaceDone));
            responses(&[1, 2]);
            click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
            let undo_preview = ALERTS.with(|alerts| alerts.take().pop().unwrap());
            assert_eq!(undo_preview[1], trf(Msg::HistoryOcrReplaceUndoReview, &[&2]));
            assert!(undo_preview.windows(4).any(|w| w == [tr(Msg::HistoryOcrReplaceBefore),
                "新章\n新章 invoice", tr(Msg::HistoryOcrReplaceAfter), "旧章\n旧章 invoice"]));
            assert!(app.history.borrow().last_ocr_replace.is_some());
            click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
            finish_maintenance(&app);
            assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryOcrReplaceUndone));
            assert!(app.history.borrow().last_ocr_replace.is_none());
            assert_eq!(fs::read(&app.index_path).unwrap(), original);
            assert_eq!(app.history.borrow().snapshot_revision, revision + 2);
            cleanup(&app);
        }
    }

    #[test]
    fn empty_invalid_cancel_no_match_and_busy_do_not_queue_writes() {
        let (app, s) = library(3);
        let bytes = fs::read(&app.index_path).unwrap();
        click_maintenance(&app, &s, Msg::HistoryOcrReplace);
        click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
        s.select_all(true);
        click_maintenance(&app, &s, Msg::HistoryOcrReplace); // cancel input
        replace(&app, &s, "", "new");
        replace(&app, &s, "same", "same");
        responses(&[2]);
        replace(&app, &s, "not present", "new");
        let preview = ALERTS.with(|alerts| alerts.take().pop().unwrap());
        assert_eq!(preview[1], tr(Msg::HistoryOcrReplaceNoMatches));
        assert!(!preview.contains(&tr(Msg::HistoryOcrReplaceApply).into()));
        app.history.borrow_mut().refresh_running = true;
        click_maintenance(&app, &s, Msg::HistoryOcrReplace);
        app.history.borrow_mut().refresh_running = false;
        assert_eq!(app.warnings.take(), [Msg::HistoryOcrReplaceNone, Msg::HistoryOcrReplaceUndoNone,
            Msg::HistoryOcrReplaceInvalid, Msg::HistoryOcrReplaceInvalid, Msg::HistoryOcrReplaceBusy].map(tr));
        assert_eq!(fs::read(&app.index_path).unwrap(), bytes);
        cleanup(&app);
    }

    #[test]
    fn queued_conflict_and_failed_undo_preserve_disk_and_undo_for_retry() {
        let (app, s) = library(4);
        let original = fs::read(&app.index_path).unwrap();
        s.select_all(true);
        responses(&[2, 2, 2, 2]);
        replace(&app, &s, "旧章", "新章");
        let mut external = HistoryIndex::load(&app.index_path).unwrap();
        external.items[3].ocr_text = Some("other edit".into());
        external.save(&app.index_path).unwrap();
        let modified = fs::read(&app.index_path).unwrap();
        finish_maintenance(&app);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryOcrReplaceConflict)]);
        assert_eq!(fs::read(&app.index_path).unwrap(), modified);
        assert!(app.history.borrow().last_ocr_replace.is_none());
        fs::write(&app.index_path, &original).unwrap();
        replace(&app, &s, "旧章", "新章");
        finish_maintenance(&app);
        let committed = fs::read(&app.index_path).unwrap();
        let revision = app.history.borrow().snapshot_revision;
        click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
        fs::write(&app.index_path, &modified).unwrap();
        finish_maintenance(&app);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryOcrReplaceConflict)]);
        assert_eq!(fs::read(&app.index_path).unwrap(), modified);
        assert!(app.history.borrow().last_ocr_replace.is_some());
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        fs::write(&app.index_path, &committed).unwrap();
        click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
        finish_maintenance(&app);
        assert_eq!(fs::read(&app.index_path).unwrap(), original);
        cleanup(&app);
    }

    #[test]
    fn all_pages_and_active_album_follow_deletion_and_undo_even_with_zero_visible_rows() {
        use history::albums::{AlbumDraft, SmartAlbums};
        let (app, s) = library(PAGE + 6);
        let mut book = SmartAlbums::default();
        book.put(None, AlbumDraft { name: "Test".into(), keywords: "旧章".into(), ..Default::default() }).unwrap();
        s.search.borrow_mut().set_albums(book, Some(0));
        let (now, day) = local_clock();
        s.sync_filters(now, day, None);
        assert_eq!(s.search.borrow().album_counts(), [PAGE + 4]);
        s.select_all(true);
        responses(&[2, 2]);
        replace(&app, &s, "旧章", "");
        let preview = ALERTS.with(|alerts| alerts.take().pop().unwrap());
        assert!(preview.iter().any(|v| v.contains("scan-125.png")));
        assert!(preview.iter().any(|v| v == tr(Msg::HistoryOcrReplaceBlank)));
        finish_maintenance(&app);
        assert_eq!(s.search.borrow().album_counts(), [0]);
        assert!(s.search.borrow().selected().is_empty());
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryAlbumNoMatches));
        assert_eq!(app.history.borrow().snapshot[PAGE + 5].ocr_text.as_deref(), Some(""));
        click_maintenance(&app, &s, Msg::HistoryOcrReplaceUndo);
        finish_maintenance(&app);
        assert_eq!(s.search.borrow().album_counts(), [PAGE + 4]);
        assert_eq!(s.search.borrow().len(), PAGE + 4);
        cleanup(&app);
    }

    #[test]
    fn closed_window_cancels_waiting_batch_and_suppresses_feedback() {
        let (app, s) = library(4);
        let bytes = fs::read(&app.index_path).unwrap();
        s.select_all(true);
        responses(&[2]);
        replace(&app, &s, "旧章", "new");
        app.history.borrow_mut().close_window();
        finish_maintenance(&app);
        assert!(app.warnings.take().is_empty() && app.notices.take().is_empty());
        assert_eq!(fs::read(&app.index_path).unwrap(), bytes);
        cleanup(&app);
    }

    #[test]
    fn both_readmes_include_the_localized_preview_apply_and_undo_actions() {
        for (lang, path, heading) in [
            (Language::En, "README.md", "### Find and replace checked OCR text"),
            (Language::ZhHans, "README.zh-CN.md", "### 批量查找替换勾选项 OCR 文字"),
        ] {
            let doc = fs::read_to_string(path).unwrap();
            let (_, section) = doc.split_once(heading).expect("checked OCR documentation");
            let (section, _) = section.split_once("\n### ").unwrap();
            for command in [Msg::HistoryOcrReplace, Msg::HistoryOcrReplaceUndo] {
                let route = format!("**{} → {}**", Msg::HistoryOrganize.text(lang), command.text(lang));
                assert!(section.contains(&route), "{route} missing in {path}");
            }
            for key in [
                Msg::OcrRulesFind,
                Msg::OcrRulesReplace,
                Msg::HistoryOcrReplaceReview,
                Msg::HistoryOcrReplaceBefore,
                Msg::HistoryOcrReplaceAfter,
                Msg::HistoryOcrReplaceApply,
            ] {
                assert!(section.contains(&format!("**{}**", key.text(lang))), "{key:?} missing in {path}");
            }
            for literal in ["0CR", "history.json", "256", "20,000", "4 MiB"] {
                assert!(section.contains(literal), "{literal} missing in {path}");
            }
        }
    }
}
