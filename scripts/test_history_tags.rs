// Included by test_history_overview.sh alongside production methods.
// Model AppKit controls and the dialog response, never a real capture folder.
use lumora_core::history::{tag_name, HistoryIndex, TagChange};
use std::sync::{Arc, Mutex};

#[allow(non_upper_case_globals)]
const NSControlStateValueOn: isize = 1;
#[allow(non_upper_case_globals)]
const NSControlStateValueOff: isize = 0;

#[derive(Default)]
struct SavedFilterControls {
    saved: RefCell<history::SavedHistoryFilters>,
}

// Only the synthetic Save Current Filters command opens the naming dialog.
fn edit_name(_: (), initial: &str, mut edit: impl FnMut(&str) -> Result<(), history::FilterNameError>) -> bool {
    assert!(initial.is_empty());
    edit("Synthetic filter").unwrap();
    true
}
fn choose(_: (), _: &history::SavedHistoryFilters, _: bool) -> Option<usize> {
    panic!("unexpected preset picker")
}

#[derive(Default)]
struct TagControls {
    filter: Control,
    untagged: Control,
    field: Control,
    names: RefCell<Vec<String>>,
    can_manage: Cell<bool>,
    add: Control,
    remove: Control,
    dialogs: Cell<usize>,
    delete_sources: RefCell<Vec<String>>,
    delete_choice: Cell<Option<usize>>,
    confirm_delete: Cell<bool>,
    confirmation: RefCell<Option<(String, String, Msg)>>,
}

impl Control {
    fn setState(&self, state: isize) {
        self.selected.set(state);
    }
    fn setSelectedSegment(&self, index: isize) {
        self.selected.set(index);
    }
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
    fn setAccessibilityLabel(&self, label: Option<&NSString>) {
        self.label.replace(label.unwrap().0.clone());
    }
    fn setPlaceholderString(&self, placeholder: Option<&NSString>) {
        self.placeholder.replace(placeholder.unwrap().0.clone());
    }
    unsafe fn selectText(&self, _: Option<()>) {}
}

impl State {
    fn rename_tag(&self) {
        self.tags.dialogs.set(self.tags.dialogs.get() + 1);
    }

    // Only the modal controls are simulated. The menu dispatch, list of
    // eligible names, confirmation text and decision to emit are production code.
    fn choose_tag_to_delete(&self, names: &[String]) -> Option<usize> {
        self.tags.delete_sources.replace(names.to_vec());
        self.tags.delete_choice.take()
    }

    fn confirm_tag_change(&self, title: &str, detail: &str, action: Msg) -> bool {
        self.tags.confirmation.replace(Some((title.into(), detail.into(), action)));
        self.tags.confirm_delete.take()
    }
}

#[derive(Default)]
struct Settings {
    history: history::HistorySettings,
    history_filters: history::SavedHistoryFilters,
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
    // A failed assertion can leave the directory behind for another case
    // with the same row count, including an empty Favorites library.
    static NEXT_CASE: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_CASE.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("tags-{}-{id}", std::process::id()));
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
    assert!(!h.editing_library_tag);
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
fn untagged_shortcut_syncs_both_tag_controls_presets_and_empty_reset() {
    let (app, s) = tag_window(8, false);
    s.choose_tag(3); // alpha
    s.update_untagged(true);
    assert!(s.search.borrow().is_empty());
    assert_eq!(s.search.borrow().tag_filter(), None);
    assert_eq!(s.tags.filter.selected.get(), 0);
    assert_eq!(s.tags.field.stringValue(), "alpha");
    assert!(!s.overview_copy.enabled.get());
    for lang in Language::ALL {
        set_language(lang);
        app.relabel_history();
        assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOn);
        assert_eq!(s.tags.untagged.stringValue(), tr(Msg::HistoryUntagged));
        assert_eq!(*s.tags.untagged.tip.borrow(), tr(Msg::HistoryUntaggedHelp));
        assert_eq!(*s.tags.untagged.help.borrow(), tr(Msg::HistoryUntaggedHelp));
        assert_eq!(
            s.overview_filtered.stringValue(),
            State::overview_line(Msg::HistoryOverviewUntagged, HistoryStats::default())
        );
    }
    s.update_query("missing");
    s.update_time_range(HistoryTimeRange::Today);
    s.saved_filters.saved.borrow_mut().save("Inbox", s.search.borrow().filters().clone()).unwrap();
    s.show_all_captures();
    assert_eq!(s.search.borrow().filters(), &history::HistoryFilters::default());
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOff);
    assert_eq!(s.search.borrow().len(), 8);
    s.choose_tag(4); // beta
    s.saved_filters.saved.borrow_mut().save("Beta", s.search.borrow().filters().clone()).unwrap();
    s.saved_filter_action(FIRST_FILTER);
    assert_eq!(s.search_field.stringValue(), "missing");
    assert_eq!(s.search.borrow().time_range(), HistoryTimeRange::Today);
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOn);
    assert_eq!(s.tags.filter.selected.get(), 0);
    s.saved_filter_action(FIRST_FILTER + 1);
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOff);
    assert_eq!(s.tags.filter.selected.get(), 4);
    assert_eq!(s.search.borrow().len(), 2);
    s.update_untagged(true);
    s.choose_tag(3);
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOff);
    assert_eq!(s.search.borrow().len(), 7);
    s.update_untagged(true);
    s.choose_tag(0);
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOff);
    assert_eq!(s.search.borrow().len(), 8);
    finish_tag_test(&app);
}

#[test]
fn untagged_counts_every_page_and_reconciles_checked_paths_after_adding_a_tag() {
    let count = PAGE * 2 + 3;
    let (app, s) = tag_window(count, false);
    let mut data = (*app.history.borrow().snapshot).clone();
    for row in &mut data[2..] {
        row.tags.clear();
    }
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data.clone(), 1));
    s.search.borrow_mut().set_all_selected(true);
    s.limit.set(PAGE * 3);
    s.update_untagged(true);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.search.borrow().thumbnail_rows(s.limit.get()).len(), PAGE);
    assert_eq!(s.search.borrow().selected().len(), count - 2);
    assert_eq!(s.search.borrow().get(PAGE * 2).unwrap().path, data[count - 1].path);
    s.copy_overview();
    let before = s.copied.get().unwrap();
    assert_eq!((before.library.total, before.filtered.total), (count, count - 2));
    assert_eq!(before.filtered.tag_kinds, 0);
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewUntagged, before.filtered));

    // Tag a third-page result, then check another path before the write completes.
    s.limit.set(PAGE * 3);
    s.rebuild();
    assert_eq!(s.search.borrow().thumbnail_rows(s.limit.get()).len(), count - 2);
    s.search.borrow_mut().set_all_selected(false);
    s.search.borrow_mut().set_selected(PAGE * 2, true);
    s.tags.field.setStringValue(&NSString::from_str("done"));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    s.search.borrow_mut().set_selected(0, true);
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().selected(), &HashSet::from([data[2].path.clone()]));
    assert_eq!(s.search.borrow().len(), count - 3);
    assert!(s.search.borrow().iter().all(|row| row.tags.is_empty()));
    s.copy_overview();
    let after = s.copied.get().unwrap();
    assert_eq!((after.library.total, after.library.tag_kinds), (count, 3));
    assert_eq!(after.filtered.total, count - 3);
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewUntagged, after.filtered));
    s.update_untagged(false);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.search.borrow().len(), count);
    assert_eq!(s.search.borrow().selected(), &HashSet::from([data[2].path.clone()]));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, after.library));
    finish_tag_test(&app);
}

#[test]
fn untagged_offscreen_swap_refreshes_checks_and_counts_without_rebuilding_page_one() {
    let times: Vec<_> = (1..=PAGE + 2).map(|i| MIDNIGHT - i as u64).collect();
    let mut data = rows(&times);
    data[PAGE].favorite = true;
    data[PAGE + 1].tags.insert("done".into());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.update_untagged(true);
    s.search.borrow_mut().set_all_selected(true);
    s.copy_overview();
    let before = s.copied.get().unwrap();
    assert_eq!((before.filtered.total, before.filtered.favorites), (PAGE + 1, 1));
    let redraws = s.redraws.get();

    data[PAGE].tags.insert("done".into());
    data[PAGE + 1].tags.clear();
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().get(PAGE), Some(&data[PAGE + 1]));
    assert_eq!(s.search.borrow().selected().len(), PAGE);
    assert!(!s.search.borrow().selected().contains(&data[PAGE].path));
    assert!(!s.search.borrow().selected().contains(&data[PAGE + 1].path));
    let filtered = HistoryStats { favorites: 0, ..before.filtered };
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewUntagged, filtered));
    s.copy_overview();
    assert_eq!(s.copied.get().unwrap(), HistoryOverview { filtered, ..before });
}

#[test]
fn untagged_add_failure_keeps_the_original_windows_selection_and_reports_the_error() {
    let (app, s) = tag_window(6, true);
    let mut data = (*app.history.borrow().snapshot).clone();
    data[0].tags.clear();
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data.clone(), 1));
    s.update_untagged(true);
    s.search.borrow_mut().set_selected(0, true);
    s.tags.field.setStringValue(&NSString::from_str("done"));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.borrow().as_slice(), [tr(Msg::HistoryTagFailed)]);
    assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOn);
    assert_eq!(s.search.borrow().selected(), &HashSet::from([data[0].path.clone()]));
    assert_eq!(s.search.borrow().get(0), Some(&data[0]));
    finish_tag_test(&app);
}

#[test]
fn untagged_in_a_reopened_window_survives_an_old_add_tag_callback() {
    for fail in [false, true] {
        let (app, s) = tag_window(5, fail);
        let mut data = (*app.history.borrow().snapshot).clone();
        for row in &mut data {
            row.tags.clear();
        }
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
        app.history_loaded((data.clone(), 1));
        assert!(!s.tags.filter.enabled.get());
        s.update_untagged(true);
        s.search.borrow_mut().set_selected(0, true);
        s.tags.field.setStringValue(&NSString::from_str("done"));
        s.apply_tag(true);
        app.dispatch_tag(s.tag_event.take().unwrap());
        finish_work();
        app.history.borrow_mut().close_window();
        let reopened = window(HistoryTimeRange::All, &[]);
        reopened.update_untagged(true);
        reopened.tags.field.setStringValue(&NSString::from_str("new draft"));
        app.history.borrow_mut().window = Some(HistoryWindow { state: reopened.clone() });
        app.history_loaded((data.clone(), 1));
        reopened.search.borrow_mut().set_selected(1, true);
        deliver(&app, 0);
        assert_eq!(reopened.tags.untagged.selected.get(), NSControlStateValueOn);
        assert_eq!(reopened.tags.field.stringValue(), "new draft");
        assert_eq!(reopened.search.borrow().selected(), &HashSet::from([data[1].path.clone()]));
        assert_eq!(reopened.search.borrow().len(), if fail { 5 } else { 4 });
        assert!(app.warnings.borrow().is_empty(), "old window reported an add-tag error after reopening");
        finish_tag_test(&app);
    }
}

#[test]
fn tag_menu_relabels_and_disables_selection_edits_but_allows_library_edits() {
    let (app, s) = tag_window(4, false);
    for lang in Language::ALL {
        set_language(lang);
        app.relabel_history();
        assert_eq!(s.tags.filter.items.borrow()[0], tr(Msg::HistoryAllTags));
        assert_eq!(s.tags.filter.items.borrow()[1], tr(Msg::HistoryRenameTag));
        assert_eq!(s.tags.filter.items.borrow()[2], tr(Msg::HistoryDeleteTag));
        assert_eq!(s.tags.filter.items.borrow()[3..], ["1. #alpha", "2. #beta"]);
        assert_eq!(s.tags.add.stringValue(), tr(Msg::HistoryAddTag));
        assert_eq!(s.tags.remove.stringValue(), tr(Msg::HistoryRemoveTag));
        assert!(!s.tags.add.enabled.get() && !s.tags.remove.enabled.get() && !s.tags.field.enabled.get());
        s.choose_tag(3);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        s.apply_tag(true);
        s.apply_tag(false);
        assert!(s.tag_event.borrow().is_none());
        s.choose_tag(1);
        assert_eq!(s.tags.filter.selected.get(), 3);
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
    s.choose_tag(3);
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
    assert_eq!(s.tags.filter.selected.get(), 3);
    let stats = HistoryStats { total: 248, favorites: 124, tag_kinds: 1, last_7_days: 248, ..Default::default() };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, stats));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
    assert_eq!(app.notices.borrow()[0].0, tr(Msg::HistoryTagMerged));
    finish_tag_test(&app);
}

#[test]
fn tag_failed_save_and_unconfirmed_conflict_publish_no_changes() {
    let (app, s) = tag_window(5, true);
    s.choose_tag(3);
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
    s.choose_tag(3);
    app.dispatch_tag(rename(&s, "产品 Review", false).unwrap());
    s.choose_tag(4);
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
    s.choose_tag(3);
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
    s.choose_tag(3);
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
    s.choose_tag(3);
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
fn tag_empty_library_with_a_stale_saved_filter_has_no_library_commands() {
    let (app, s) = tag_window(0, false);
    assert!(!s.tags.filter.enabled.get());
    s.search.borrow_mut().set_tag_filter(Some("gone"));
    app.relabel_history();
    assert!(!s.tags.can_manage.get());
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
    s.choose_tag(3);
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
    check_offscreen_tag_edit(|s| rename(s, "beta", true).unwrap());
}

#[test]
fn tag_delete_offscreen_updates_both_counts_without_rebuilding_an_unchanged_first_page() {
    check_offscreen_tag_edit(|s| confirmed_delete(s, 0));
}

fn check_offscreen_tag_edit(action: impl FnOnce(&Rc<State>) -> HistoryAction) {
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
    app.dispatch_tag(action(&s));
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert!(!s.search.borrow().get(PAGE).unwrap().tags.contains("alpha"));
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

fn confirmed_delete(s: &Rc<State>, choice: usize) -> HistoryAction {
    s.tags.delete_choice.set(Some(choice));
    s.tags.confirm_delete.set(true);
    s.choose_tag(2);
    s.tag_event.take().expect("confirmed delete")
}

#[test]
fn tag_delete_requires_named_confirmation_and_excludes_stale_filters_in_each_language() {
    let (app, s) = tag_window(12, false);
    s.search.borrow_mut().set_tag_filter(Some("absent"));
    for (lang, menu, action) in [
        (Language::En, "Delete Tag Everywhere…", "Delete Tag"),
        (Language::ZhHans, "在全库中删除标签…", "删除标签"),
        (Language::ZhHant, "在整個資料庫中刪除標籤…", "刪除標籤"),
    ] {
        set_language(lang);
        app.relabel_history();
        assert_eq!(s.tags.filter.items.borrow()[2], menu);
        assert!(!s.tags.add.enabled.get() && !s.tags.remove.enabled.get());
        // Cancel the picker or return a stale index. Neither reaches confirmation.
        for choice in [None, Some(2)] {
            s.tags.delete_choice.set(choice);
            s.choose_tag(2);
            assert_eq!(*s.tags.delete_sources.borrow(), ["alpha", "beta"]);
            assert!(s.tags.confirmation.take().is_none());
            assert!(s.tag_event.take().is_none());
        }
        s.tags.delete_choice.set(Some(1));
        s.choose_tag(2);
        let (title, detail, confirm) = s.tags.confirmation.take().unwrap();
        assert!(title.contains("beta"));
        assert_eq!(title, trf(Msg::HistoryDeleteTagTitle, &[&"beta"]));
        assert_eq!(detail, tr(Msg::HistoryDeleteTagHelp));
        assert_eq!(tr(confirm), action);
        assert!(s.tag_event.take().is_none());
        assert!(matches!(confirmed_delete(&s, 1), HistoryAction::DeleteTag { name } if name == "beta"));
        s.tags.confirmation.take();
        assert_eq!(s.search.borrow().tag_filter(), Some("absent"));
        assert_eq!(s.tags.filter.selected.get(), 3);
    }
    assert!(!app.index_path.exists());
    finish_tag_test(&app);
}

#[test]
fn tag_delete_reconciles_all_pages_after_commit_and_keeps_saved_conditions() {
    let (app, s) = tag_window(252, false);
    let mut data = (*app.history.borrow().snapshot).clone();
    for (i, row) in data.iter_mut().enumerate() {
        row.ocr_text = Some(if i == 4 { "skip" } else { "review" }.into());
    }
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data.clone(), 1));
    let filters = history::HistoryFilters {
        filter: Filter::Screenshots,
        time_range: HistoryTimeRange::Last7Days,
        status: HistoryStatus::WithOcr,
        tag_status: HistoryTagStatus::All,
        ocr_length: HistoryOcrLength::All,
        favorites_only: true,
        tag_filter: Some("alpha".into()),
        untagged_only: false,
        text_only: true,
        no_text: false,
        query: "review".into(),
    };
    app.settings.borrow_mut().history_filters.save("Alpha review", filters.clone()).unwrap();
    let saved = app.settings.borrow().history_filters.clone();
    let (now, day) = local_clock();
    s.search.borrow_mut().apply_filters(&saved.entries()[0].filters, now, &day);
    s.tags.sync(&s.search.borrow());
    s.choose_tag(3);
    s.search.borrow_mut().set_all_selected(true);
    s.rebuild();
    let checked = s.search.borrow().selected().clone();
    assert_eq!(checked.len(), 124);
    assert!(checked.len() > PAGE && checked.contains(&data[250].path));
    let redraws = s.redraws.get();
    app.dispatch_tag(confirmed_delete(&s, 0));
    finish_work();
    let disk = HistoryIndex::load(&app.index_path).unwrap();
    for row in &mut data {
        row.tags.remove("alpha");
    }
    // The same write covers the unchecked, non-favorite and OCR-filtered rows.
    assert_eq!(disk.items, data);
    assert_eq!(s.search.borrow().filters(), &filters);
    assert_eq!(s.tags.field.stringValue(), "alpha");
    assert_eq!(s.tags.filter.selected.get(), 3);
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    deliver(&app, 0);
    let h = app.history.borrow();
    assert_eq!(h.snapshot_revision, 2);
    assert_eq!(*h.snapshot, data);
    assert_eq!(h.index.lock().unwrap().revision, 2);
    drop(h);
    assert_eq!(s.search.borrow().filters(), &history::HistoryFilters { tag_filter: None, ..filters.clone() });
    assert_eq!(s.search.borrow().selected(), &checked);
    assert!(!s.search.borrow().all_selected());
    assert_eq!(s.search.borrow().len(), 125);
    assert_eq!(s.search.borrow().get(0), Some(&data[0]));
    assert_eq!(s.search.borrow().get(124), Some(&data[250]));
    assert!(s.redraws.get() > redraws);
    assert_eq!(*s.tags.names.borrow(), ["beta"]);
    assert_eq!(s.tags.filter.selected.get(), 0);
    assert_eq!(s.tags.field.stringValue(), "");
    assert!(s.tags.add.enabled.get() && s.tags.remove.enabled.get());
    let library = HistoryStats { total: 252, favorites: 126, ocr_text: 252, tag_kinds: 1, last_7_days: 252 };
    let filtered = HistoryStats { total: 125, favorites: 125, ocr_text: 125, tag_kinds: 1, last_7_days: 125 };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, library));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, filtered));
    s.copy_overview();
    assert_eq!(s.copied.get(), Some(HistoryOverview { library, filtered }));
    assert_eq!(app.notices.borrow()[0].0, tr(Msg::HistoryTagDeleted));
    assert_eq!(app.settings.borrow().history_filters, saved);
    let entry = &saved.entries()[0];
    assert_eq!(entry.name, "Alpha review");
    assert_eq!(entry.filters, filters);
    s.search.borrow_mut().apply_filters(&entry.filters, now, day);
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert!(s.search.borrow().is_empty());
    assert_eq!(s.search.borrow().library_tags(), ["beta"]);
    finish_tag_test(&app);
}

#[test]
fn tag_delete_write_failure_preserves_index_revision_checks_and_view() {
    let (app, s) = tag_window(246, true);
    s.choose_tag(3);
    s.search.borrow_mut().set_all_selected(true);
    s.rebuild();
    let checked = s.search.borrow().selected().clone();
    let before = app.history.borrow().snapshot.clone();
    let overview = || (s.overview_library.stringValue(), s.overview_filtered.stringValue());
    let counts = overview();
    let redraws = s.redraws.get();
    app.dispatch_tag(confirmed_delete(&s, 0));
    finish_work();
    deliver(&app, 0);
    let h = app.history.borrow();
    assert!(Rc::ptr_eq(&before, &h.snapshot));
    assert_eq!(h.snapshot_revision, 1);
    let index = h.index.lock().unwrap();
    assert_eq!(index.revision, 1);
    assert_eq!(index.index.as_ref().unwrap().items, *before);
    assert_eq!(s.search.borrow().selected(), &checked);
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert_eq!(s.tags.field.stringValue(), "alpha");
    assert_eq!(s.tags.filter.selected.get(), 3);
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta"]);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(overview(), counts);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.warnings.borrow().as_slice(), [tr(Msg::HistoryDeleteTagFailed)]);
    assert!(app.index_path.is_dir());
    finish_tag_test(&app);
}

#[test]
fn tag_delete_without_checks_keeps_later_filter_and_draft_and_hides_commands_after_last_tag() {
    let (app, s) = tag_window(13, false);
    s.choose_tag(3);
    assert!(s.search.borrow().selected().is_empty());
    app.dispatch_tag(confirmed_delete(&s, 0));
    s.choose_tag(4);
    s.tags.field.setStringValue(&NSString::from_str("draft"));
    finish_work();
    set_language(Language::ZhHant);
    app.relabel_history();
    deliver(&app, 0);
    assert_eq!(app.notices.borrow()[0].0, Msg::HistoryTagDeleted.text(Language::ZhHant));
    assert_eq!(s.search.borrow().tag_filter(), Some("beta"));
    assert_eq!(s.tags.field.stringValue(), "draft");
    assert_eq!(s.tags.filter.selected.get(), 3);
    assert_eq!(s.search.borrow().len(), 2);
    app.dispatch_tag(confirmed_delete(&s, 0));
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), None);
    assert_eq!(s.search.borrow().len(), 13);
    assert_eq!(s.tags.field.stringValue(), "draft");
    assert_eq!(*s.tags.filter.items.borrow(), [tr(Msg::HistoryAllTags)]);
    assert!(!s.tags.filter.enabled.get() && !s.tags.can_manage.get());
    assert!(HistoryIndex::load(&app.index_path).unwrap().items.iter().all(|row| row.tags.is_empty()));
    finish_tag_test(&app);
}

#[test]
fn tag_delete_serializes_with_rename_and_releases_the_newest_scan_only_once() {
    let (app, s) = tag_window(14, false);
    s.choose_tag(3);
    s.search.borrow_mut().set_selected(2, true);
    let checked = s.search.borrow().selected().clone();
    app.dispatch_tag(confirmed_delete(&s, 0));
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    assert_eq!(app.history.borrow().pending_preferences, 1);
    assert_eq!(app.warnings.borrow().as_slice(), [tr(Msg::HistoryRenameTagFailed)]);
    finish_work();
    let mut newer = HistoryIndex::load(&app.index_path).unwrap().items;
    newer[0].ocr_text = Some("newer".into());
    app.history_loaded((newer, 3));
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert_eq!(s.search.borrow().selected(), &checked);
    deliver(&app, 0);
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    assert_eq!(s.search.borrow().tag_filter(), None);
    assert_eq!(s.search.borrow().get(0).unwrap().ocr_text.as_deref(), Some("newer"));
    assert_eq!(s.search.borrow().selected(), &checked);
    assert_eq!(app.notices.borrow().len(), 1);
    // An already deleted name must not clear a newly applied stale saved filter.
    s.search.borrow_mut().set_tag_filter(Some("alpha"));
    app.dispatch_tag(HistoryAction::DeleteTag { name: "alpha".into() });
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert_eq!(app.notices.borrow().len(), 1);
    assert_eq!(app.warnings.borrow().last(), Some(&tr(Msg::HistoryDeleteTagFailed)));
    finish_tag_test(&app);
}

#[test]
fn tag_delete_reopen_publishes_the_latest_scan_without_replaying_feedback() {
    for fail in [false, true] {
        let (app, s) = tag_window(16, fail);
        app.dispatch_tag(confirmed_delete(&s, 0));
        finish_work();
        app.history.borrow_mut().close_window();
        let reopened = window(HistoryTimeRange::All, &[]);
        reopened.search.borrow_mut().set_tag_filter(Some("alpha"));
        reopened.tags.field.setStringValue(&NSString::from_str("alpha"));
        app.history.borrow_mut().window = Some(HistoryWindow { state: reopened.clone() });

        // A scan of the committed (or rolled back) index can arrive before the old callback.
        let mut latest = app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items.clone();
        latest[1].ocr_text = Some("new scan".into());
        app.history_loaded((latest.clone(), 3));
        deliver(&app, 0);
        assert_eq!(app.history.borrow().snapshot_revision, 3);
        assert_eq!(*app.history.borrow().snapshot, latest);
        assert_eq!(reopened.search.borrow().tag_filter(), Some("alpha"));
        assert_eq!(reopened.tags.field.stringValue(), "alpha");
        assert_eq!(reopened.search.borrow().len(), if fail { 15 } else { 0 });
        assert!(app.notices.borrow().is_empty());
        assert!(app.warnings.borrow().is_empty(), "old window reported a delete error after reopening");
        finish_tag_test(&app);
    }
}

#[test]
fn tag_delete_never_substitutes_a_different_name_for_a_noncanonical_source() {
    let (app, s) = tag_window(15, false);
    // A hand-edited index can contain both spellings even though Add Tag trims input.
    let mut data = (*app.history.borrow().snapshot).clone();
    data[0].tags.insert(" alpha ".into());
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = data.clone();
    app.history_loaded((data.clone(), 1));
    assert_eq!(s.search.borrow().library_tags(), [" alpha ", "alpha", "beta"]);
    app.dispatch_tag(confirmed_delete(&s, 0));
    finish_work();
    deliver(&app, 0);
    assert!(app.history.borrow().snapshot[1].tags.contains("alpha"), "unconfirmed tag was removed");
    data[0].tags.remove(" alpha ");
    assert_eq!(*app.history.borrow().snapshot, data);
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, data);
    // The same stale command must never fall back to the trimmed spelling.
    app.dispatch_tag(HistoryAction::DeleteTag { name: " alpha ".into() });
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.history.borrow().snapshot_revision, 2);
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, data);
    assert_eq!(app.warnings.borrow().as_slice(), [tr(Msg::HistoryDeleteTagFailed)]);
    finish_tag_test(&app);
}
