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
            |s: &State| &s.selected_markdown_export,
            Msg::HistorySelectedMarkdownExportFailed,
        ),
        (
            "directory.tsv",
            State::export_selected_tsv as fn(&Rc<State>),
            |s: &State| &s.selected_tsv_export,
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
        assert!(control(&s).enabled.get());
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
