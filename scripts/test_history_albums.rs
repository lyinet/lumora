// The application callbacks and rule file are real. Supply only the modal
// answers, and let tests deliver a fresh snapshot while the editor is open.
use std::fs;

mod dialog {
    use super::*;
    thread_local! {
        pub static DRAFT: RefCell<Option<AlbumDraft>> = RefCell::new(None);
        pub static INITIAL: RefCell<Option<AlbumDraft>> = RefCell::new(None);
        pub static CONFIRM: Cell<bool> = Cell::new(false);
        pub static ERROR: Cell<Option<Msg>> = Cell::new(None);
        pub static DURING: RefCell<Option<Vec<HistoryItem>>> = RefCell::new(None);
    }
    pub fn edit(
        state: &Rc<State>,
        initial: Option<AlbumDraft>,
        mut save: impl FnMut(AlbumDraft) -> Result<(), AlbumError>,
    ) -> bool {
        INITIAL.replace(initial);
        if let Some(items) = DURING.take() {
            HistoryWindow { state: state.clone() }.set_snapshot(Rc::new(items), 0, 0);
        }
        let Some(draft) = DRAFT.take() else { return false };
        match save(draft) {
            Ok(()) => true,
            Err(e) => {
                error((), message(e));
                false
            }
        }
    }
    pub fn error(_: (), key: Msg) {
        ERROR.set(Some(key));
    }
    pub fn confirm_delete(_: (), name: &str) -> bool {
        assert!(!name.is_empty());
        CONFIRM.take()
    }
}

fn album_case(name: &str) -> (HistoryWindow, PathBuf) {
    let root = std::env::temp_dir().join(name);
    let path = root.join(history::albums::FILE_NAME);
    let w = HistoryWindow { state: window(HistoryTimeRange::All, &[]) };
    w.set_album_path(path.clone());
    (w, path)
}

fn click(s: &Rc<State>, label: &str) {
    let i = s.album_menu.items.borrow().iter().position(|text| text == label).expect("album menu item");
    s.album_menu.selectItemAtIndex(i as isize);
    s.album_action();
}

fn title(number: usize, name: &str, count: usize) -> String {
    trf(Msg::HistoryAlbumRow, &[&number, &name, &count])
}

fn rule(name: &str, keywords: &str) -> AlbumDraft {
    AlbumDraft { name: name.into(), keywords: keywords.into(), ..AlbumDraft::default() }
}

#[test]
fn smart_album_empty_create_edit_reopen_cancel_delete_and_relabel() {
    for lang in Language::ALL {
        set_language(lang);
        let (w, path) = album_case("create");
        let s = &w.state;
        assert!(s.album_menu.enabled.get());
        assert_eq!(s.album_menu.items.borrow()[0], tr(Msg::HistoryAlbumsEmpty));
        assert_eq!(*s.album_menu.help.borrow(), tr(Msg::HistoryAlbumsEmptyHelp));
        click(s, tr(Msg::HistoryAlbumNew));
        assert!(!path.exists());
        dialog::DRAFT.replace(Some(rule("Review", "ticket")));
        click(s, tr(Msg::HistoryAlbumNew));
        assert_eq!(s.search.borrow().active_album(), Some(0));
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryAlbumNoMatches));
        assert!(!s.empty_reset.hidden.get());
        let mut data = rows(&[APRIL + 86_400, APRIL, APRIL - 1]);
        for row in &mut data {
            row.tags.insert("April".into());
            row.ocr_text = Some("Ticket".into());
        }
        let mut edit = rule("April 1", "ticket");
        edit.tag = "April".into();
        edit.from = "2024-04-01".into();
        edit.through = edit.from.clone();
        dialog::DURING.replace(Some(data.clone()));
        dialog::DRAFT.replace(Some(edit.clone()));
        click(s, tr(Msg::HistoryAlbumEdit));
        assert!(dialog::INITIAL.take().unwrap() == rule("Review", "ticket"));
        assert_eq!(s.search.borrow().len(), 1);
        assert_eq!(s.search.borrow().get(0).unwrap().created_at, APRIL);
        assert!(SmartAlbums::load(&path).unwrap().entries().next().unwrap() == &edit);
        let active = s.album_menu.selected.get() as usize;
        assert_eq!(s.album_menu.items.borrow()[active], title(1, "April 1", 1));
        assert!(!s.clear_filters.hidden.get());
        s.show_all_captures();
        assert_eq!(s.search.borrow().len(), 3);
        let reopened = HistoryWindow { state: window(HistoryTimeRange::All, &[]) };
        reopened.set_album_path(path.clone());
        reopened.set_snapshot(Rc::new(data), 0, 0);
        let s = &reopened.state;
        click(s, &title(1, "April 1", 1));
        click(s, tr(Msg::HistoryAlbumDelete));
        assert_eq!(s.search.borrow().len(), 1);
        set_language(if lang == Language::En { Language::ZhHant } else { Language::En });
        reopened.relabel();
        assert_eq!(*s.album_menu.label.borrow(), tr(Msg::HistoryAlbums));
        assert_eq!(s.album_menu.items.borrow()[active], title(1, "April 1", 1));
        dialog::CONFIRM.set(true);
        click(s, tr(Msg::HistoryAlbumDelete));
        assert_eq!(s.search.borrow().len(), 3);
        assert!(SmartAlbums::load(&path).unwrap().entries().next().is_none());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

#[test]
fn smart_album_hidden_page_refresh_archive_temporary_filters_and_saved_filters() {
    let (w, path) = album_case("pages");
    let s = &w.state;
    let mut data = rows(&(1..=PAGE as u64 + 4).rev().collect::<Vec<_>>());
    for row in &mut data {
        row.ocr_text = Some("match".into());
    }
    data[0].favorite = true;
    data[PAGE + 3].archived = true;
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.saved_filter_action(1);
    s.select_all(true);
    dialog::DRAFT.replace(Some(rule("All hits", "match")));
    click(s, tr(Msg::HistoryAlbumNew));
    assert_eq!(s.search.borrow().len(), PAGE + 3);
    assert!(s.search.borrow().selected().is_empty());
    s.update_status(HistoryStatus::Favorites);
    let redraws = s.redraws.get();
    data[PAGE + 2].ocr_text = None;
    w.set_snapshot(Rc::new(data), 0, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().len(), 1);
    assert!(s.album_menu.items.borrow().contains(&title(1, "All hits", PAGE + 2)));
    assert!(s.album_menu.tip.borrow().contains(&title(1, "All hits", PAGE + 2)));
    s.update_query("never");
    assert_eq!(s.search.borrow().len(), 0);
    assert_eq!(s.search.borrow().album_counts(), [PAGE + 2]);
    s.saved_filter_action(FIRST_FILTER);
    assert_eq!(s.search.borrow().active_album(), None);
    assert_eq!(s.search.borrow().len(), PAGE + 3);
    click(s, &title(1, "All hits", PAGE + 2));
    choose_organize(s, Msg::HistoryArchiveView);
    assert_eq!(s.search.borrow().active_album(), None);
    click(s, &title(1, "All hits", 1));
    assert!(s.search.borrow().get(0).unwrap().archived);
    click(s, tr(Msg::HistoryAlbumLeave));
    assert_eq!(s.search.borrow().active_album(), None);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn smart_album_app_ocr_delivery_refreshes_count_hits_and_empty_state() {
    let (w, path) = album_case("ocr");
    let app = Rc::new(App::default());
    let s = w.state.clone();
    app.history.borrow_mut().window = Some(w);
    let data = rows(&[APRIL, APRIL - 1]);
    app.history_loaded((data.clone(), 1));
    dialog::DRAFT.replace(Some(rule("Receipt", "小票 OR receipt")));
    click(&s, tr(Msg::HistoryAlbumNew));
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryAlbumNoMatches));
    let generation = app.history.borrow().generation.load(Ordering::SeqCst);
    let mut index = HistoryIndex::default();
    index.items = data.clone();
    let patch = index.backfill_ocr_batch(vec![(1, data[1].clone(), "小票".into())], true).1.unwrap();
    app.finish_history_ocr(generation, (Some(OcrUpdate::Patch(patch)), 2));
    assert!(s.empty_title.hidden.get());
    assert_eq!(s.search.borrow().get(0).unwrap().path, data[1].path);
    assert!(s.album_menu.items.borrow().contains(&title(1, "Receipt", 1)));
    app.finish_history_ocr(generation, (Some(OcrUpdate::Full(data)), 1));
    assert_eq!(s.search.borrow().len(), 1);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn smart_album_conflict_duplicate_failed_delete_and_invalid_file_recovery() {
    let (w, path) = album_case("conflict");
    let s = &w.state;
    dialog::DRAFT.replace(Some(rule("One", "x")));
    click(s, tr(Msg::HistoryAlbumNew));
    let previous = SmartAlbums::load(&path).unwrap();
    dialog::DRAFT.replace(Some(rule(" ONE ", "y")));
    click(s, tr(Msg::HistoryAlbumNew));
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryAlbumDuplicate));
    let mut external = previous.clone();
    external.put(Some(0), rule("External", "z")).unwrap();
    external.save(&path, &previous).unwrap();
    dialog::DRAFT.replace(Some(rule("Stale", "y")));
    click(s, tr(Msg::HistoryAlbumEdit));
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryAlbumConflict));
    dialog::CONFIRM.set(true);
    click(s, tr(Msg::HistoryAlbumDelete));
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryAlbumConflict));
    assert!(s.search.borrow().albums() == &previous);
    assert!(SmartAlbums::load(&path).unwrap() == external);
    click(s, tr(Msg::HistoryAlbumReload));
    assert!(s.search.borrow().albums() == &external);
    fs::write(&path, b"{").unwrap();
    let damaged = HistoryWindow { state: window(HistoryTimeRange::All, &[]) };
    damaged.set_album_path(path.clone());
    let s = &damaged.state;
    assert_eq!(s.album_menu.items.borrow()[0], tr(Msg::HistoryAlbumUnavailable));
    assert_eq!(s.album_menu.items.borrow().len(), 2);
    click(s, tr(Msg::HistoryAlbumReload));
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryAlbumLoadFailed));
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::write(&path, b"[]").unwrap();
    click(s, tr(Msg::HistoryAlbumReload));
    assert_eq!(s.album_menu.items.borrow()[0], tr(Msg::HistoryAlbumsEmpty));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
#[cfg(unix)]
fn smart_album_dangling_file_must_not_look_like_an_empty_library() {
    let (w, path) = album_case("unavailable");
    let root = path.parent().unwrap();
    fs::create_dir(root).unwrap();
    std::os::unix::fs::symlink("unavailable.json", &path).unwrap();
    // The destination changed while the initial, empty menu was open.
    dialog::DRAFT.replace(Some(rule("Draft", "receipt")));
    click(&w.state, tr(Msg::HistoryAlbumNew));
    assert!(path.is_symlink(), "saving a new rule replaced the unavailable album file");
    assert!(w.state.search.borrow().album_counts().is_empty());
    assert_eq!(dialog::ERROR.take(), Some(Msg::HistoryAlbumLoadFailed));
    let reopened = HistoryWindow { state: window(HistoryTimeRange::All, &[]) };
    reopened.set_album_path(path.clone());
    assert_eq!(reopened.state.album_menu.items.borrow()[0], tr(Msg::HistoryAlbumUnavailable));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn smart_album_readmes_follow_the_localized_commands_and_default_english() {
    assert_eq!(lumora_core::i18n::LanguagePref::default().resolve(&["zh-TW"]), Language::En);
    for (lang, path) in [(Language::En, "README.md"), (Language::ZhHans, "README.zh-CN.md")] {
        let text = fs::read_to_string(path).unwrap();
        let heading = format!("### {}\n", Msg::HistoryAlbums.text(lang));
        let (_, section) = text.split_once(&heading).expect("smart album documentation");
        let (section, _) = section.split_once("\n### ").unwrap();
        for key in [
            Msg::HistoryAlbums,
            Msg::HistoryAlbumsEmpty,
            Msg::HistoryAlbumNew,
            Msg::HistoryAlbumName,
            Msg::HistoryAlbumKeywords,
            Msg::HistoryAlbumTag,
            Msg::HistoryAlbumFrom,
            Msg::HistoryAlbumThrough,
            Msg::Save,
            Msg::HistoryAlbumEdit,
            Msg::HistoryAlbumDelete,
            Msg::HistoryAlbumReload,
            Msg::HistoryAlbumLeave,
            Msg::HistoryClearFilters,
        ] {
            assert!(section.contains(&format!("**{}**", key.text(lang))), "{path} is missing {key:?}");
        }
        for literal in ["receipt OR invoice", "Travel", "2026-04-01", "2026-04-30", history::albums::FILE_NAME] {
            assert!(section.contains(literal), "{path} is missing {literal}");
        }
        assert!(text.lines().any(|line| line.contains("smart-albums.json") && line.contains(".lumorabackup")));
    }
}
