// The harness extracts the actual menu, dispatch, local calendar and panel text.
use history::LibraryStatistics;
thread_local! {
    static STATS_PANEL: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
}
pub mod mock_statistics {
    use super::*;
    pub fn show(_: (), stats: &LibraryStatistics) {
        STATS_PANEL.with(|panel| panel.replace(Some(content(stats))));
    }
}

#[test]
fn history_statistics_unfiltered_local_months_archive_and_read_only() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let mut items = rows(&[31 * 86400 + 8 * 3600, 31 * 86400 + 6 * 3600, 1, 0]);
        items[0].archived = true;
        items[0].ocr_text = Some("字".into());
        items[1].favorite = true;
        items[1].ocr_text = Some("　\n".into());
        items[2].kind = ItemKind::Recording;
        items[3].kind = ItemKind::Document;
        for row in &mut items {
            row.tags.insert("{1} 計畫".into());
        }
        {
            let h = app.history.borrow();
            let mut live = h.index.lock().unwrap();
            live.revision = 2;
            let index = live.index.as_mut().unwrap();
            index.items = items.clone();
            index.save(&app.index_path).unwrap();
        }
        let before = std::fs::read(&app.index_path).unwrap();
        app.history_loaded((items.clone(), 2));
        s.update_query("no-match");
        assert!(s.search.borrow().is_empty());
        for archive in [false, true] {
            if archive {
                choose_organize(&s, Msg::HistoryArchiveView);
                s.select_all(true);
            }
            let checked = s.search.borrow().selected().clone();
            choose_organize(&s, Msg::HistoryStatistics);
            dispatch_export(&app, &s);
            let (summary, lines) = STATS_PANEL.with(|p| p.take()).unwrap();
            assert!(summary.contains(&trf(Msg::HistoryStatsTotals, &[&4, &1, &1])));
            assert!(summary.contains(&trf(Msg::HistoryStatsScreenshots, &[&2])));
            assert!(summary.contains(&trf(Msg::HistoryStatsCoverage, &[&"50.0", &1, &2])));
            assert_eq!(lines[1], "4  ·  {1} 計畫");
            assert_eq!(&lines[4..], ["1970-02  ·  1", "1970-01  ·  1"]);
            assert_eq!(s.search.borrow().in_archive(), archive);
            assert_eq!(s.search.borrow().selected(), &checked);
            assert_eq!(*app.history.borrow().snapshot, items);
            assert_eq!(app.history.borrow().index.lock().unwrap().revision, 2);
            assert_eq!(std::fs::read(&app.index_path).unwrap(), before);
        }
        finish_tag_test(&app);
    }
}

#[test]
fn history_statistics_empty_untagged_busy_and_duplicate_paths() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let click = || {
            choose_organize(&s, Msg::HistoryStatistics);
            dispatch_export(&app, &s);
            STATS_PANEL.with(|p| p.take())
        };
        assert_eq!(click(), Some((tr(Msg::HistoryStatsEmpty).into(), vec![])));
        let mut single = rows(&[1]);
        single[0].kind = ItemKind::Recording;
        app.history_loaded((single, 2));
        let (summary, lines) = click().unwrap();
        assert!(summary.contains(tr(Msg::HistoryStatsNoScreenshots)));
        assert!(lines.iter().any(|s| s == tr(Msg::HistoryStatsNoTags)));
        app.history.borrow_mut().pending_preferences += 1;
        assert!(click().is_none());
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryArchiveBusy)]);
        app.history.borrow_mut().pending_preferences -= 1;
        app.history_loaded((rows(&[2, 2]), 3));
        assert!(click().is_none());
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryStatsConflict)]);
        assert!(!app.index_path.exists());
        finish_tag_test(&app);
    }
}
