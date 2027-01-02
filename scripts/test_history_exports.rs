// Included by test_history_overview.sh with the production UI and app callbacks.
fn export_window(range: HistoryTimeRange, times: &[u64]) -> (Rc<App>, Rc<State>) {
    let app = Rc::new(App::default());
    let state = window(range, times);
    app.history.borrow_mut().window = Some(HistoryWindow { state: state.clone() });
    (app, state)
}

fn export_destination(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(name);
    assert!(!path.exists());
    SAVE_TO.with(|p| p.replace(Some(path.clone())));
    path
}

fn dispatch_export(app: &App, s: &State) {
    app.dispatch_checked_export(s.list_export.take().unwrap());
}

// Synthetic 1×1 RGB PNG with a single yellow pixel.
const PACKAGE_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0, 144, 119, 83,
    222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 120, 184, 71, 6, 0, 4, 59, 1, 186, 13, 73, 63, 37, 0, 0, 0, 0, 73,
    69, 78, 68, 174, 66, 96, 130,
];

fn package_item(parent: &Path, name: &str, created_at: u64) -> HistoryItem {
    let path = parent.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, PACKAGE_PNG).unwrap();
    let meta = FileMeta::of(&path).unwrap();
    let mut row = HistoryItem::new(path, ItemKind::Screenshot, meta);
    row.created_at = created_at;
    row
}

#[test]
fn checked_package_after_duplicate_cleanup_ignores_late_scans_and_registrations() {
    use history::duplicates::{find, Plan};
    use std::fs;
    let parent = export_destination("package-after-cleanup");
    let mut kept = package_item(&parent, "kept.png", 3);
    kept.details.title = "selected keeper".into();
    kept.ocr_text = Some("verified keeper text".into());
    let gone = package_item(&parent, "gone.png", 2);
    let mut partial = package_item(&parent, "partial.png", 1);
    let doc = parent.join("partial.lumora");
    fs::write(&doc, b"synthetic document").unwrap();
    partial.document = Some(doc.clone());
    partial.details.note = "retained document".into();
    let mut index = HistoryIndex::default();
    index.items = vec![kept.clone(), gone.clone(), partial.clone()];
    let scan_started_before_cleanup = index.items.clone();
    let mut plan = Plan::default();
    let group = find(&index.items).pop().unwrap();
    let newest = group.newest_index();
    plan.keep(group, newest);
    let report = plan.apply(&mut index, |p| p != doc && fs::rename(p, p.with_extension("synthetic-trash")).is_ok());
    assert_eq!((report.moved, report.failures.len()), (1, 1));
    assert_eq!(index.items.len(), 2);
    // The scanner and registration tasks read files outside the index lock.
    // An older task may reach the lock after the confirmed move.
    let mut registered = index.clone();
    let accepted = registered.upsert_if_current(partial.clone());
    index.refresh(scan_started_before_cleanup, FileMeta::of);
    assert_eq!((index.items.len(), accepted), (2, false));
    assert_eq!(registered.items, index.items);
    assert!(index.get(&gone.path).is_none() && index.get(&partial.path).is_none());
    assert_eq!(index.get(&doc).unwrap().details.note, "retained document");
    let file = parent.join("synthetic-index.json");
    index.save(&file).unwrap();
    let reloaded = HistoryIndex::load(&file).unwrap();
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(reloaded.items), 0, 0);
    s.select_all(true);
    choose_organize(&s, Msg::HistoryExportPackage);
    dispatch_export(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert!(app.warnings.borrow().is_empty());
    let folder = parent.join("Lumora");
    assert_eq!(fs::read(folder.join("kept.png")).unwrap(), PACKAGE_PNG);
    assert_eq!(fs::read_to_string(folder.join("kept.txt")).unwrap(), "verified keeper text");
    let manifest = fs::read_to_string(folder.join("manifest.json")).unwrap();
    assert!(manifest.contains("selected keeper") && !manifest.contains("retained document"));
    assert_eq!(fs::read_dir(folder).unwrap().count(), 3);
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn checked_package_window_freezes_cross_page_order_and_exports_the_displayed_details() {
    use std::fs;
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = export_window(HistoryTimeRange::All, &[]);
        let parent = export_destination("package");
        let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
        data[0] = package_item(&parent, "first/图.png", PAGE as u64);
        data[0].details.title = "newer".into();
        data[0].details.note = "note before dialog".into();
        data[0].ocr_text = Some("收藏\n全文".into());
        data[PAGE] = package_item(&parent, "second/图.png", 0);
        data[1].kind = ItemKind::Recording;
        data[1].path = parent.join("skip.mp4");
        fs::create_dir(parent.join("Lumora")).unwrap();
        let w = HistoryWindow { state: s.clone() };
        w.set_snapshot(Rc::new(data), 0, 0);
        choose_sort(&s, HistorySort::OldestFirst);
        for index in [0, PAGE - 1, PAGE] {
            s.toggle_selection(index, true);
        }
        assert_eq!(s.limit.get(), PAGE);
        choose_organize(&s, Msg::HistoryExportPackage);
        assert_eq!(s.search.borrow().selected().len(), 3);
        s.update_query("no longer matches");
        w.set_snapshot(Rc::new(vec![]), 0, 0);
        dispatch_export(&app, &s);
        assert_eq!(
            SAVE_PANELS.with(|p| p.take()),
            [(PathBuf::new(), trf(Msg::HistoryPackageChoose, &[&2, &1]), tr(Msg::ExportPrompt).into(),)]
        );
        assert!(s.ocr_export_busy.get());
        let folder = parent.join("Lumora (2)");
        assert!(!folder.exists());
        finish_work();
        assert!(app.notices.borrow().is_empty());
        let manifest = fs::read_to_string(folder.join("manifest.json")).unwrap();
        assert_name_order(&manifest, &["图.png", "图 (2).png", "newer", "note before dialog"]);
        assert!(!manifest.contains("skip.mp4") && !manifest.contains("first/"));
        assert_eq!(fs::read(folder.join("图.png")).unwrap(), PACKAGE_PNG);
        assert_eq!(fs::read(folder.join("图 (2).png")).unwrap(), PACKAGE_PNG);
        assert_eq!(fs::read_to_string(folder.join("图 (2).txt")).unwrap(), "收藏\n全文");
        assert!(fs::read(folder.join("图.txt")).unwrap().is_empty());
        deliver(&app, 0);
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryPackageSaved), trf(Msg::HistoryPackageSummary, &[&"Lumora (2)", &2, &1, &1, &1]))]
        );
        assert!(!s.ocr_export_busy.get());
        assert!(app.warnings.borrow().is_empty());
        assert!(WRITES.with(|w| w.borrow().is_empty()));
        fs::remove_dir_all(parent).unwrap();
    }
}

#[test]
fn checked_package_close_and_reopen_keeps_confirmed_write_and_suppresses_stale_feedback() {
    use std::fs;
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let parent = export_destination("package-reopen");
    let row = package_item(&parent, "selected.png", 2);
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(vec![row]), 0, 0);
    s.select_all(true);
    choose_organize(&s, Msg::HistoryExportPackage);
    dispatch_export(&app, &s);
    app.history.borrow_mut().close_window();
    let next = window(HistoryTimeRange::All, &[1]);
    let reopened = HistoryWindow { state: next.clone() };
    reopened.set_ocr_export_busy(true);
    app.history.borrow_mut().window = Some(reopened);
    finish_work();
    assert!(next.ocr_export_busy.get());
    deliver(&app, 0);
    assert_eq!(fs::read(parent.join("Lumora/selected.png")).unwrap(), PACKAGE_PNG);
    assert!(parent.join("Lumora/manifest.json").is_file());
    assert!(app.history.borrow().pending_ocr_export.is_none());
    assert!(!next.ocr_export_busy.get());
    assert!(app.warnings.borrow().is_empty() && app.notices.borrow().is_empty());
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn checked_package_empty_unsupported_pending_and_cancel_never_enqueue() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = export_window(HistoryTimeRange::All, &[9, 8]);
        s.select_all(false);
        let click = || {
            choose_organize(&s, Msg::HistoryExportPackage);
            dispatch_export(&app, &s);
        };
        click();
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageEmpty)]);
        let mut doc = rows(&[10]).pop().unwrap();
        doc.kind = ItemKind::Document;
        doc.path = "virtual/only.lumora".into();
        let w = HistoryWindow { state: s.clone() };
        w.set_snapshot(Rc::new(vec![doc]), 0, 0);
        s.select_all(true);
        click();
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageNoScreenshots)]);
        w.set_snapshot(Rc::new(rows(&[1])), 0, 0);
        s.select_all(true);
        app.history.borrow_mut().pending_preferences = 1;
        click();
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackagePending)]);
        assert!(SAVE_PANELS.with(|p| p.borrow().is_empty()));
        app.history.borrow_mut().pending_preferences = 0;
        click(); // No destination supplied, simulating Cancel.
        assert_eq!(SAVE_PANELS.with(|p| p.take()).len(), 1);
        assert!(!s.ocr_export_busy.get());
        assert!(app.history.borrow().pending_ocr_export.is_none());
        assert!(WORK.with(|q| q.borrow().is_empty()));
        assert!(app.notices.borrow().is_empty());
    }
}

#[test]
fn checked_package_reentry_missing_source_and_destination_failure_release_the_writer() {
    use std::fs;
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let parent = export_destination("package-fail");
    let row = package_item(&parent, "a.png", 1);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(vec![row.clone()]), 0, 0);
    s.select_all(true);
    let click = || {
        choose_organize(&s, Msg::HistoryExportPackage);
        dispatch_export(&app, &s);
    };
    click();
    click();
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageBusy)]);
    assert_eq!(SAVE_PANELS.with(|p| p.take()).len(), 1);
    assert_eq!(WORK.with(|q| q.borrow().len()), 1);
    fs::remove_file(&row.path).unwrap();
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageSource)]);
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    assert!(!s.ocr_export_busy.get());
    fs::write(&row.path, b"occupied").unwrap();
    SAVE_TO.with(|p| p.replace(Some(row.path.clone())));
    click();
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryPackageDestination)]);
    assert_eq!(fs::read(row.path).unwrap(), b"occupied");
    assert!(app.notices.borrow().is_empty());
    assert!(!s.ocr_export_busy.get());
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn checked_export_csv_matches_copy_bytes_across_pages_and_counts_records_after_save() {
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
    for row in &mut data {
        row.ocr_text = Some(format!(" =keep,\"{}\"\r\n字", row.path.display()));
    }
    data[0].tags.insert("a,b".into());
    data[0].path = "virtual/other/0.png".into();
    data[PAGE].favorite = true;
    data.push(data[PAGE].clone());
    data.extend(rows(&[999]));
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    s.update_query("keep");
    choose_sort(&s, HistorySort::OldestFirst);
    s.select_all(true);
    assert_eq!(s.limit.get(), PAGE);
    let expected = s.search.borrow().selected_ocr_list().csv().unwrap();
    let checked = s.search.borrow().selected().clone();
    let dest = export_destination("合成.csv");
    std::fs::write(&dest, "previous").unwrap();
    set_language(Language::En);
    s.export_selected_csv();
    assert_eq!(*s.search.borrow().selected(), checked);
    s.update_query("absent");
    dispatch_export(&app, &s);
    assert_eq!(
        SAVE_PANELS.with(|p| p.take()),
        [(PathBuf::from("virtual"), tr(Msg::HistorySelectedCsvDefaultName).into(), "csv".into())]
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
    assert!(s.ocr_export_busy.get());
    assert!(!s.selected_csv_export.enabled.get());
    s.export_selected_csv();
    assert!(s.list_export.borrow().is_none());
    finish_work();
    assert!(app.notices.borrow().is_empty());
    let csv = std::fs::read_to_string(&dest).unwrap();
    assert_eq!(csv, expected);
    assert!(csv.starts_with("file_name,created_at_utc,tags,favorite,ocr_text\r\n0.png,"));
    assert_eq!(csv.matches("\r\n0.png,").count(), 2);
    assert!(csv.contains(",true,\"' =keep,\"\"virtual/0.png\"\"\r\n字\""));
    assert!(csv.contains("\"[\"\"a,b\"\"]\""));
    assert!(!csv.contains("999.png"));
    assert_name_order(&csv, &["virtual/0.png", "virtual/1.png", &format!("virtual/{PAGE}.png")]);
    set_language(Language::ZhHant);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedCsvExported), trf(Msg::HistoryCount, &[&(PAGE + 1)]))]);
    assert!(app.warnings.borrow().is_empty());
    assert_eq!(FILE_WRITES.with(Cell::get), 1);
    assert!(WRITES.with(|w| w.borrow().is_empty()));
    assert!(s.selected_csv_export.enabled.get());
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_csv_empty_unchecked_expired_and_no_matches_never_open_or_write() {
    check_empty_exports(
        State::export_selected_csv,
        |s| &s.selected_csv_export,
        Msg::HistoryExportSelectedCsv,
        Msg::HistoryExportSelectedCsvHelp,
        Msg::HistoryExportSelectedCsvNone,
        Msg::HistoryExportSelectedCsvNoMatches,
    );
}

#[test]
fn checked_export_markdown_matches_copy_bytes_and_freezes_language_order_and_count() {
    set_language(Language::ZhHans);
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let mut data = rows(&[30, 20, 10]);
    data[0].ocr_text = Some("first body".into());
    data[0].favorite = true;
    data[0].tags.insert("review".into());
    data[1].kind = ItemKind::Recording;
    data[1].ocr_text = Some("recording text is unavailable".into());
    data[2].ocr_text = Some("last body".into());
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    choose_sort(&s, HistorySort::OldestFirst);
    s.select_all(true);
    let expected = s.search.borrow().selected_ocr_list().markdown(Language::ZhHans).unwrap();
    let checked = s.search.borrow().selected().clone();
    let dest = export_destination("合成.md");
    s.export_selected_markdown();
    assert_eq!(*s.search.borrow().selected(), checked);
    set_language(Language::En);
    s.update_query("absent");
    dispatch_export(&app, &s);
    assert_eq!(
        SAVE_PANELS.with(|p| p.take()),
        [(PathBuf::from("virtual"), tr(Msg::HistorySelectedMarkdownDefaultName).into(), "md".into())]
    );
    assert!(s.ocr_export_busy.get());
    assert!(!s.selected_markdown_export.enabled.get());
    finish_work();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), expected);
    assert!(app.notices.borrow().is_empty());
    set_language(Language::ZhHant);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedMarkdownExported), trf(Msg::HistoryCount, &[&3]))]);
    assert!(app.warnings.borrow().is_empty());
    assert_eq!(FILE_WRITES.with(Cell::get), 1);
    assert!(WRITES.with(|w| w.borrow().is_empty()));
    assert!(s.selected_markdown_export.enabled.get());
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_markdown_empty_unchecked_expired_and_no_matches_never_open_or_write() {
    check_empty_exports(
        State::export_selected_markdown,
        |s| &s.selected_markdown_export,
        Msg::HistoryExportSelectedMarkdown,
        Msg::HistoryExportSelectedMarkdownHelp,
        Msg::HistoryExportSelectedMarkdownNone,
        Msg::HistoryExportSelectedMarkdownNoMatches,
    );
}

#[test]
fn checked_export_tsv_matches_copy_bytes_and_preserves_complete_escaping_and_count() {
    set_language(Language::En);
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let mut data = rows(&[30, 20, 10]);
    data[0].path = "virtual/a\tquote\".png".into();
    data[0].ocr_text = Some("=formula\tline\r\nnext".into());
    data[0].tags.extend(["a\tb".into(), "quote\"".into()]);
    data[1].ocr_text = None;
    data[2].ocr_text = Some("tail".into());
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    choose_sort(&s, HistorySort::OldestFirst);
    s.select_all(true);
    let expected = s.search.borrow().selected_ocr_list().tsv().unwrap();
    let dest = export_destination("合成.tsv");
    s.export_selected_tsv();
    dispatch_export(&app, &s);
    assert_eq!(
        SAVE_PANELS.with(|p| p.take()),
        [(PathBuf::from("virtual"), tr(Msg::HistorySelectedTsvDefaultName).into(), "tsv".into())]
    );
    assert!(!s.selected_tsv_export.enabled.get());
    finish_work();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), expected);
    assert!(expected.starts_with("file_name\tcreated_at_utc\ttags\tfavorite\tocr_text\n"));
    assert!(expected.contains("a\\tquote\\\".png") && expected.contains("=formula\\tline\\r\\nnext"));
    set_language(Language::ZhHant);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedTsvExported), trf(Msg::HistoryCount, &[&3]))]);
    assert!(app.warnings.borrow().is_empty());
    assert_eq!(FILE_WRITES.with(Cell::get), 1);
    assert!(WRITES.with(|w| w.borrow().is_empty()));
    assert!(s.selected_tsv_export.enabled.get());
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_tsv_empty_unchecked_expired_and_no_matches_never_open_or_write() {
    check_empty_exports(
        State::export_selected_tsv,
        |s| &s.selected_tsv_export,
        Msg::HistoryExportSelectedTsv,
        Msg::HistoryExportSelectedTsvHelp,
        Msg::HistoryExportSelectedTsvNone,
        Msg::HistoryExportSelectedTsvNoMatches,
    );
}

#[test]
fn checked_export_markdown_and_tsv_write_failures_never_claim_success() {
    set_language(Language::En);
    let (app, s) = export_window(HistoryTimeRange::All, &[123]);
    for (name, click, control, failed) in [
        (
            "directory.md",
            State::export_selected_markdown as fn(&Rc<State>),
            &s.selected_markdown_export,
            Msg::HistorySelectedMarkdownExportFailed,
        ),
        (
            "directory.tsv",
            State::export_selected_tsv as fn(&Rc<State>),
            &s.selected_tsv_export,
            Msg::HistorySelectedTsvExportFailed,
        ),
    ] {
        let blocked = export_destination(name);
        std::fs::create_dir(&blocked).unwrap();
        click(&s);
        dispatch_export(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert!(blocked.is_dir());
        assert!(app.notices.borrow().is_empty());
        assert_eq!(app.warnings.take(), [tr(failed)]);
        assert!(control.enabled.get());
        assert!(app.history.borrow().pending_ocr_export.is_none());
        std::fs::remove_dir(blocked).unwrap();
    }
}

#[test]
fn checked_export_json_empty_unchecked_expired_and_no_matches_never_open_or_write() {
    check_empty_exports(
        State::export_selected_json,
        |s| &s.selected_json_export,
        Msg::HistoryExportSelectedJson,
        Msg::HistoryExportSelectedJsonHelp,
        Msg::HistoryExportSelectedJsonNone,
        Msg::HistoryExportSelectedJsonNoMatches,
    );
}

fn check_empty_exports(
    click: fn(&Rc<State>),
    button: fn(&State) -> &Control,
    title: Msg,
    help: Msg,
    unchecked: Msg,
    no_matches: Msg,
) {
    let dest = export_destination("unchanged");
    std::fs::write(&dest, "previous").unwrap();
    for lang in Language::ALL {
        set_language(lang);
        for case in ["unchecked", "empty", "no hits", "expired"] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let times: &[u64] = if case == "empty" { &[] } else { &[MIDNIGHT - 1] };
            let (app, s) = export_window(HistoryTimeRange::Today, times);
            s.loading.set(true);
            s.update_selection_controls(&s.search.borrow());
            let control = button(&s);
            assert!(!control.enabled.get());
            click(&s);
            assert!(s.list_export.borrow().is_none());
            HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(rows(times)), 0, 0);
            assert!(control.enabled.get());
            assert_eq!(*control.title.borrow(), tr(title));
            if case == "expired" {
                assert!(s.search.borrow().all_selected());
                assert_eq!(*control.help.borrow(), tr(help));
            }
            match case {
                "unchecked" => s.select_all(false),
                "no hits" => s.update_query("no such item"),
                "expired" => NOW.with(|now| now.set(MIDNIGHT)),
                _ => (),
            }
            click(&s);
            dispatch_export(&app, &s);
            let reason = if case == "unchecked" { unchecked } else { no_matches };
            assert!(control.enabled.get());
            assert!(!s.overview_bar.hidden.get());
            assert_eq!(*control.help.borrow(), tr(reason));
            assert_eq!(*control.tip.borrow(), tr(reason));
            assert_eq!(app.warnings.take(), [tr(reason)]);
            assert!(app.notices.borrow().is_empty());
            assert!(app.history.borrow().pending_ocr_export.is_none());
            assert!(SAVE_PANELS.with(|p| p.borrow().is_empty()));
            assert!(WORK.with(|w| w.borrow().is_empty()));
            assert!(MAIN.with(|m| m.borrow().is_empty()));
            assert_eq!(FILE_WRITES.with(Cell::get), 0);
            assert!(WRITES.with(|w| w.borrow().is_empty()));
        }
    }
    assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_csv_cancel_failure_and_retry_with_one_item_without_ocr() {
    set_language(Language::En);
    let (app, s) = export_window(HistoryTimeRange::All, &[123]);
    s.export_selected_csv();
    dispatch_export(&app, &s);
    assert_eq!(SAVE_PANELS.with(|p| p.take().len()), 1);
    assert!(!s.ocr_export_busy.get());
    assert!(WORK.with(|w| w.borrow().is_empty()));
    assert_eq!(FILE_WRITES.with(Cell::get), 0);
    assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());

    let blocked = export_destination("directory.csv");
    std::fs::create_dir(&blocked).unwrap();
    s.export_selected_csv();
    dispatch_export(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert!(blocked.is_dir());
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedCsvExportFailed)]);
    assert!(s.selected_csv_export.enabled.get());
    std::fs::remove_dir(blocked).unwrap();

    let dest = export_destination("retry.csv");
    s.export_selected_csv();
    dispatch_export(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedCsvExported), "1 item".into())]);
    assert!(std::fs::read_to_string(&dest).unwrap().ends_with(",[],false,"));
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_json_freezes_checked_rows_and_matches_copy_including_summary_and_null() {
    set_language(Language::ZhHans);
    let (app, s) = export_window(HistoryTimeRange::All, &[]);
    let mut data = rows(&(0..=2 * PAGE as u64).rev().collect::<Vec<_>>());
    for row in &mut data {
        row.tags.insert("review".into());
    }
    data[0].path = "virtual/second/same.png".into();
    data[0].ocr_text = Some("  two \n\t words  ".into());
    data[1].tags.clear();
    data[PAGE].path = "virtual/first/same.png".into();
    data[PAGE].ocr_text = Some("界".repeat(161));
    data[PAGE].favorite = true;
    // The newer duplicate follows the original after sorting oldest first.
    data[PAGE - 1].path = "virtual/first/same.png".into();
    data[PAGE - 1].ocr_text = Some("duplicate".into());
    data[2 * PAGE].path = "virtual/clip.mov".into();
    data[2 * PAGE].kind = ItemKind::Recording;
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_tag_filter(Some("review"));
    choose_sort(&s, HistorySort::OldestFirst);
    let paths: Vec<_> = s.search.borrow().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths.len(), 2 * PAGE);
    for file in ["virtual/second/same.png", "virtual/first/same.png", "virtual/clip.mov"] {
        s.toggle_selection(paths.iter().position(|p| p == Path::new(file)).unwrap(), true);
    }
    assert_eq!(s.limit.get(), PAGE);
    let expected = s.search.borrow().selected_ocr_list().json().unwrap();
    let dest = export_destination("勾选.json");
    s.export_selected_json();
    s.update_query("nothing matches");
    dispatch_export(&app, &s);
    assert_eq!(
        SAVE_PANELS.with(|p| p.take()),
        [(PathBuf::from("virtual"), tr(Msg::HistorySelectedJsonDefaultName).into(), "json".into())]
    );
    assert!(!s.selected_csv_export.enabled.get() && !s.selected_json_export.enabled.get());
    s.export_selected_csv();
    assert!(s.list_export.borrow().is_none());
    assert!(!dest.exists());
    finish_work();
    let json = std::fs::read_to_string(&dest).unwrap();
    assert_eq!(json, expected);
    assert_eq!(json.matches("\"file_name\"").count(), 3);
    assert_eq!(json.matches("same.png").count(), 2);
    assert_name_order(&json, &["clip.mov", "\"ocr_summary\": null", &format!("{}…", "界".repeat(159)), "two words"]);
    assert!(json.contains("\"favorite\": true") && json.contains("\"review\""));
    assert!(!json.contains("virtual") && !json.contains("duplicate"));
    assert!(app.notices.borrow().is_empty());
    set_language(Language::En);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedJsonExported), "3 items".into())]);
    assert!(app.warnings.borrow().is_empty());
    assert_eq!(FILE_WRITES.with(Cell::get), 1);
    assert!(WRITES.with(|w| w.borrow().is_empty()));
    assert!(s.selected_json_export.enabled.get() && s.selected_csv_export.enabled.get());
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_json_cancel_failure_and_queued_csv_do_not_claim_success() {
    let (app, s) = export_window(HistoryTimeRange::All, &[123]);
    s.export_selected_json();
    dispatch_export(&app, &s);
    assert!(!s.ocr_export_busy.get());
    assert!(WORK.with(|w| w.borrow().is_empty()));
    assert_eq!(FILE_WRITES.with(Cell::get), 0);
    assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    let blocked = export_destination("directory.json");
    std::fs::create_dir(&blocked).unwrap();
    s.export_selected_json();
    let first = s.list_export.take().unwrap();
    s.export_selected_csv();
    app.dispatch_checked_export(first);
    dispatch_export(&app, &s);
    assert_eq!(WORK.with(|w| w.borrow().len()), 1);
    assert_eq!(SAVE_PANELS.with(|p| p.take().len()), 2);
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedJsonExportFailed)]);
    assert!(app.notices.borrow().is_empty());
    assert!(s.selected_json_export.enabled.get() && s.selected_csv_export.enabled.get());
    std::fs::remove_dir(blocked).unwrap();

    let dest = export_destination("after-close.json");
    s.export_selected_json();
    dispatch_export(&app, &s);
    app.history.borrow_mut().close_window();
    finish_work();
    deliver(&app, 0);
    assert!(app.history.borrow().pending_ocr_export.is_none());
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), s.search.borrow().selected_ocr_list().json().unwrap());
    assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    std::fs::remove_file(dest).unwrap();
}

#[test]
fn checked_export_labels_help_and_save_dialog_match_all_languages_and_readmes() {
    use std::io::{BufRead, BufReader};
    let (app, s) = export_window(HistoryTimeRange::All, &[123]);
    let window = HistoryWindow { state: s.clone() };
    for lang in Language::ALL {
        set_language(lang);
        window.relabel();
        for (format, label, help, control, click) in [
            (
                ListExport::MARKDOWN,
                Msg::HistoryExportSelectedMarkdown,
                Msg::HistoryExportSelectedMarkdownHelp,
                &s.selected_markdown_export,
                State::export_selected_markdown as fn(&Rc<State>),
            ),
            (
                ListExport::TSV,
                Msg::HistoryExportSelectedTsv,
                Msg::HistoryExportSelectedTsvHelp,
                &s.selected_tsv_export,
                State::export_selected_tsv as fn(&Rc<State>),
            ),
            (
                ListExport::CSV,
                Msg::HistoryExportSelectedCsv,
                Msg::HistoryExportSelectedCsvHelp,
                &s.selected_csv_export,
                State::export_selected_csv as fn(&Rc<State>),
            ),
            (
                ListExport::JSON,
                Msg::HistoryExportSelectedJson,
                Msg::HistoryExportSelectedJsonHelp,
                &s.selected_json_export,
                State::export_selected_json as fn(&Rc<State>),
            ),
        ] {
            assert_eq!(*control.title.borrow(), tr(label));
            assert_eq!(*control.tip.borrow(), tr(help));
            assert_eq!(*control.help.borrow(), tr(help));
            assert_ne!(tr(format.unchecked), tr(format.no_matches));
            let ext = format.extension;
            let token = if ext == "md" { "Markdown".to_owned() } else { ext.to_uppercase() };
            for msg in [label, help, format.unchecked, format.no_matches, format.saved, format.failed] {
                assert!(tr(msg).contains(&token), "{msg:?} {lang:?}");
            }
            assert!(tr(help).contains("UTC") && tr(help).contains("OCR"));
            assert!(tr(format.default_name).ends_with(&format!(".{ext}")));
            click(&s);
            dispatch_export(&app, &s);
            assert_eq!(
                SAVE_PANELS.with(|p| p.take()),
                [(PathBuf::from("virtual"), tr(format.default_name).into(), ext.into())]
            );
        }
    }
    assert_eq!(FILE_WRITES.with(Cell::get), 0);
    for (path, lang) in [("README.md", Language::En), ("README.zh-CN.md", Language::ZhHans)] {
        let csv = format!("**{}**", Msg::HistoryExportSelectedCsv.text(lang));
        let json = format!("**{}**", Msg::HistoryExportSelectedJson.text(lang));
        let markdown = format!("**{}**", Msg::HistoryExportSelectedMarkdown.text(lang));
        let tsv = format!("**{}**", Msg::HistoryExportSelectedTsv.text(lang));
        let mut lines = BufReader::new(std::fs::File::open(path).unwrap()).lines().map(Result::unwrap);
        let row = lines.find(|line| line.contains(&csv)).unwrap();
        for term in [
            json.as_str(),
            markdown.as_str(),
            tsv.as_str(),
            ".csv",
            ".json",
            "UTF-8",
            "ocr_text",
            "ocr_summary",
            "160",
            "null",
        ] {
            assert!(row.contains(term), "{path} missing {term}");
        }
    }
}
