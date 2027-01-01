// Included by test_history_overview.sh alongside production methods.
// Model AppKit controls and the dialog response, never a real capture folder.
use lumora_core::history::{tag_name, HistoryIndex};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct TagControls {
    filter: Control,
    field: Control,
    names: RefCell<Vec<String>>,
    can_rename: Cell<bool>,
    add: Control,
    remove: Control,
    dialogs: Cell<usize>,
}

impl Control {
    fn stringValue(&self) -> String {
        self.title.borrow().clone()
    }
    fn removeAllItems(&self) {
        self.items.borrow_mut().clear();
    }
    fn addItemWithTitle(&self, name: &NSString) {
        self.items.borrow_mut().push(name.0.clone());
    }
    unsafe fn addItemWithObjectValue(&self, name: &NSString) {
        self.addItemWithTitle(name);
    }
    fn selectItemAtIndex(&self, index: isize) {
        assert!(index >= 0 && (index as usize) < self.items.borrow().len());
        self.selected.set(index);
    }
    fn setAccessibilityLabel(&self, _: Option<&NSString>) {}
    fn setPlaceholderString(&self, _: Option<&NSString>) {}
    unsafe fn selectText(&self, _: Option<()>) {}
}

impl State {
    fn rename_tag(&self) {
        self.tags.dialogs.set(self.tags.dialogs.get() + 1);
    }
}

#[derive(Default)]
struct Settings {
    history: history::HistorySettings,
}
mod system {
    pub fn unix_now() -> u64 {
        super::NOW.with(std::cell::Cell::get)
    }
}
impl App {
    fn history_index_path(&self) -> PathBuf {
        self.index_path.clone()
    }
    fn continue_history_ocr(&self) {}
}

// Each test owns its synthetic index. A directory as the destination forces
// the production atomic replacement to fail after all edits have been made.
fn tag_window(count: usize, fail: bool) -> (Rc<App>, Rc<State>) {
    let times = (1..=count).map(|i| MIDNIGHT - i as u64).collect::<Vec<_>>();
    let mut data = rows(&times);
    for (i, row) in data.iter_mut().enumerate() {
        row.favorite = i % 2 == 0;
        if i != 0 {
            row.tags.insert("alpha".into());
        }
        if i < 2 {
            row.tags.insert("beta".into());
        }
    }
    let dir = std::env::temp_dir().join(format!("tags-{}-{count}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let index_path = if fail { dir } else { dir.join("history.json") };
    let app = Rc::new(App { index_path, ..Default::default() });
    let state = window(HistoryTimeRange::All, &[]);
    let mut index = HistoryIndex::default();
    index.items = data.clone();
    app.history.borrow().index.lock().unwrap().index = Some(index);
    app.history.borrow_mut().window = Some(HistoryWindow { state: state.clone() });
    app.history_loaded((data, 1));
    app.history.borrow().index.lock().unwrap().revision = 1;
    (app, state)
}

fn finish_tag_test(app: &App) {
    let h = app.history.borrow();
    assert_eq!(h.pending_preferences, 0);
    assert!(!h.renaming_tag);
    assert!(h.deferred_snapshot.is_none());
    let path = &app.index_path;
    if path.is_dir() {
        std::fs::remove_dir(path).unwrap();
    } else {
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(path.parent().unwrap()).unwrap();
    }
}

fn rename(state: &State, draft: &str, allow: bool) -> Option<HistoryAction> {
    rename_action(&state.search.borrow().library_tags(), "alpha", draft, |_| allow).unwrap()
}

#[test]
fn tag_menu_relabels_and_disables_selection_edits_but_allows_library_edits() {
    let (app, s) = tag_window(4, false);
    for lang in Language::ALL {
        set_language(lang);
        app.relabel_history();
        assert_eq!(s.tags.filter.items.borrow()[0], tr(Msg::HistoryAllTags));
        assert_eq!(s.tags.filter.items.borrow()[1], tr(Msg::HistoryRenameTag));
        assert_eq!(s.tags.add.stringValue(), tr(Msg::HistoryAddTag));
        assert_eq!(s.tags.remove.stringValue(), tr(Msg::HistoryRemoveTag));
        assert!(!s.tags.add.enabled.get() && !s.tags.remove.enabled.get() && !s.tags.field.enabled.get());
        s.choose_tag(2);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        s.apply_tag(true);
        s.apply_tag(false);
        assert!(s.tag_event.borrow().is_none());
        s.choose_tag(1);
        assert_eq!(s.tags.filter.selected.get(), 2);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        s.choose_tag(0);
        assert_eq!(s.search.borrow().tag_filter(), None);
    }
    assert_eq!(s.tags.dialogs.get(), 3);
    assert!(!app.index_path.exists());
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_duplicate_and_remove_missing_use_all_filtered_pages() {
    let (app, s) = tag_window(251, false);
    s.search.borrow_mut().set_favorites_only(true);
    s.search.borrow_mut().set_all_selected(true);
    s.rebuild();
    assert!(s.tags.add.enabled.get() && s.tags.remove.enabled.get());
    for (name, present, revision) in [(" new ", true, 2), ("new", true, 2), ("absent", false, 2), ("new", false, 3)] {
        s.tags.field.setStringValue(&NSString::from_str(name));
        s.apply_tag(present);
        let event = s.tag_event.take().unwrap();
        assert!(matches!(&event, HistoryAction::SetTag { paths, .. } if paths.len() == 126 && paths.len() > PAGE));
        app.dispatch_tag(event);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        let index = HistoryIndex::load(&app.index_path).unwrap();
        assert!(index.items.iter().all(|row| row.tags.contains("new") == (row.favorite && revision == 2)));
        assert_eq!(s.search.borrow().selected().len(), 126);
    }
    finish_tag_test(&app);
}

#[test]
fn tag_dialog_validates_and_requires_explicit_confirmation_for_a_merge() {
    let names = ["alpha".into(), "beta".into()];
    for draft in [" ", "alpha ", "a\nb", "a\0b"] {
        assert!(matches!(rename_action(&names, "alpha", draft, |_| panic!()), Err(Msg::HistoryTagInvalid)));
    }
    assert!(rename_action(&names, "alpha", " beta ", |_| false).unwrap().is_none());
    assert!(matches!(rename_action(&names, "alpha", " Alpha ", |_| panic!()).unwrap(),
        Some(HistoryAction::RenameTag { to, merge: false, .. }) if to == "Alpha"));
}

#[test]
fn tag_merge_refreshes_selection_filters_menu_and_both_overviews_after_disk_commit() {
    let (app, s) = tag_window(248, false);
    s.choose_tag(2);
    s.search.borrow_mut().set_all_selected(true);
    let selected = s.search.borrow().selected().clone();
    app.dispatch_tag(rename(&s, " beta ", true).unwrap());
    assert_eq!(app.history.borrow().pending_preferences, 1);
    finish_work();
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert!(HistoryIndex::load(&app.index_path)
        .unwrap()
        .items
        .iter()
        .all(|r| r.tags.len() == 1 && r.tags.contains("beta")));
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), Some("beta"));
    assert_eq!(s.search.borrow().selected(), &selected);
    assert!(!s.search.borrow().all_selected());
    assert_eq!(s.tags.field.stringValue(), "beta");
    assert_eq!(*s.tags.names.borrow(), ["beta"]);
    assert_eq!(s.tags.filter.selected.get(), 2);
    let stats = HistoryStats { total: 248, favorites: 124, tag_kinds: 1, last_7_days: 248, ..Default::default() };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, stats));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
    assert_eq!(app.notices.borrow()[0].0, tr(Msg::HistoryTagMerged));
    finish_tag_test(&app);
}

#[test]
fn tag_failed_save_and_unconfirmed_conflict_publish_no_changes() {
    let (app, s) = tag_window(5, true);
    s.choose_tag(2);
    let before = app.history.borrow().snapshot.clone();
    for (destination, merge) in [("beta", true), ("beta", false), ("fresh", false)] {
        app.dispatch_tag(HistoryAction::RenameTag { from: "alpha".into(), to: destination.into(), merge });
        finish_work();
        deliver(&app, 0);
        let h = app.history.borrow();
        assert_eq!(h.snapshot_revision, 1);
        assert_eq!(h.index.lock().unwrap().index.as_ref().unwrap().items, *before);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        assert_eq!(s.tags.field.stringValue(), "alpha");
        assert!(app.notices.borrow().is_empty());
        assert_eq!(app.warnings.borrow().last(), Some(&tr(Msg::HistoryRenameTagFailed)));
    }
    finish_tag_test(&app);
}

#[test]
fn tag_rename_keeps_new_filter_and_draft_if_user_moves_on() {
    let (app, s) = tag_window(6, false);
    s.choose_tag(2);
    app.dispatch_tag(rename(&s, "产品 Review", false).unwrap());
    s.choose_tag(3);
    s.tags.field.setStringValue(&NSString::from_str("draft"));
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.tags.field.stringValue(), "draft");
    assert_eq!(s.search.borrow().tag_filter(), Some("beta"));
    assert_eq!(s.search.borrow().len(), 2);
    assert_eq!(*s.tags.names.borrow(), ["beta", "产品 Review"]);
    assert_eq!(app.notices.borrow()[0].0, tr(Msg::HistoryTagRenamed));
    finish_tag_test(&app);
}

#[test]
fn tag_rename_follows_a_newer_scan_without_losing_selection_or_new_data() {
    let (app, s) = tag_window(7, false);
    s.choose_tag(2);
    s.search.borrow_mut().set_all_selected(true);
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    finish_work();
    let mut newer = HistoryIndex::load(&app.index_path).unwrap().items;
    newer[1].ocr_text = Some("later scan".into());
    app.history_loaded((newer, 3));
    deliver(&app, 0);
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    assert_eq!(s.search.borrow().tag_filter(), Some("fresh"));
    assert_eq!(s.search.borrow().get(0).unwrap().ocr_text.as_deref(), Some("later scan"));
    assert_eq!(s.search.borrow().selected().len(), 6);
    finish_tag_test(&app);
}

#[test]
fn tag_failure_releases_the_latest_deferred_scan_under_the_original_filter() {
    let (app, s) = tag_window(8, true);
    s.choose_tag(2);
    s.search.borrow_mut().set_all_selected(true);
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    let mut newer = (*app.history.borrow().snapshot).clone();
    newer[2].ocr_text = Some("scan".into());
    app.history_loaded((newer.clone(), 3));
    newer[2].ocr_text = None;
    app.history_loaded((newer, 2));
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert_eq!(s.search.borrow().get(1).unwrap().ocr_text.as_deref(), Some("scan"));
    assert_eq!(s.search.borrow().selected().len(), 7);
    assert_eq!(app.warnings.borrow().as_slice(), [tr(Msg::HistoryRenameTagFailed)]);
    finish_tag_test(&app);
}

#[test]
fn tag_reopen_does_not_redirect_a_new_windows_filter_or_replay_a_toast() {
    let (app, s) = tag_window(9, false);
    s.choose_tag(2);
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    finish_work();
    app.history.borrow_mut().close_window();
    let reopened = window(HistoryTimeRange::All, &[]);
    reopened.search.borrow_mut().set_tag_filter(Some("alpha"));
    app.history.borrow_mut().window = Some(HistoryWindow { state: reopened.clone() });
    deliver(&app, 0);
    assert_eq!(reopened.search.borrow().tag_filter(), Some("alpha"));
    assert!(reopened.search.borrow().is_empty());
    assert_eq!(reopened.search.borrow().library_tags(), ["beta", "fresh"]);
    assert!(app.notices.borrow().is_empty());
    finish_tag_test(&app);
}

#[test]
fn tag_empty_library_with_a_stale_saved_filter_has_no_rename_command() {
    let (app, s) = tag_window(0, false);
    assert!(!s.tags.filter.enabled.get());
    s.search.borrow_mut().set_tag_filter(Some("gone"));
    app.relabel_history();
    assert!(!s.tags.can_rename.get());
    assert_eq!(s.tags.filter.selected.get(), 1);
    s.choose_tag(1);
    assert_eq!(s.tags.dialogs.get(), 0);
    s.choose_tag(0);
    assert!(!s.tags.filter.enabled.get());
    finish_tag_test(&app);
}

#[test]
fn tag_rename_is_serialized_and_missing_sources_do_not_redirect_the_filter() {
    let (app, s) = tag_window(10, false);
    s.choose_tag(2);
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    app.dispatch_tag(rename(&s, "other", false).unwrap());
    assert_eq!(app.history.borrow().pending_preferences, 1);
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), Some("fresh"));
    assert_eq!(app.warnings.borrow().len(), 1);
    app.dispatch_tag(HistoryAction::RenameTag { from: "alpha".into(), to: "other".into(), merge: false });
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), Some("fresh"));
    assert_eq!(app.history.borrow().snapshot_revision, 2);
    assert_eq!(app.notices.borrow().len(), 1);
    assert_eq!(app.warnings.borrow().len(), 2);
    finish_tag_test(&app);
}

#[test]
fn tag_offscreen_merge_updates_both_counts_without_rebuilding_an_unchanged_first_page() {
    let (app, s) = tag_window(PAGE + 1, false);
    let mut data = (*app.history.borrow().snapshot).clone();
    for row in &mut data[..PAGE] {
        row.tags.remove("alpha");
        row.tags.insert("beta".into());
    }
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data, 1));
    let redraws = s.redraws.get();
    s.copy_overview();
    assert_eq!(s.copied.get().unwrap().library.tag_kinds, 2);
    assert!(s.search.borrow().selected().is_empty());
    app.dispatch_tag(rename(&s, "beta", true).unwrap());
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().tag_filter(), None);
    assert_eq!(*s.tags.names.borrow(), ["beta"]);
    assert_eq!(s.tags.filter.selected.get(), 0);
    assert!(!s.tags.add.enabled.get() && !s.tags.remove.enabled.get());
    s.copy_overview();
    let counts = s.copied.get().unwrap();
    assert_eq!(counts.library, counts.filtered);
    assert_eq!((counts.library.total, counts.library.tag_kinds), (PAGE + 1, 1));
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, counts.library));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, counts.filtered));
    finish_tag_test(&app);
}

#[test]
fn tag_default_language_is_english_and_feedback_uses_the_delivery_language() {
    use lumora_core::i18n::LanguagePref;
    assert_eq!(LanguagePref::default().resolve(&["zh-Hant"]), Language::En);
    set_language(Language::En);
    let (app, s) = tag_window(11, false);
    app.dispatch_tag(rename(&s, "review", false).unwrap());
    finish_work();
    set_language(Language::ZhHant);
    app.relabel_history();
    deliver(&app, 0);
    assert_eq!(app.notices.borrow()[0].0, Msg::HistoryTagRenamed.text(Language::ZhHant));
    assert_eq!(s.tags.filter.items.borrow()[1], tr(Msg::HistoryRenameTag));
    finish_tag_test(&app);
}
