// Run through test_history_overview.sh, which appends the actual window and app methods.
#![allow(non_snake_case)]

use lumora_core::history::{
    self, FileMeta, Filter, HistoryItem, HistoryOverview, HistorySearch, HistoryStats, HistoryTimeRange, ItemKind,
};
use lumora_core::i18n::{language, set_language, tr, trf, Language, Msg};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

const MIDNIGHT: u64 = 100 * 86400;
type Work = Box<dyn FnOnce() + Send>;
type Main = Box<dyn FnOnce(&Rc<App>) + Send>;
thread_local! {
    static NOW: Cell<u64> = Cell::new(MIDNIGHT - 1);
    static CLOCK_READS: Cell<usize> = Cell::new(0);
    static TIMER: RefCell<Option<Box<dyn FnMut() -> bool>>> = RefCell::new(None);
    static WORK: RefCell<Vec<Work>> = RefCell::new(Vec::new());
    static MAIN: RefCell<Vec<Main>> = RefCell::new(Vec::new());
    static FAIL_WRITE: Cell<bool> = Cell::new(false);
    static WRITES: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

fn local_clock() -> (u64, impl Fn(u64) -> u64) {
    CLOCK_READS.with(|n| n.set(n.get() + 1));
    (NOW.with(Cell::get), |t| t - t % 86400)
}
mod util {
    pub fn schedule_timer(delay: f64, repeats: bool, callback: impl FnMut() -> bool + 'static) {
        assert_eq!(delay, 60.0);
        assert!(repeats);
        super::TIMER.with(|t| t.replace(Some(Box::new(callback))));
    }
}
fn tick() -> bool {
    TIMER.with(|t| t.borrow_mut().as_mut().unwrap()())
}

struct NSString(String);
impl AsRef<str> for NSString {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl NSString {
    fn from_str(text: &str) -> Self {
        Self(text.into())
    }
}
#[derive(Default)]
struct Control {
    title: RefCell<String>,
    help: RefCell<String>,
    tip: RefCell<String>,
    enabled: Cell<bool>,
    hidden: Cell<bool>,
    items: RefCell<Vec<String>>,
    selected: Cell<isize>,
}
impl Control {
    fn setTitle(&self, s: &NSString) {
        self.title.replace(s.0.clone());
    }
    fn setStringValue(&self, s: &impl AsRef<str>) {
        self.title.replace(s.as_ref().to_owned());
    }
    fn setToolTip(&self, s: Option<&NSString>) {
        self.tip.replace(s.unwrap().0.clone());
    }
    fn setAccessibilityHelp(&self, s: Option<&NSString>) {
        self.help.replace(s.unwrap().0.clone());
    }
    fn setEnabled(&self, enabled: bool) {
        self.enabled.set(enabled);
    }
    fn setHidden(&self, hidden: bool) {
        self.hidden.set(hidden);
    }
    fn firstResponder(&self) -> Option<Responder> {
        None
    }
}
struct NSWindow;
struct Responder;
impl Responder {
    fn downcast_ref<T>(&self) -> Option<&T> {
        None
    }
}

enum UiEvent {
    History(HistoryAction),
}
#[derive(Default)]
struct State {
    mtm: (),
    search: RefCell<HistorySearch>,
    limit: Cell<usize>,
    loading: Cell<bool>,
    expired: Cell<(usize, u64)>,
    duplicates: Control,
    search_field: Control,
    type_filter: Control,
    time_range: Control,
    favorites_only: Control,
    text_only: Control,
    saved_filters: SavedFilterControls,
    window: Control,
    selection_bar: Control,
    overview_bar: Control,
    overview_library: Control,
    overview_filtered: Control,
    overview_copy: Control,
    selection_label: Control,
    select_all: Control,
    favorite_selected: Control,
    tags: TagControls,
    tag_event: RefCell<Option<HistoryAction>>,
    copy_list: Control,
    ocr_copy_selected: Control,
    ocr_export_selected: Control,
    ocr_export_busy: Cell<bool>,
    export_selected: Control,
    trash_selected: Control,
    copied: Cell<Option<HistoryOverview>>,
    clicked: Cell<Language>,
    list: RefCell<Option<history::FavoriteList>>,
    ocr: RefCell<Option<HashSet<PathBuf>>>,
    focus: Cell<Option<usize>>,
    redraws: Cell<usize>,
}
impl State {
    fn update_layout(&self) {}
    fn update_banner(&self) {}
    fn relayout_if_needed(&self) {}
    fn focused_index(&self) -> Option<usize> {
        self.focus.get()
    }
    fn rebuild_grid(&self, focus: Option<usize>) {
        self.redraws.set(self.redraws.get() + 1);
        self.focus.set(focus);
        self.update_selection_controls(&self.search.borrow());
    }
    fn emit(&self, action: HistoryAction) {
        match action {
            HistoryAction::CopyOverview(counts, lang) => {
                self.clicked.set(lang);
                self.copied.set(Some(counts));
            }
            HistoryAction::CopyFavoriteList(list, lang) => {
                self.clicked.set(lang);
                *self.list.borrow_mut() = Some(list);
            }
            HistoryAction::CopyOcrMarkdown(paths) => *self.ocr.borrow_mut() = Some(paths),
            HistoryAction::SetTag { .. } | HistoryAction::DeleteTag { .. } => {
                *self.tag_event.borrow_mut() = Some(action)
            }
            _ => panic!("unexpected history event"),
        }
    }
}
struct HistoryWindow {
    state: Rc<State>,
}

fn rows(times: &[u64]) -> Vec<HistoryItem> {
    times
        .iter()
        .map(|&created| {
            HistoryItem::new(
                format!("virtual/{created}.png").into(),
                ItemKind::Screenshot,
                FileMeta { created, ..Default::default() },
            )
        })
        .collect()
}

fn window(range: HistoryTimeRange, times: &[u64]) -> Rc<State> {
    let mut search = HistorySearch::new(Rc::new(rows(times)), Filter::All, "");
    let (now, day) = local_clock();
    search.set_time_range(range, now, day);
    search.set_all_selected(true);
    let state = Rc::new(State { search: RefCell::new(search), limit: Cell::new(PAGE), ..Default::default() });
    for range in HistoryTimeRange::ALL {
        state.time_range.addItemWithTitle(&NSString::from_str(tr(range.msg())));
    }
    state.tags.relabel(&state.search.borrow());
    state.refresh_overview();
    state
}

#[test]
fn today_expires_between_display_and_click() {
    let state = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
    assert!(state.overview_copy.enabled.get());
    NOW.with(|n| n.set(MIDNIGHT));
    state.copy_overview();
    assert_eq!(state.copied.get(), None);
    assert_eq!(state.redraws.get(), 1);
    assert!(state.search.borrow().selected().is_empty());
    assert!(!state.overview_copy.enabled.get());
    assert_eq!(*state.overview_filtered.title.borrow(), tr(Msg::HistoryOverviewNoResults));
}

#[test]
fn list_copy_does_not_use_yesterdays_selection_before_the_timer_ticks() {
    let state = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
    NOW.with(|n| n.set(MIDNIGHT));
    state.copy_favorite_list();
    assert!(state.list.borrow().is_none());
    assert!(!state.copy_list.enabled.get());
    assert!(state.search.borrow().selected().is_empty());
}

#[test]
fn ocr_copy_only_keeps_selected_paths_that_still_match_before_the_timer_ticks() {
    let state = window(HistoryTimeRange::Last7Days, &[MIDNIGHT - 1, MIDNIGHT - 7 * 86400]);
    NOW.with(|n| n.set(MIDNIGHT));
    state.ocr_selection_action(HistoryAction::CopyOcrMarkdown);
    let remaining = state.search.borrow().get(0).unwrap().path.clone();
    assert_eq!(state.ocr.take().unwrap(), HashSet::from([remaining]));
    assert!(state.ocr_copy_selected.enabled.get());
}

#[test]
fn idle_rollover_preserves_focus_and_selection_by_path() {
    let state = window(HistoryTimeRange::Last7Days, &[MIDNIGHT, MIDNIGHT - 1, MIDNIGHT - 7 * 86400]);
    state.focus.set(Some(0));
    state.watch_clock();
    assert!(tick());
    assert_eq!(state.redraws.get(), 0);
    NOW.with(|n| n.set(MIDNIGHT));
    assert!(tick());
    assert_eq!(state.focus.get(), Some(1));
    assert_eq!(state.search.borrow().selected().len(), 1);
    state.copy_overview();
    assert_eq!(state.copied.get().unwrap().filtered.total, 2);
    assert_eq!(state.redraws.get(), 1);
    drop(state);
    assert!(!tick());
}

#[test]
fn same_day_tick_tracks_both_directions_of_the_clock() {
    NOW.with(|n| n.set(MIDNIGHT));
    let state = window(HistoryTimeRange::Today, &[MIDNIGHT + 60]);
    assert!(!state.overview_copy.enabled.get());
    state.watch_clock();
    NOW.with(|n| n.set(MIDNIGHT + 60));
    assert!(tick());
    assert!(state.overview_copy.enabled.get());
    assert_eq!(state.search.borrow().len(), 1);
    state.search.borrow_mut().set_all_selected(true);
    NOW.with(|n| n.set(MIDNIGHT + 30));
    assert!(tick());
    assert!(state.search.borrow().selected().is_empty());
    assert!(state.selection_bar.hidden.get());
    assert_eq!(state.redraws.get(), 2);
}

#[test]
fn rollover_tick_uses_one_clock_sample_for_both_scopes_and_hits() {
    let state = window(HistoryTimeRange::Today, &[MIDNIGHT, MIDNIGHT - 1]);
    state.watch_clock();
    NOW.with(|n| n.set(MIDNIGHT));
    CLOCK_READS.with(|n| n.set(0));
    assert!(tick());
    assert_eq!(CLOCK_READS.with(Cell::get), 1);
    assert_eq!(state.search.borrow().get(0).unwrap().created_at, MIDNIGHT);
    assert_eq!(state.redraws.get(), 1);
}

#[test]
fn manual_range_change_uses_one_clock_and_resets_pagination() {
    let state = window(HistoryTimeRange::All, &[MIDNIGHT, MIDNIGHT - 1]);
    state.limit.set(PAGE * 2);
    NOW.with(|n| n.set(MIDNIGHT));
    CLOCK_READS.with(|n| n.set(0));
    state.update_time_range(HistoryTimeRange::Today);
    assert_eq!(CLOCK_READS.with(Cell::get), 1);
    assert_eq!(state.limit.get(), PAGE);
    assert_eq!(state.search.borrow().selected().len(), 1);
    assert_eq!(state.search.borrow().get(0).unwrap().created_at, MIDNIGHT);
    let stats = HistoryStats { total: 1, last_7_days: 1, ..HistoryStats::default() };
    assert_eq!(*state.overview_filtered.title.borrow(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
}

#[test]
fn all_time_rollover_refreshes_recent_counts_without_rebuilding_the_grid() {
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 7 * 86400]);
    let old = state.overview_library.title.borrow().clone();
    state.watch_clock();
    NOW.with(|n| n.set(MIDNIGHT));
    assert!(tick());
    assert_ne!(*state.overview_library.title.borrow(), old);
    let stats = HistoryStats { total: 1, ..HistoryStats::default() };
    assert_eq!(*state.overview_library.title.borrow(), State::overview_line(Msg::HistoryOverviewLibrary, stats));
    assert_eq!(*state.overview_filtered.title.borrow(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
    assert_eq!(state.search.borrow().selected().len(), 1);
    assert_eq!(state.redraws.get(), 0);
}

#[test]
fn empty_library_and_loading_relabel_without_enabling_copy() {
    let state = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: state.clone() };
    state.loading.set(true);
    w.relabel();
    assert!(state.overview_bar.hidden.get());
    w.set_snapshot(Rc::new(vec![]), 0, 30);
    assert!(!state.overview_bar.hidden.get());
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        assert_eq!(*state.overview_library.title.borrow(), tr(Msg::HistoryOverviewNoLibrary));
        assert!(state.overview_filtered.title.borrow().is_empty());
        assert_eq!(*state.overview_copy.help.borrow(), tr(Msg::HistoryOverviewNoLibrary));
        assert!(!state.overview_copy.enabled.get());
        state.copy_overview();
        assert!(state.copied.get().is_none());
    }
}

#[test]
fn replacing_a_snapshot_keeps_paths_that_match_at_delivery_time() {
    let state = window(HistoryTimeRange::Last7Days, &[MIDNIGHT - 1]);
    let w = HistoryWindow { state: state.clone() };
    let mut data = rows(&[MIDNIGHT - 1]);
    // The same path has been updated after the last refresh. It matches
    // both before and after delivery, but not under the old upper bound.
    data[0].created_at = MIDNIGHT;
    data[0].favorite = true;
    NOW.with(|n| n.set(MIDNIGHT));
    w.set_snapshot(Rc::new(data), 0, 30);
    assert_eq!(state.search.borrow().selected().len(), 1);
    assert!(state.copy_list.enabled.get());
    state.copy_overview();
    assert_eq!(state.copied.get().unwrap().filtered.favorites, 1);
}

#[test]
fn equal_count_replacement_updates_both_lines_and_clears_hidden_selection() {
    let state = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
    let w = HistoryWindow { state: state.clone() };
    let mut data = rows(&[MIDNIGHT, MIDNIGHT - 1]);
    data[0].favorite = true;
    data[0].tags.insert("shared".into());
    data[1].tags.insert("shared".into());
    data[0].ocr_text = Some("indexed".into());
    NOW.with(|n| n.set(MIDNIGHT));
    w.set_snapshot(Rc::new(data), 0, 30);
    let filtered = HistoryStats { total: 1, favorites: 1, ocr_text: 1, tag_kinds: 1, last_7_days: 1 };
    let library = HistoryStats { total: 2, last_7_days: 2, ..filtered };
    assert_eq!(*state.overview_library.title.borrow(), State::overview_line(Msg::HistoryOverviewLibrary, library));
    assert_eq!(*state.overview_filtered.title.borrow(), State::overview_line(Msg::HistoryOverviewFiltered, filtered));
    assert_eq!(state.redraws.get(), 1);
    assert!(state.search.borrow().selected().is_empty());
    assert!(!state.copy_list.enabled.get());
    state.copy_overview();
    assert_eq!(state.copied.get(), Some(HistoryOverview { library, filtered }));
}

#[test]
fn reusing_the_first_page_still_publishes_offscreen_changes() {
    let times: Vec<_> = (1..=121).map(|i| MIDNIGHT - i).collect();
    let state = window(HistoryTimeRange::All, &times);
    let w = HistoryWindow { state: state.clone() };
    let mut data = rows(&times);
    data[120].favorite = true;
    data[120].tags.insert("tag".into());
    data[120].ocr_text = Some("text".into());
    w.set_snapshot(Rc::new(data), 0, 30);
    let stats = HistoryStats { total: 121, favorites: 1, ocr_text: 1, tag_kinds: 1, last_7_days: 121 };
    assert_eq!(state.redraws.get(), 0);
    assert_eq!(*state.overview_filtered.title.borrow(), State::overview_line(Msg::HistoryOverviewFiltered, stats));
    state.copy_overview();
    assert_eq!(state.copied.get(), Some(HistoryOverview { library: stats, filtered: stats }));
}

#[derive(Default)]
struct History {
    index: SharedIndex,
    snapshot_revision: u64,
    pending_preferences: usize,
    editing_library_tag: bool,
    deferred_snapshot: Option<(Vec<HistoryItem>, u64)>,
    window: Option<HistoryWindow>,
    copy_request: u64,
    ocr_export_request: u64,
    generation: AtomicU64,
    snapshot: Rc<Vec<HistoryItem>>,
}
#[derive(Default)]
struct App {
    settings: RefCell<Settings>,
    index_path: PathBuf,
    history: RefCell<History>,
    events: RefCell<Vec<UiEvent>>,
    warnings: RefCell<Vec<&'static str>>,
    notices: RefCell<Vec<(&'static str, String)>>,
}
enum Notice {
    Success(Msg),
    Warning(Msg),
    Error(Msg),
}
impl App {
    fn notify(&self, notice: Notice, detail: Option<String>) {
        match notice {
            Notice::Success(msg) => self.notices.borrow_mut().push((tr(msg), detail.unwrap_or_default())),
            Notice::Warning(msg) | Notice::Error(msg) => self.warnings.borrow_mut().push(tr(msg)),
        }
    }
}
mod lumora_capture {
    pub mod clipboard {
        use super::super::{FAIL_WRITE, WRITES};
        pub fn change_count() -> usize {
            WRITES.with(|w| w.borrow().len())
        }
        pub fn copy_text(text: &str) -> bool {
            if FAIL_WRITE.with(|f| f.get()) {
                return false;
            }
            WRITES.with(|w| w.borrow_mut().push(text.into()));
            true
        }
    }
}
struct Queue;
fn user_initiated() -> Queue {
    Queue
}
impl Queue {
    fn exec_async(&self, work: impl FnOnce() + Send + 'static) {
        WORK.with(|w| w.borrow_mut().push(Box::new(work)));
    }
}
fn on_main(callback: impl FnOnce(&Rc<App>) + Send + 'static) {
    MAIN.with(|m| m.borrow_mut().push(Box::new(callback)));
}
fn finish_work() {
    WORK.with(|w| w.borrow_mut().pop().unwrap())();
}
fn deliver(app: &Rc<App>, index: usize) {
    MAIN.with(|m| m.borrow_mut().remove(index))(app);
}

#[test]
fn relabel_open_window_before_next_scan_including_no_results() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    app.history.borrow_mut().window = Some(HistoryWindow { state: state.clone() });
    for lang in [Language::En, Language::ZhHans, Language::ZhHant, Language::En] {
        set_language(lang);
        for query in ["", "missing"] {
            state.search.borrow_mut().set_query(query);
            state.search.borrow_mut().set_all_selected(true);
            state.ocr_export_busy.set(true);
            let before = state.redraws.get();
            app.relabel_history();
            assert_eq!(state.redraws.get(), before + 1);
            let button = &state.overview_copy;
            let help = tr(if query.is_empty() { Msg::HistoryOverviewCopyHelp } else { Msg::HistoryOverviewCopyNone });
            assert_eq!(*button.title.borrow(), tr(Msg::HistoryOverviewCopy));
            assert_eq!(*button.tip.borrow(), help);
            assert_eq!(*button.help.borrow(), help);
            assert_eq!(button.enabled.get(), query.is_empty());
            for (action, title, help, empty) in [
                (&state.copy_list, Msg::HistoryCopyList, Msg::HistoryCopyListHelp, Msg::HistoryCopyListNone),
                (&state.ocr_copy_selected, Msg::HistoryCopyOcr, Msg::HistoryCopyOcrHelp, Msg::HistoryOcrNone),
                (&state.ocr_export_selected, Msg::HistoryExportOcr, Msg::HistoryOcrHelp, Msg::HistoryOcrNone),
            ] {
                let expected = tr(if query.is_empty() { help } else { empty });
                assert_eq!(*action.title.borrow(), tr(title));
                assert_eq!(*action.tip.borrow(), expected);
                assert_eq!(*action.help.borrow(), expected);
            }
            assert_eq!(state.copy_list.enabled.get(), query.is_empty());
            assert_eq!(state.ocr_copy_selected.enabled.get(), query.is_empty());
            assert!(!state.ocr_export_selected.enabled.get());
            assert_eq!(*state.export_selected.title.borrow(), tr(Msg::HistoryExport));
            assert_eq!(*state.trash_selected.title.borrow(), tr(Msg::HistoryTrashSelected));
            assert!(state.overview_library.title.borrow().starts_with(tr(Msg::HistoryOverviewLibrary)));
        }
    }
}

#[test]
fn latest_request_wins_in_either_completion_order_and_localizes_feedback_at_delivery() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    state.copy_favorite_list();
    let list = state.list.take().unwrap();
    state.copy_overview();
    let overview = state.copied.get().unwrap();
    for (clicked, worker, delivered) in [
        (Language::En, Language::ZhHant, Language::ZhHans),
        (Language::ZhHans, Language::En, Language::ZhHant),
        (Language::ZhHant, Language::ZhHans, Language::En),
    ] {
        for newest_is_overview in [true, false] {
            for first_completion in [0, 1] {
                // Dispatch, formatting and delivery may all happen after the click.
                let request = |summary| {
                    set_language(clicked);
                    if summary {
                        state.copy_overview();
                        set_language(worker);
                        app.history_copy_overview(state.copied.take().unwrap(), state.clicked.get());
                    } else {
                        state.copy_favorite_list();
                        set_language(worker);
                        app.history_copy_favorite_list(state.list.take().unwrap(), state.clicked.get());
                    }
                };
                request(!newest_is_overview);
                request(newest_is_overview);
                finish_work();
                finish_work();
                set_language(delivered);
                let before = lumora_capture::clipboard::change_count();
                deliver(&app, first_completion);
                deliver(&app, 0);
                let (title, detail, text) = if newest_is_overview {
                    (Msg::HistoryOverviewCopied, overview.summary(delivered), overview.markdown(clicked))
                } else {
                    (Msg::HistoryListCopied, list.summary(delivered), list.markdown(clicked))
                };
                assert_eq!(app.notices.take(), vec![(title.text(delivered), detail)]);
                assert!(app.warnings.borrow().is_empty());
                assert_eq!(lumora_capture::clipboard::change_count(), before + 1);
                WRITES.with(|w| assert_eq!(w.borrow()[before], text));
            }
        }
    }
}

#[test]
fn same_kind_older_worker_finishes_last_only_new_counts_are_written() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1, MIDNIGHT - 2]);
    app.history_copy_overview(state.refresh_overview(), language());
    state.search.borrow_mut().set_query(&format!("{}.png", MIDNIGHT - 1));
    let latest = state.refresh_overview();
    app.history_copy_overview(latest, language());
    finish_work();
    deliver(&app, 0);
    finish_work();
    deliver(&app, 0);
    WRITES.with(|w| assert_eq!(w.take(), vec![latest.markdown(language())]));
    assert_eq!(app.notices.take(), vec![(tr(Msg::HistoryOverviewCopied), latest.summary(language()))]);
    assert!(app.warnings.borrow().is_empty());
}

#[test]
fn clipboard_change_or_close_and_reopen_cancels_pending_writes() {
    let app = Rc::new(App::default());
    for close in [false, true] {
        let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
        app.history.borrow_mut().window = Some(HistoryWindow { state: state.clone() });
        app.history_copy_overview(state.refresh_overview(), language());
        finish_work();
        if close {
            app.history.borrow_mut().close_window();
            app.history.borrow_mut().window = Some(HistoryWindow { state: window(HistoryTimeRange::All, &[]) });
        } else {
            assert!(lumora_capture::clipboard::copy_text("external"));
        }
        deliver(&app, 0);
        WRITES.with(|w| assert_eq!(*w.borrow(), ["external"]));
        assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    }
}

#[test]
fn failed_latest_write_cannot_be_replaced_by_an_older_success() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    app.history_copy_favorite_list(state.search.borrow().favorite_list().unwrap(), language());
    app.history_copy_overview(state.refresh_overview(), language());
    finish_work();
    FAIL_WRITE.with(|f| f.set(true));
    set_language(Language::ZhHant);
    deliver(&app, 0);
    FAIL_WRITE.with(|f| f.set(false));
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), vec![Msg::TextCopyFailed.text(Language::ZhHant)]);
    assert_eq!(lumora_capture::clipboard::change_count(), 0);
    assert!(app.notices.borrow().is_empty());
}

#[test]
fn ocr_and_overview_share_the_same_copy_guard() {
    let app = Rc::new(App::default());
    let mut data = rows(&[MIDNIGHT - 1]);
    data[0].ocr_text = Some("sample".into());
    let paths = HashSet::from([data[0].path.clone()]);
    app.history.borrow_mut().snapshot = Rc::new(data);
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    let overview = state.refresh_overview();
    for latest_is_ocr in [true, false] {
        if latest_is_ocr {
            app.history_copy_overview(overview, language());
            app.history_copy_ocr_markdown(paths.clone());
        } else {
            app.history_copy_ocr_markdown(paths.clone());
            app.history_copy_overview(overview, language());
        }
        finish_work();
        finish_work();
        deliver(&app, 1);
        deliver(&app, 0);
        let notices = app.notices.take();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].0, tr(if latest_is_ocr { Msg::HistoryOcrCopied } else { Msg::HistoryOverviewCopied }));
        assert!(app.warnings.borrow().is_empty());
        WRITES.with(|w| assert_eq!(w.take().len(), 1));
    }
}

#[test]
fn queued_copy_or_close_supersedes_a_callback_before_dispatch() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    let overview = state.refresh_overview();
    let list = state.search.borrow().favorite_list().unwrap();
    for action in [
        HistoryAction::CopyOverview(overview, language()),
        HistoryAction::CopyFavoriteList(list, language()),
        HistoryAction::CopyOcrMarkdown(state.search.borrow().selected().clone()),
        HistoryAction::CopyText("virtual/text.png".into()),
        HistoryAction::Copy("virtual/image.png".into()),
        HistoryAction::Closed,
    ] {
        app.history_copy_overview(overview, language());
        finish_work();
        app.events.borrow_mut().push(UiEvent::History(action));
        deliver(&app, 0);
        app.events.borrow_mut().clear();
        assert_eq!(lumora_capture::clipboard::change_count(), 0);
        assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    }
    app.history_copy_overview(overview, language());
    finish_work();
    app.events.borrow_mut().push(UiEvent::History(HistoryAction::NeedThumbnails(vec![])));
    deliver(&app, 0);
    assert_eq!(lumora_capture::clipboard::change_count(), 1);
}
