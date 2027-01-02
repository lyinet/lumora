// Included by test_history_overview.sh alongside production methods.
// Model AppKit controls and the dialog response, never a real capture folder.
use lumora_core::history::{tag_name, HistoryIndex, SavedHistoryFilters, TagChange};
use std::sync::{Arc, Mutex};

#[allow(non_upper_case_globals)]
const NSControlStateValueOn: isize = 1;
#[allow(non_upper_case_globals)]
const NSControlStateValueOff: isize = 0;

#[derive(Default)]
struct SavedFilterControls {
    popup: Control,
    saved: RefCell<history::SavedHistoryFilters>,
}

thread_local! {
    static PRESET_PICK: Cell<Option<(Msg, usize)>> = Cell::new(None);
}

fn edit_name(_: (), initial: &str, mut edit: impl FnMut(&str) -> Result<(), history::FilterNameError>) -> bool {
    edit(if initial.is_empty() { "Synthetic filter" } else { "Renamed" }).unwrap();
    true
}
fn choose(_: (), _: &SavedHistoryFilters, command: Msg) -> Option<usize> {
    PRESET_PICK.with(|pick| pick.take()).map(|(expected, i)| {
        assert_eq!(command, expected);
        i
    })
}

#[test]
fn saved_filter_update_menu_relabels_and_round_trips_even_when_query_has_no_results() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        let popup = &s.saved_filters.popup;
        assert_eq!(*popup.items.borrow(), [tr(Msg::HistorySavedFiltersEmpty), tr(Msg::HistorySaveFilter)]);
        assert_eq!(*popup.help.borrow(), tr(Msg::HistorySavedFiltersEmptyHelp));
        let mut data = rows(&[MIDNIGHT - 1, MIDNIGHT - 2]);
        data[0].tags.insert("review".into());
        w.set_snapshot(Rc::new(data), 0, 0);
        s.show_all_captures();
        s.saved_filter_action(1);
        let previous = s.saved_filters.saved.borrow().clone();
        s.choose_tag(3);
        s.update_query("未找到");
        s.update_time_range(HistoryTimeRange::Today);
        let snapshot = s.search.borrow().filters().clone();
        assert!(s.search.borrow().is_empty());
        assert_eq!(popup.items.borrow()[4], tr(Msg::HistoryUpdateFilter));
        assert_eq!(popup.items.borrow()[FIRST_FILTER], "1. Synthetic filter");
        s.saved_filter_action(4);
        assert_eq!(*s.saved_filters.saved.borrow(), previous);
        PRESET_PICK.with(|p| p.set(Some((Msg::HistoryUpdateFilter, 0))));
        s.saved_filter_action(4);
        assert_eq!(s.saved_filters.saved.borrow().entries()[0].filters, snapshot);
        PRESET_PICK.with(|p| p.set(Some((Msg::HistoryRenameFilter, 0))));
        s.saved_filter_action(2);
        assert_eq!(popup.items.borrow()[FIRST_FILTER], "1. Renamed");
        s.show_all_captures();
        s.saved_filter_action(FIRST_FILTER);
        assert_eq!(*s.search.borrow().filters(), snapshot);
        assert_eq!(s.search_field.stringValue(), "未找到");
        assert_eq!(s.search.borrow().tag_filter(), Some("review"));
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert!(!s.empty_reset.hidden.get());
        s.update_query("");
        assert_eq!(s.search.borrow().len(), 1);
        PRESET_PICK.with(|p| p.set(Some((Msg::HistoryDeleteFilter, 0))));
        s.saved_filter_action(3);
        assert!(s.saved_filters.saved.borrow().entries().is_empty());
        assert_eq!(popup.items.borrow().len(), 2);
        s.saved_filter_action(4);
        s.saved_filter_action(FIRST_FILTER);
        assert_eq!(s.search.borrow().len(), 1);
    }
}

#[derive(Default)]
struct TagControls {
    details_input: RefCell<Option<(String, String)>>,
    details_opened: RefCell<Option<(String, history::HistoryDetails)>>,
    filter: Control,
    untagged: Control,
    field: Control,
    names: RefCell<Vec<String>>,
    can_manage: Cell<bool>,
    add: Control,
    remove: Control,
    replace: Control,
    replacement: RefCell<Option<String>>,
    replacement_sources: RefCell<Vec<String>>,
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

    fn choose_replacement(&self, from: &str) -> Option<String> {
        self.tags.replacement_sources.borrow_mut().push(from.to_owned());
        let draft = self.tags.replacement.take()?;
        Some(replacement_name(from, &draft).unwrap().to_owned())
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

    fn prompt_details(&self, name: &str, current: &history::HistoryDetails) -> Option<(String, String)> {
        self.tags.details_opened.replace(Some((name.into(), current.clone())));
        self.tags.details_input.take()
    }
}

#[derive(Default)]
struct Settings {
    general: TestGeneral,
    history: history::HistorySettings,
    history_filters: history::SavedHistoryFilters,
}
mod system {
    pub use super::near_mock::{move_to_trash, trash_with_receipt};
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
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("tags-{}-{stamp}-{id}", std::process::id()));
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

fn choose_organize(s: &Rc<State>, command: Msg) {
    let index = State::organize_commands().into_iter().position(|msg| msg == command).unwrap();
    s.organize_menu.selectItemAtIndex(index as isize);
    s.organize();
    assert_eq!(s.organize_menu.indexOfSelectedItem(), 0);
}

#[test]
fn history_details_window_edit_search_clear_keeps_file_and_reloads_across_languages() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(PAGE + 1, false);
        let before = app.history.borrow().snapshot[PAGE].clone();
        let save = |title: &str, note: &str| {
            s.tags.details_input.replace(Some((title.into(), note.into())));
            choose_organize(&s, Msg::HistoryEditDetails);
            app.dispatch_tag(s.tag_event.take().unwrap());
            finish_work();
            deliver(&app, 0);
            assert_eq!(app.notices.take(), [(tr(Msg::HistoryDetailsSaved), String::new())]);
            let disk = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(disk.items, *app.history.borrow().snapshot);
            assert_eq!(disk.items[PAGE].path, before.path);
            assert_eq!(disk.items[PAGE].tags, before.tags);
            assert_eq!(disk.items[PAGE].favorite, before.favorite);
        };
        s.toggle_selection(PAGE, true);
        save("  Demo  ", " 設計 Review ");
        assert_eq!(s.tags.details_opened.take().unwrap(), (before.file_name(), history::HistoryDetails::default()));
        s.update_query("alpha demo 設計 REVIEW");
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
        let row = s.search.borrow().get(0).unwrap().clone();
        assert_eq!(row.display_title(), "Demo");
        assert!(history_labels::metadata(&row, "date".into()).contains("設計 Review"));
        s.toggle_selection(0, true);
        choose_organize(&s, Msg::HistoryEditDetails);
        assert_eq!(s.tags.details_opened.take().unwrap().1, row.details);
        assert!(s.tag_event.borrow().is_none());
        save("Updated", "  ");
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        s.update_query("updated");
        assert_eq!(s.search.borrow().len(), 1);
        s.toggle_selection(0, true);
        save("", "");
        assert_eq!(app.history.borrow().snapshot[PAGE], before);
        s.show_all_captures();
        assert_eq!(s.search.borrow().len(), PAGE + 1);
        finish_tag_test(&app);
    }
}

#[test]
fn history_details_empty_zero_multiple_unchanged_and_rollback_never_publish_edits() {
    for count in [0, 2] {
        let (app, s) = tag_window(count, true);
        let before = app.history.borrow().snapshot.clone();
        let hint = |msg| {
            choose_organize(&s, Msg::HistoryEditDetails);
            app.dispatch_tag(s.tag_event.take().unwrap());
            assert_eq!(app.warnings.take(), [tr(msg)]);
            assert!(s.tags.details_opened.borrow().is_none());
        };
        if count == 0 {
            hint(Msg::HistoryOverviewNoLibrary);
        } else {
            hint(Msg::HistoryDetailsOne);
            s.select_all(true);
            hint(Msg::HistoryDetailsOne);
            s.update_query("absent");
            hint(Msg::HistoryNoFilterMatches);
            s.show_all_captures();
            s.toggle_selection(0, true);
            s.tags.details_input.replace(Some((" ".into(), "　".into())));
            choose_organize(&s, Msg::HistoryEditDetails);
            assert!(s.tag_event.borrow().is_none());
            s.tags.details_input.replace(Some(("Title".into(), "Note".into())));
            choose_organize(&s, Msg::HistoryEditDetails);
            app.dispatch_tag(s.tag_event.take().unwrap());
            finish_work();
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryDetailsFailed)]);
            assert_eq!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items, *before);
        }
        assert_eq!(app.history.borrow().snapshot, before);
        assert!(app.notices.borrow().is_empty());
        finish_tag_test(&app);
    }
}

#[test]
fn history_details_same_path_redraws_and_late_dialog_cannot_overwrite_an_edit() {
    let (app, s) = tag_window(1, false);
    s.select_all(true);
    let redraws = s.redraws.get();
    for title in ["First", "Stale"] {
        s.tags.details_input.replace(Some((title.into(), "note".into())));
        choose_organize(&s, Msg::HistoryEditDetails);
        app.dispatch_tag(s.tag_event.take().unwrap());
    }
    finish_work();
    finish_work();
    deliver(&app, 1);
    deliver(&app, 0);
    assert_eq!(s.search.borrow().get(0).unwrap().display_title(), "First");
    assert!(s.redraws.get() > redraws);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryDetailsStale)]);
    assert!(app.notices.borrow().is_empty());
    finish_tag_test(&app);
}

#[test]
fn organize_selection_preserves_filter_focus_and_offscreen_checks_across_pages() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&(0..PAGE + 3).map(|i| MIDNIGHT - 1 - i as u64).collect::<Vec<_>>());
    for row in &mut data[..PAGE + 2] {
        row.favorite = true;
    }
    data[1].tags.insert("shown".into());
    data[PAGE].tags.insert("shown".into());
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.update_status(HistoryStatus::Favorites);
    s.tiles.replace((0..PAGE).map(|_| Tile::default()).collect());
    s.focus.set(Some(1));
    let revision = s.grid_revision.get();
    s.toggle_selection(1, true);
    choose_organize(&s, Msg::HistoryCheckUntagged);
    assert_eq!(s.search.borrow().selected().len(), PAGE);
    assert!(s.search.borrow().selected().contains(&data[PAGE + 1].path));
    assert_eq!(s.tiles.borrow()[0].check.state(), NSControlStateValueOn);
    assert_eq!(s.tiles.borrow()[1].check.state(), NSControlStateValueOff);
    choose_organize(&s, Msg::HistoryInvertSelection);
    assert_eq!(*s.search.borrow().selected(), HashSet::from([data[1].path.clone(), data[PAGE].path.clone()]));
    assert_eq!(s.tiles.borrow()[1].check.state(), NSControlStateValueOn);
    assert_eq!(s.focus.get(), Some(1));
    assert_eq!(s.grid_revision.get(), revision);
    assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&2]));
    assert_eq!(s.search.borrow().filters().status, HistoryStatus::Favorites);
    assert!(!s.search.borrow().selected().contains(&data[PAGE + 2].path));
    assert!(s.tag_event.borrow().is_none());
}

#[test]
fn organize_clear_checked_tags_requires_confirmation_and_recounts_the_active_search() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(PAGE + 3, false);
        app.relabel_history();
        let labels = [
            Msg::HistoryOrganize,
            Msg::ProjectMenu,
            Msg::InboxMenu,
            Msg::MetadataMenu,
            Msg::HistoryEditDetails,
            Msg::HistoryRenameScreenshots,
            Msg::HistoryRenameUndo,
            Msg::HistoryPalette,
            Msg::HistoryWatermark,
            Msg::HistoryCollage,
            Msg::HistoryLongImage,
            Msg::HistoryMask,
            Msg::HistoryNear,
            Msg::CleanupMenu,
            Msg::CleanupUndo,
            Msg::HistoryReview,
            Msg::HistoryTranslate,
            Msg::HistoryTable,
            Msg::WorkbenchMenu,
            Msg::HistoryEntities,
            Msg::HistoryOcrReplace,
            Msg::HistoryOcrReplaceUndo,
            Msg::HistoryExportPackage,
            Msg::HistoryInvertSelection,
            Msg::HistoryCheckUntagged,
            Msg::HistoryClearCheckedTags,
            Msg::HistoryBackup,
            Msg::HistoryRestore,
            Msg::HistoryArchiveRules,
            Msg::HistoryArchiveView,
            Msg::HistoryArchiveRestore,
            Msg::HistoryStatistics,
            Msg::AuditMenu,
            Msg::AuditUndo,
            Msg::HistoryIntegrity,
            Msg::HistoryExportNotes,
            Msg::TagRulesMenu,
            Msg::TagRulesUndo,
            Msg::TimelineMenu,
        ];
        assert_eq!(*s.organize_menu.items.borrow(), labels.map(tr));
        assert_eq!(*s.organize_menu.help.borrow(), tr(Msg::HistoryOrganizeHelp));
        s.update_query("alpha");
        s.select_all(true);
        s.toggle_selection(1, false);
        let before = app.history.borrow().snapshot.clone();
        let count = PAGE + 1;
        choose_organize(&s, Msg::HistoryClearCheckedTags);
        assert_eq!(
            s.tags.confirmation.take(),
            Some((
                trf(Msg::HistoryClearTagsTitle, &[&count]),
                tr(Msg::HistoryClearTagsDetail).to_owned(),
                Msg::HistoryConfirmClearTags,
            ))
        );
        assert!(s.tag_event.borrow().is_none() && !app.index_path.exists());
        s.tags.confirm_delete.set(true);
        choose_organize(&s, Msg::HistoryClearCheckedTags);
        let event = s.tag_event.take().unwrap();
        s.select_all(true);
        app.dispatch_tag(event);
        finish_work();
        assert!(app.notices.borrow().is_empty());
        deliver(&app, 0);
        assert_eq!(app.notices.take(), [(tr(Msg::HistoryTagsCleared), trf(Msg::HistoryTagChangedCount, &[&count]))]);
        assert_eq!(s.search.borrow().len(), 1);
        assert_eq!(s.search.borrow().get(0), Some(&before[2]));
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items, *app.history.borrow().snapshot);
        for (i, mut expected) in before.iter().cloned().enumerate() {
            if i != 0 && i != 2 {
                expected.tags.clear();
            }
            assert_eq!(saved.items[i], expected);
        }
        finish_tag_test(&app);
    }
}

#[test]
fn organize_empty_untagged_no_matches_and_expired_do_not_confirm_or_write() {
    for lang in Language::ALL {
        set_language(lang);
        for count in [0, 2] {
            let (app, s) = tag_window(count, false);
            let expect = |command, reason| {
                choose_organize(&s, command);
                app.dispatch_tag(s.tag_event.take().unwrap());
                assert_eq!(app.warnings.take(), [tr(reason)]);
                assert!(s.tags.confirmation.borrow().is_none());
                assert!(!app.index_path.exists());
                assert!(WORK.with(|work| work.borrow().is_empty()));
            };
            if count == 0 {
                expect(Msg::HistoryClearCheckedTags, Msg::HistoryOverviewNoLibrary);
                expect(Msg::HistoryExportPackage, Msg::HistoryOverviewNoLibrary);
            } else {
                expect(Msg::HistoryClearCheckedTags, Msg::HistoryClearTagsNone);
                s.select_all(true);
                expect(Msg::HistoryCheckUntagged, Msg::HistoryCheckUntaggedNone);
                assert_eq!(s.search.borrow().selected().len(), 2);
                s.update_query("absent");
                expect(Msg::HistoryInvertSelection, Msg::HistoryNoFilterMatches);
                expect(Msg::HistoryClearCheckedTags, Msg::HistoryNoFilterMatches);
                expect(Msg::HistoryExportPackage, Msg::HistoryNoFilterMatches);
                s.update_query("");
                NOW.with(|t| t.set(MIDNIGHT - 1));
                s.update_time_range(HistoryTimeRange::Today);
                s.select_all(true);
                NOW.with(|t| t.set(MIDNIGHT));
                expect(Msg::HistoryClearCheckedTags, Msg::HistoryNoFilterMatches);
                s.loading.set(true);
                choose_organize(&s, Msg::HistoryInvertSelection);
                assert!(s.tag_event.borrow().is_none());
            }
            finish_tag_test(&app);
        }
    }
}

#[test]
fn organize_clear_rollback_keeps_tags_and_checks_and_stale_feedback_is_suppressed() {
    for fail in [true, false] {
        let (app, s) = tag_window(4, fail);
        let before = app.history.borrow().snapshot.clone();
        s.select_all(true);
        s.tags.confirm_delete.set(true);
        choose_organize(&s, Msg::HistoryClearCheckedTags);
        app.dispatch_tag(s.tag_event.take().unwrap());
        finish_work();
        if !fail {
            app.events
                .borrow_mut()
                .push(UiEvent::History(HistoryAction::ClearCheckedTags(s.search.borrow().checked_tag_removal())));
        }
        deliver(&app, 0);
        assert!(app.notices.borrow().is_empty());
        assert_eq!(s.search.borrow().selected().len(), 4);
        if fail {
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryTagFailed)]);
            assert_eq!(app.history.borrow().snapshot, before);
            assert_eq!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items, *before);
        } else {
            app.events.borrow_mut().clear();
            assert!(s.search.borrow().iter().all(|item| item.tags.is_empty()));
            choose_organize(&s, Msg::HistoryClearCheckedTags);
            app.dispatch_tag(s.tag_event.take().unwrap());
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryClearTagsUntagged)]);
        }
        finish_tag_test(&app);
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
fn tag_menu_relabels_and_keeps_tag_edits_available_without_checks() {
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
        assert_eq!(s.tags.replace.stringValue(), tr(Msg::HistoryReplaceTag));
        for button in [&s.tags.add, &s.tags.remove, &s.tags.replace] {
            assert_eq!(*button.tip.borrow(), tr(Msg::HistoryTagHelp));
            assert_eq!(*button.help.borrow(), tr(Msg::HistoryTagHelp));
        }
        assert!(s.tags.add.enabled.get() && s.tags.field.enabled.get());
        s.choose_tag(3);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        assert_add_hint(&app, &s, Msg::HistoryTagNone);
        assert_edit_hint(&app, &s, Msg::HistoryTagEditNone);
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

fn assert_add_hint(app: &Rc<App>, s: &Rc<State>, reason: Msg) {
    assert!(s.tags.add.enabled.get() && s.tags.field.enabled.get());
    s.apply_tag(true);
    assert_tag_hint(app, s, reason);
}

fn assert_edit_hint(app: &Rc<App>, s: &Rc<State>, reason: Msg) {
    assert!(s.tags.remove.enabled.get() && s.tags.replace.enabled.get() && s.tags.field.enabled.get());
    s.apply_tag(false);
    assert_tag_hint(app, s, reason);
    s.replace_tag();
    assert_tag_hint(app, s, reason);
    assert!(s.tags.replacement_sources.borrow().is_empty());
}

fn assert_tag_hint(app: &Rc<App>, s: &Rc<State>, reason: Msg) {
    let event = s.tag_event.take().expect("batch tag hint");
    assert!(matches!(&event, HistoryAction::TagHint(msg) if *msg == reason));
    app.dispatch_tag(event);
    assert_eq!(app.warnings.take(), [tr(reason)]);
    assert_eq!(app.history.borrow().pending_preferences, 0);
    assert!(WORK.with(|work| work.borrow().is_empty()));
    assert!(MAIN.with(|main| main.borrow().is_empty()));
}

#[test]
fn tag_batch_add_explains_four_no_write_cases_in_all_languages() {
    let (app, s) = tag_window(PAGE + 3, false);
    let before = app.history.borrow().snapshot.clone();
    s.loading.set(true);
    s.update_selection_summary(&s.search.borrow());
    assert!(!s.tags.add.enabled.get() && !s.tags.field.enabled.get() && !s.tags.remove.enabled.get());
    s.apply_tag(true);
    assert!(s.tag_event.borrow().is_none());
    s.loading.set(false);
    for lang in Language::ALL {
        set_language(lang);
        s.show_all_captures();
        app.relabel_history();
        s.select_all(false);
        s.tags.field.setStringValue(&NSString::from_str("alpha"));
        assert_add_hint(&app, &s, Msg::HistoryTagNone);
        s.toggle_selection(1, true);
        s.toggle_selection(PAGE + 1, true);
        assert_add_hint(&app, &s, Msg::HistoryTagUnchanged);
        s.tags.field.setStringValue(&NSString::from_str(" \t　 "));
        assert_add_hint(&app, &s, Msg::HistoryTagEmpty);
        s.tags.field.setStringValue(&NSString::from_str("alpha"));
        s.update_query("no-such-synthetic-capture");
        assert!(s.selection_bar.hidden.get());
        assert_add_hint(&app, &s, Msg::HistoryTagNoMatches);
        let hints = [Msg::HistoryTagNone, Msg::HistoryTagUnchanged, Msg::HistoryTagEmpty, Msg::HistoryTagNoMatches];
        assert_eq!(hints.map(tr).into_iter().collect::<HashSet<_>>().len(), hints.len());
    }
    assert!(!app.index_path.exists());
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert!(Rc::ptr_eq(&before, &app.history.borrow().snapshot));
    assert_eq!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items, *before);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_duplicate_and_remove_missing_use_all_filtered_pages() {
    let (app, s) = tag_window(251, false);
    s.search.borrow_mut().set_favorites_only(true);
    s.rebuild();
    s.select_all(true);
    assert!(s.tags.add.enabled.get() && s.tags.remove.enabled.get());
    for (draft, present, revision, count, title) in
        [(" new ", true, 2, 126, Msg::HistoryTagAdded), ("new", false, 3, 126, Msg::HistoryTagRemoved)]
    {
        s.tags.field.setStringValue(&NSString::from_str(draft));
        s.apply_tag(present);
        let event = s.tag_event.take().unwrap();
        assert!(matches!(&event, HistoryAction::SetTag { paths, name, present: add }
            if paths.len() == 126 && paths.len() > PAGE && name == draft.trim() && *add == present));
        app.dispatch_tag(event);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take(), [(tr(title), trf(Msg::HistoryTagChangedCount, &[&count]))]);
        assert_eq!(app.history.borrow().snapshot_revision, revision);
        let index = HistoryIndex::load(&app.index_path).unwrap();
        assert!(index.items.iter().all(|row| row.tags.contains("new") == (row.favorite && revision == 2)));
        assert_eq!(s.search.borrow().selected().len(), 126);
        if present {
            assert_eq!(*s.tags.names.borrow(), ["alpha", "beta", "new"]);
            assert_add_hint(&app, &s, Msg::HistoryTagUnchanged);
            s.tags.field.setStringValue(&NSString::from_str("absent"));
            assert_edit_hint(&app, &s, Msg::HistoryTagNotPresent);
            assert_eq!(app.history.borrow().snapshot_revision, revision);
        }
    }
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta"]);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_skips_existing_unchecked_and_filtered_rows_and_refreshes_counts() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(2 * PAGE + 9, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        for row in &mut rows {
            row.tags.clear();
        }
        rows[0].tags.insert("Review".into());
        rows[2].tags.insert("review".into());
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows.clone(), 1));
        s.search.borrow_mut().set_favorites_only(true);
        s.rebuild();
        s.select_all(true);
        s.toggle_selection(2, false);
        assert_tag_status(&s, 0, [PAGE + 5, 2, PAGE + 3]);
        s.tags.field.setStringValue(&NSString::from_str("  Review  "));
        s.apply_tag(true);
        let event = s.tag_event.take().unwrap();
        let expected = rows
            .iter()
            .step_by(2)
            .skip(1)
            .filter(|row| row.path != rows[4].path)
            .map(|row| row.path.clone())
            .collect::<Vec<_>>();
        assert!(expected.len() > PAGE);
        assert!(matches!(&event, HistoryAction::SetTag { paths, name, present: true }
            if *paths == expected && name == "Review"));
        app.dispatch_tag(event);
        finish_work();
        assert_eq!(app.history.borrow().snapshot_revision, 1);
        for row in &mut rows {
            if expected.contains(&row.path) {
                row.tags.insert("Review".into());
            }
        }
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
        deliver(&app, 0);
        assert_eq!(*app.history.borrow().snapshot, rows);
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryTagAdded), trf(Msg::HistoryTagChangedCount, &[&expected.len()]))]
        );
        assert_tag_status(&s, 0, [PAGE + 5, PAGE + 4, 1]);
        assert_eq!(s.search.borrow().selected().len(), PAGE + 4);
        assert_eq!(*s.tags.names.borrow(), ["Review", "review"]);
        assert_add_hint(&app, &s, Msg::HistoryTagUnchanged);
        s.choose_tag(3);
        assert_eq!(s.search.borrow().tag_filter(), Some("Review"));
        assert_eq!(s.search.borrow().len(), PAGE + 4);
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_add_refreshes_offscreen_counts_without_rebuilding_page_one() {
    let (app, s) = tag_window(PAGE + 2, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[PAGE].tags.clear();
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
    app.history_loaded((rows.clone(), 1));
    assert_eq!(s.limit.get(), PAGE);
    assert_tag_status(&s, 0, [PAGE + 2, PAGE + 1, 1]);
    s.toggle_selection(PAGE, true);
    let redraws = s.redraws.get();
    s.tags.field.setStringValue(&NSString::from_str("extra"));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.redraws.get(), redraws);
    rows[PAGE].tags.insert("extra".into());
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
    assert_tag_status(&s, 0, [PAGE + 2, PAGE + 2, 0]);
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta", "extra"]);
    assert_eq!(s.tags.field.items.borrow().last().unwrap(), "extra");
    let stats = HistoryStats {
        total: PAGE + 2,
        favorites: PAGE / 2 + 1,
        tag_kinds: 3,
        last_7_days: PAGE + 2,
        ..Default::default()
    };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, stats));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
    assert_add_hint(&app, &s, Msg::HistoryTagUnchanged);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_refreshes_the_untagged_filter_menu_status_and_both_overviews() {
    let (app, s) = tag_window(PAGE + 2, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[PAGE].tags.clear();
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
    app.history_loaded((rows, 1));
    s.update_tag_status(HistoryTagStatus::Untagged);
    assert_tag_status(&s, 2, [PAGE + 2, PAGE + 1, 1]);
    s.select_all(true);
    s.tags.field.setStringValue(&NSString::from_str(" 审核 "));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert_tag_status(&s, 2, [PAGE + 2, PAGE + 2, 0]);
    assert!(s.search.borrow().selected().is_empty());
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta", "审核"]);
    assert_eq!(s.tags.filter.items.borrow().last().unwrap(), "3. #审核");
    assert_eq!(s.tags.field.stringValue(), " 审核 ");
    let library = HistoryStats {
        total: PAGE + 2,
        favorites: PAGE / 2 + 1,
        tag_kinds: 3,
        last_7_days: PAGE + 2,
        ..Default::default()
    };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, library));
    assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
    assert_add_hint(&app, &s, Msg::HistoryTagNoMatches);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_rechecks_dates_and_deduplicates_only_after_testing_the_tag() {
    let (app, s) = tag_window(PAGE + 3, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[PAGE].path = rows[0].path.clone();
    rows[PAGE + 1].path = rows[0].path.clone();
    rows[PAGE + 2].created_at = MIDNIGHT - 6 * 86400 - 1;
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
    app.history_loaded((rows.clone(), 1));
    s.update_time_range(HistoryTimeRange::Last7Days);
    s.toggle_selection(0, true);
    s.toggle_selection(PAGE + 2, true);
    s.tags.field.setStringValue(&NSString::from_str("beta"));
    NOW.with(|now| now.set(MIDNIGHT));
    s.apply_tag(true);
    let event = s.tag_event.take().unwrap();
    assert!(matches!(&event, HistoryAction::SetTag { paths, .. } if paths == &[rows[0].path.clone()]));
    app.dispatch_tag(event);
    finish_work();
    deliver(&app, 0);
    rows[PAGE].tags.insert("beta".into());
    rows[PAGE + 1].tags.insert("beta".into());
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryTagAdded), trf(Msg::HistoryTagChangedCount, &[&1]))]);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_freezes_sorted_paths_and_preserves_literal_text_through_reload() {
    let tag = r#"審核 "α" \path\n {0} # %@"#;
    for (sort, order) in [
        (HistorySort::NewestFirst, [0, PAGE, PAGE + 2]),
        (HistorySort::OldestFirst, [0, PAGE + 2, PAGE]),
        (HistorySort::FileName, [PAGE, PAGE + 2, 0]),
    ] {
        set_language(Language::En);
        let (app, s) = tag_window(PAGE + 5, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        rows[0].path = "virtual/z\\name\t\"圖\"\r\n.png".into();
        rows[PAGE].path = "virtual/b/a\u{2028}same.png".into();
        rows[PAGE + 2].path = "virtual/a/a\u{2028}same.png".into();
        rows[PAGE + 4].path = rows[0].path.clone();
        // The first copy already has the tag and must not determine the
        // position of the later copy that still needs it.
        rows[1].path = rows[PAGE + 2].path.clone();
        rows[1].tags.insert(tag.into());
        rows[3].tags.insert(tag.into());
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows.clone(), 1));
        for i in [PAGE + 2, 3, 0, PAGE] {
            s.toggle_selection(i, true);
        }
        choose_sort(&s, sort);
        s.tags.field.setStringValue(&NSString::from_str(&format!("　{tag}  ")));
        s.apply_tag(true);
        let action = s.tag_event.take().unwrap();
        let HistoryAction::SetTag { paths, name, present: true } = &action else { panic!("expected add tag") };
        assert_eq!(paths, &order.map(|i| rows[i].path.clone()), "{sort:?}");
        assert_eq!(name, tag);
        s.select_all(false);
        choose_sort(&s, HistorySort::OldestFirst);
        s.toggle_selection(6, true);
        s.tags.field.setStringValue(&NSString::from_str("next draft"));
        app.dispatch_tag(action);
        finish_work();
        set_language(Language::ZhHant);
        app.relabel_history();
        deliver(&app, 0);
        for i in [0, PAGE, PAGE + 2, PAGE + 4] {
            rows[i].tags.insert(tag.into());
        }
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(saved.items, rows);
        assert_eq!(std::fs::read_to_string(&app.index_path).unwrap(), saved.to_json());
        assert_eq!(*app.history.borrow().snapshot, rows);
        assert_eq!(s.search.borrow().selected(), &HashSet::from([rows[PAGE - 2].path.clone()]));
        assert_eq!(s.tags.field.stringValue(), "next draft");
        assert_eq!(app.notices.take(), [(tr(Msg::HistoryTagAdded), trf(Msg::HistoryTagChangedCount, &[&3]))]);
        let index = s.tags.names.borrow().iter().position(|name| name == tag).unwrap();
        assert_eq!(s.tags.filter.items.borrow()[index + 3], format!("{}. #{tag}", index + 1));
        s.choose_tag(index + 3);
        assert_eq!(s.search.borrow().tag_filter(), Some(tag));
        assert_eq!(s.search.borrow().len(), 6);
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_add_newer_hint_wins_without_losing_a_committed_snapshot() {
    for queued in [false, true] {
        let (app, s) = tag_window(3, false);
        s.select_all(true);
        s.tags.field.setStringValue(&NSString::from_str("later"));
        s.apply_tag(true);
        app.dispatch_tag(s.tag_event.take().unwrap());
        finish_work();
        s.select_all(false);
        s.apply_tag(true);
        let hint = s.tag_event.take().unwrap();
        if queued {
            app.events.borrow_mut().push(UiEvent::History(hint));
            deliver(&app, 0);
            let UiEvent::History(hint) = app.events.borrow_mut().pop().unwrap();
            app.dispatch_tag(hint);
        } else {
            app.dispatch_tag(hint);
            deliver(&app, 0);
        }
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryTagNone)]);
        assert!(app.notices.borrow().is_empty(), "old success superseded the newer hint, queued={queued}");
        assert_eq!(app.history.borrow().snapshot_revision, 2);
        assert_eq!(*s.tags.names.borrow(), ["alpha", "beta", "later"]);
        assert!(s.search.borrow().iter().all(|row| row.tags.contains("later")));
        assert!(WORK.with(|work| work.borrow().is_empty()));
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_add_older_callback_cannot_replace_a_newer_count() {
    let (app, s) = tag_window(3, false);
    s.select_all(true);
    s.tags.field.setStringValue(&NSString::from_str("first"));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    s.toggle_selection(0, false);
    s.tags.field.setStringValue(&NSString::from_str("second"));
    s.apply_tag(true);
    app.dispatch_tag(s.tag_event.take().unwrap());
    finish_work();
    finish_work();
    deliver(&app, 1);
    deliver(&app, 0);
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta", "first", "second"]);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryTagAdded), trf(Msg::HistoryTagChangedCount, &[&2]))]);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_add_reports_committed_count_when_the_window_lags_behind_disk() {
    for already_saved in [1, 2] {
        let (app, s) = tag_window(2, false);
        s.select_all(true);
        let paths = app.history.borrow().snapshot.iter().take(already_saved).map(|r| r.path.clone()).collect();
        app.dispatch_tag(HistoryAction::SetTag { paths, name: "draft".into(), present: true });
        finish_work();
        s.tags.field.setStringValue(&NSString::from_str("draft"));
        s.apply_tag(true);
        app.dispatch_tag(s.tag_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        assert!(app.notices.borrow().is_empty(), "older count replaced a pending tag edit");
        deliver(&app, 0);
        let changed = 2 - already_saved;
        let title = if changed == 0 { Msg::HistoryTagUnchanged } else { Msg::HistoryTagAdded };
        assert_eq!(app.notices.take(), [(tr(title), trf(Msg::HistoryTagChangedCount, &[&changed]))]);
        assert_eq!(app.history.borrow().snapshot_revision, if changed == 0 { 2 } else { 3 });
        assert!(s.search.borrow().iter().all(|row| row.tags.contains("draft")));
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_edits_keep_the_literal_source_from_filter_to_disk() {
    for destination in [None, Some("done")] {
        let (app, s) = tag_window(PAGE + 2, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        // The imported name and its trimmed spelling belong to different
        // captures, and one capture has both.
        rows[0].tags.insert(" alpha ".into());
        rows[PAGE].tags.insert(" alpha ".into());
        rows[PAGE].tags.insert("Alpha".into());
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows.clone(), 1));
        s.choose_tag(3);
        assert_eq!(s.tags.field.stringValue(), " alpha ");
        assert_eq!(s.search.borrow().tag_filter(), Some(" alpha "));
        assert_eq!(s.search.borrow().len(), 2);
        s.select_all(true);
        let edit = checked_tag_edit(&s, destination);
        let (paths, source) = match &edit {
            HistoryAction::SetTag { paths, name, present: false } => (paths, name),
            HistoryAction::ReplaceTag { paths, from, .. } => (paths, from),
            _ => panic!("expected an edit of the selected tag"),
        };
        assert_eq!(source, " alpha ");
        assert_eq!(paths, &[rows[0].path.clone(), rows[PAGE].path.clone()]);
        app.dispatch_tag(edit);
        finish_work();
        deliver(&app, 0);
        for i in [0, PAGE] {
            rows[i].tags.remove(" alpha ");
            if let Some(to) = destination {
                rows[i].tags.insert(to.into());
            }
        }
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
        assert_eq!(s.search.borrow().tag_filter(), Some(" alpha "));
        assert!(s.search.borrow().is_empty());
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_remove_never_retargets_a_disappeared_combo_entry() {
    let (app, s) = tag_window(4, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[1].tags.insert(" alpha ".into());
    app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
    app.history_loaded((rows.clone(), 1));
    s.select_all(true);
    s.tags.field.setStringValue(&NSString::from_str(" alpha "));
    app.dispatch_tag(checked_tag_edit(&s, None));
    finish_work();
    deliver(&app, 0);
    rows[1].tags.remove(" alpha ");
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
    assert_eq!(s.tags.field.stringValue(), "");
    assert_edit_hint(&app, &s, Msg::HistoryTagEditEmpty);
    // A delayed request captured before the first callback must also be safe.
    for to in [None, Some("done")] {
        let paths = vec![rows[1].path.clone()];
        let old = match to {
            None => HistoryAction::SetTag { paths, name: " alpha ".into(), present: false },
            Some(to) => HistoryAction::ReplaceTag { paths, from: " alpha ".into(), to: to.into() },
        };
        app.dispatch_tag(old);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.history.borrow().snapshot_revision, 2);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
    }
    finish_tag_test(&app);
}

#[test]
fn tag_batch_edits_explain_four_empty_states_without_writes_in_all_languages() {
    let (app, s) = tag_window(PAGE + 3, false);
    let before = app.history.borrow().snapshot.clone();
    let json = app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().to_json();
    std::fs::write(&app.index_path, &json).unwrap();
    #[cfg(unix)]
    let original = std::fs::metadata(&app.index_path).unwrap();
    s.loading.set(true);
    s.update_selection_summary(&s.search.borrow());
    assert!(!s.tags.remove.enabled.get() && !s.tags.replace.enabled.get());
    s.apply_tag(false);
    s.replace_tag();
    assert!(s.tag_event.borrow().is_none());
    s.loading.set(false);
    for lang in Language::ALL {
        set_language(lang);
        s.show_all_captures();
        app.relabel_history();
        s.select_all(false);
        s.tags.field.setStringValue(&NSString::from_str("alpha"));
        assert_edit_hint(&app, &s, Msg::HistoryTagEditNone);
        s.toggle_selection(1, true);
        s.toggle_selection(PAGE + 1, true);
        s.tags.field.setStringValue(&NSString::from_str("　\t  "));
        assert_edit_hint(&app, &s, Msg::HistoryTagEditEmpty);
        s.tags.field.setStringValue(&NSString::from_str("Alpha"));
        assert_edit_hint(&app, &s, Msg::HistoryTagNotPresent);
        s.update_query("synthetic-no-matches");
        assert_edit_hint(&app, &s, Msg::HistoryTagEditNoMatches);
        let hints = [
            Msg::HistoryTagEditNone,
            Msg::HistoryTagEditEmpty,
            Msg::HistoryTagNotPresent,
            Msg::HistoryTagEditNoMatches,
        ];
        assert_eq!(hints.map(tr).into_iter().collect::<HashSet<_>>().len(), hints.len());
    }
    assert!(app.notices.borrow().is_empty());
    assert!(Rc::ptr_eq(&before, &app.history.borrow().snapshot));
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert_eq!(app.history.borrow().index.lock().unwrap().revision, 1);
    assert_eq!(std::fs::read_to_string(&app.index_path).unwrap(), json);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(std::fs::metadata(&app.index_path).unwrap().ino(), original.ino());
    }
    finish_tag_test(&app);
}

fn checked_tag_edit(s: &Rc<State>, replacement: Option<&str>) -> HistoryAction {
    if let Some(to) = replacement {
        s.tags.replacement.replace(Some(to.into()));
        s.replace_tag();
    } else {
        s.apply_tag(false);
    }
    s.tag_event.take().expect("batch tag edit")
}

#[test]
fn tag_batch_edits_freeze_only_matching_checked_paths_in_filtered_display_order() {
    for (replacement, title) in [(None, Msg::HistoryTagRemoved), (Some(" review "), Msg::HistoryTagReplaced)] {
        for lang in Language::ALL {
            set_language(lang);
            let (app, s) = tag_window(4 * PAGE + 11, false);
            let mut rows = (*app.history.borrow().snapshot).clone();
            for (i, row) in rows.iter_mut().enumerate() {
                row.path = format!("virtual/{i:03}.png").into();
                row.tags.clear();
                if i % 10 != 0 {
                    row.tags.insert("Review".into());
                }
                if i % 10 == 0 || i % 14 == 0 {
                    row.tags.insert("review".into());
                }
                if i % 13 == 0 {
                    row.tags.insert("keep".into());
                }
            }
            app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
            app.history_loaded((rows.clone(), 1));
            s.search.borrow_mut().set_favorites_only(true);
            s.rebuild();
            s.select_all(true);
            s.toggle_selection(3, false);
            s.toggle_selection(PAGE + 1, false);
            choose_sort(&s, HistorySort::OldestFirst);
            assert_eq!(s.limit.get(), PAGE);
            assert_eq!(s.search.borrow().len(), 2 * PAGE + 6);
            let mut expected = Vec::new();
            for (i, row) in rows.iter_mut().enumerate().rev() {
                if i % 2 != 0 || i == 6 || i == 2 * PAGE + 2 || i % 10 == 0 {
                    continue;
                }
                expected.push(row.path.clone());
                row.tags.remove("Review");
                if replacement.is_some() {
                    row.tags.insert("review".into());
                }
            }
            assert!(expected.len() > PAGE);
            s.tags.field.setStringValue(&NSString::from_str("　Review "));
            let action = checked_tag_edit(&s, replacement);
            match &action {
                HistoryAction::SetTag { paths, name, present: false } if replacement.is_none() => {
                    assert_eq!(name, "Review");
                    assert_eq!(paths, &expected);
                }
                HistoryAction::ReplaceTag { paths, from, to } if replacement.is_some() => {
                    assert_eq!((from.as_str(), to.as_str()), ("Review", "review"));
                    assert_eq!(*s.tags.replacement_sources.borrow(), ["Review"]);
                    assert_eq!(paths, &expected);
                }
                _ => panic!("wrong tag action"),
            }
            s.select_all(false);
            s.tags.field.setStringValue(&NSString::from_str("later draft"));
            app.dispatch_tag(action);
            assert_eq!(app.history.borrow().pending_preferences, 1);
            finish_work();
            assert_eq!(app.history.borrow().snapshot_revision, 1);
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
            deliver(&app, 0);
            assert_eq!(app.history.borrow().snapshot_revision, 2);
            assert_eq!(*app.history.borrow().snapshot, rows);
            assert_eq!(s.tags.field.stringValue(), "later draft");
            assert_eq!(app.notices.take(), [(tr(title), trf(Msg::HistoryTagChangedCount, &[&expected.len()]))]);
            s.choose_tag(3);
            assert_eq!(s.search.borrow().tag_filter(), Some("Review"));
            assert_eq!(s.search.borrow().len(), 2);
            finish_tag_test(&app);
        }
    }
}

#[test]
fn tag_batch_remove_recounts_tagged_hits_menu_selection_and_both_overviews() {
    let (app, s) = tag_window(PAGE + 4, false);
    s.update_tag_status(HistoryTagStatus::Tagged);
    s.select_all(true);
    s.tags.field.setStringValue(&NSString::from_str("alpha"));
    app.dispatch_tag(checked_tag_edit(&s, None));
    finish_work();
    deliver(&app, 0);
    assert_tag_status(&s, 1, [PAGE + 4, 2, PAGE + 2]);
    assert_eq!(s.search.borrow().selected().len(), 2);
    assert_eq!(*s.tags.names.borrow(), ["beta"]);
    assert_eq!(*s.tags.field.items.borrow(), ["beta"]);
    let library = HistoryStats {
        total: PAGE + 4,
        favorites: PAGE / 2 + 2,
        tag_kinds: 1,
        last_7_days: PAGE + 4,
        ..Default::default()
    };
    let filtered = HistoryStats { total: 2, favorites: 1, tag_kinds: 1, last_7_days: 2, ..Default::default() };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, library));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, filtered));
    assert_edit_hint(&app, &s, Msg::HistoryTagNotPresent);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_replace_keeps_the_active_source_filter_when_its_last_match_leaves() {
    let (app, s) = tag_window(PAGE + 3, false);
    s.choose_tag(3);
    s.select_all(true);
    assert_eq!(s.search.borrow().selected().len(), PAGE + 2);
    app.dispatch_tag(checked_tag_edit(&s, Some("beta")));
    finish_work();
    deliver(&app, 0);
    assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
    assert!(s.search.borrow().selected().is_empty());
    assert_eq!(s.tags.filter.selected.get(), 3);
    assert_eq!(*s.tags.names.borrow(), ["alpha", "beta"]);
    assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
    let library = HistoryStats {
        total: PAGE + 3,
        favorites: PAGE / 2 + 2,
        tag_kinds: 1,
        last_7_days: PAGE + 3,
        ..Default::default()
    };
    assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, library));
    s.choose_tag(0);
    assert_eq!(*s.tags.names.borrow(), ["beta"]);
    s.choose_tag(3);
    assert_eq!(s.search.borrow().tag_filter(), Some("beta"));
    assert_tag_status(&s, 0, [PAGE + 3, PAGE + 3, 0]);
    finish_tag_test(&app);
}

#[test]
fn tag_batch_edits_recheck_relative_dates_and_deduplicate_after_matching() {
    for replacement in [None, Some("updated")] {
        NOW.with(|now| now.set(MIDNIGHT - 1));
        let (app, s) = tag_window(PAGE + 3, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        // The first occurrence lacks alpha. The later two have it.
        rows[PAGE].path = rows[0].path.clone();
        rows[PAGE + 1].path = rows[0].path.clone();
        rows[PAGE + 2].created_at = MIDNIGHT - 6 * 86400 - 1;
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows.clone(), 1));
        s.update_time_range(HistoryTimeRange::Last7Days);
        for i in [0, 2, PAGE + 2] {
            s.toggle_selection(i, true);
        }
        assert_eq!(s.search.borrow().selected().len(), 3);
        s.tags.field.setStringValue(&NSString::from_str("alpha"));
        NOW.with(|now| now.set(MIDNIGHT));
        let action = checked_tag_edit(&s, replacement);
        let paths = match &action {
            HistoryAction::SetTag { paths, .. } | HistoryAction::ReplaceTag { paths, .. } => paths,
            _ => panic!("expected two eligible paths"),
        };
        assert_eq!(paths, &[rows[2].path.clone(), rows[0].path.clone()]);
        app.dispatch_tag(action);
        finish_work();
        deliver(&app, 0);
        for i in [2, PAGE, PAGE + 1] {
            rows[i].tags.remove("alpha");
            if let Some(to) = replacement {
                rows[i].tags.insert(to.into());
            }
        }
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
        assert_eq!(app.notices.borrow()[0].1, trf(Msg::HistoryTagChangedCount, &[&2]));
        finish_tag_test(&app);
    }
}

#[test]
fn tag_batch_edits_report_only_committed_changes_and_supersede_queued_feedback() {
    for (replacement, success) in [(None, Msg::HistoryTagRemoved), (Some("delta"), Msg::HistoryTagReplaced)] {
        for removed in [1, 3] {
            let (app, s) = tag_window(4, false);
            s.select_all(true);
            s.tags.field.setStringValue(&NSString::from_str("alpha"));
            let paths =
                app.history.borrow().snapshot.iter().skip(1).take(removed).map(|row| row.path.clone()).collect();
            app.dispatch_tag(HistoryAction::SetTag { paths, name: "alpha".into(), present: false });
            finish_work();
            // The first save is durable but the window still shows all three.
            let action = checked_tag_edit(&s, replacement);
            app.events.borrow_mut().push(UiEvent::History(action));
            deliver(&app, 0);
            assert!(app.notices.borrow().is_empty());
            assert_eq!(app.history.borrow().snapshot_revision, 2);
            let UiEvent::History(action) = app.events.borrow_mut().pop().unwrap();
            app.dispatch_tag(action);
            finish_work();
            deliver(&app, 0);
            let changed = 3 - removed;
            let title = if changed == 0 { Msg::HistoryTagNotPresent } else { success };
            assert_eq!(app.notices.take(), [(tr(title), trf(Msg::HistoryTagChangedCount, &[&changed]))]);
            assert_eq!(app.history.borrow().snapshot_revision, if changed == 0 { 2 } else { 3 });
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items, *app.history.borrow().snapshot);
            for (i, row) in saved.items.iter().enumerate() {
                assert!(!row.tags.contains("alpha"));
                assert_eq!(row.tags.contains("delta"), replacement.is_some() && i > removed);
            }
            finish_tag_test(&app);
        }
    }
}

#[test]
fn tag_batch_replace_validates_the_destination_and_allows_cancellation() {
    for invalid in ["", "　\t", " alpha ", "bad\nname"] {
        assert_eq!(replacement_name("alpha", invalid), Err(Msg::HistoryTagInvalid));
    }
    assert_eq!(replacement_name("alpha", " Alpha "), Ok("Alpha"));
    let (app, s) = tag_window(4, false);
    s.select_all(true);
    s.tags.field.setStringValue(&NSString::from_str("alpha"));
    s.replace_tag();
    assert_eq!(*s.tags.replacement_sources.borrow(), ["alpha"]);
    assert!(s.tag_event.borrow().is_none());
    assert_eq!(s.search.borrow().selected().len(), 4);
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert!(!app.index_path.exists());
    finish_tag_test(&app);
}

#[test]
fn tag_batch_edits_keep_checks_and_view_intact_on_write_failure() {
    let (app, s) = tag_window(PAGE + 3, true);
    s.choose_tag(3);
    s.select_all(true);
    let before = app.history.borrow().snapshot.clone();
    let checks = s.search.borrow().selected().clone();
    let overview = || (s.overview_library.stringValue(), s.overview_filtered.stringValue());
    let counts = overview();
    for replacement in [None, Some("beta")] {
        app.dispatch_tag(checked_tag_edit(&s, replacement));
        finish_work();
        deliver(&app, 0);
        let h = app.history.borrow();
        assert!(Rc::ptr_eq(&before, &h.snapshot));
        assert_eq!(h.snapshot_revision, 1);
        let index = h.index.lock().unwrap();
        assert_eq!(index.revision, 1);
        assert_eq!(index.index.as_ref().unwrap().items, *before);
        assert_eq!(s.search.borrow().selected(), &checks);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        assert_eq!(overview(), counts);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryTagFailed)]);
        assert!(app.notices.borrow().is_empty());
    }
    finish_tag_test(&app);
}

#[test]
fn tag_batch_edits_refresh_an_offscreen_tag_without_rebuilding_page_one() {
    for replacement in [None, Some("new")] {
        let (app, s) = tag_window(PAGE + 1, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        for row in &mut rows[..PAGE] {
            row.tags = ["beta".to_owned()].into_iter().collect();
        }
        app.history.borrow().index.lock().unwrap().index.as_mut().unwrap().items = rows.clone();
        app.history_loaded((rows, 1));
        s.toggle_selection(PAGE, true);
        s.tags.field.setStringValue(&NSString::from_str("alpha"));
        let redraws = s.redraws.get();
        app.dispatch_tag(checked_tag_edit(&s, replacement));
        finish_work();
        deliver(&app, 0);
        assert_eq!(s.redraws.get(), redraws);
        let extra = usize::from(replacement.is_some());
        assert_tag_status(&s, 0, [PAGE + 1, PAGE + extra, 1 - extra]);
        let expected = ["beta"].into_iter().chain(replacement).collect::<Vec<_>>();
        assert_eq!(*s.tags.names.borrow(), expected);
        assert_eq!(*s.tags.field.items.borrow(), expected);
        let stats = HistoryStats {
            total: PAGE + 1,
            favorites: PAGE / 2 + 1,
            tag_kinds: 1 + extra,
            last_7_days: PAGE + 1,
            ..Default::default()
        };
        assert_eq!(s.overview_library.stringValue(), State::overview_line(Msg::HistoryOverviewLibrary, stats));
        assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
        finish_tag_test(&app);
    }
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
    assert!(s.tags.add.enabled.get() && s.tags.remove.enabled.get() && s.tags.replace.enabled.get());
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
        assert!(s.tags.add.enabled.get() && s.tags.remove.enabled.get() && s.tags.replace.enabled.get());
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
