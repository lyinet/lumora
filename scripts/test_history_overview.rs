// Run through test_history_overview.sh, which appends the actual window and app methods.
#![allow(non_snake_case)]

use lumora_core::history::{
    self, FileMeta, Filter, HistoryDay, HistoryFilters, HistoryItem, HistoryOcrLength, HistoryOverview, HistorySearch,
    HistorySort, HistoryStats, HistoryStatus, HistoryTagStatus, HistoryTimeRange, ItemKind, OcrPatch,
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

// Exercise the app's date formatter with a simulated UTC−07:00 calendar.
mod objc2_foundation {
    pub struct NSDate(u64);
    pub enum NSCalendarUnit {
        Year,
        Month,
        Day,
    }
    pub struct NSCalendar;
    impl NSDate {
        pub fn dateWithTimeIntervalSince1970(instant: f64) -> Self {
            Self(instant as u64)
        }
    }
    impl NSCalendar {
        pub fn currentCalendar() -> Self {
            Self
        }
        pub fn component_fromDate(&self, unit: NSCalendarUnit, date: &NSDate) -> isize {
            let local = lumora_core::format::format_utc(date.0.saturating_sub(7 * 3600));
            let digits = match unit {
                NSCalendarUnit::Year => &local[..4],
                NSCalendarUnit::Month => &local[5..7],
                NSCalendarUnit::Day => &local[8..10],
            };
            digits.parse().unwrap()
        }
    }
}

fn local_clock() -> (u64, impl Fn(u64) -> HistoryDay) {
    CLOCK_READS.with(|n| n.set(n.get() + 1));
    (NOW.with(Cell::get), |t| HistoryDay {
        start: t - t % 86400,
        weekday: ((t / 86400 + 4) % 7 + 1) as u8,
        day_of_month: lumora_core::format::format_utc(t).rsplit_once('-').unwrap().1[..2].parse().unwrap(),
    })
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
    label: RefCell<String>,
    placeholder: RefCell<String>,
    help: RefCell<String>,
    tip: RefCell<String>,
    enabled: Cell<bool>,
    hidden: Cell<bool>,
    items: RefCell<Vec<String>>,
    selected: Cell<isize>,
}
impl Control {
    fn sizeToFit(&self) {}
    fn indexOfSelectedItem(&self) -> isize {
        self.selected.get()
    }
    fn setLabel_forSegment(&self, title: &NSString, index: isize) {
        let mut labels = self.items.borrow_mut();
        if labels.len() <= index as usize {
            labels.resize(index as usize + 1, String::new());
        }
        labels[index as usize].clone_from(&title.0);
    }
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
    fn state(&self) -> isize {
        self.selected.get()
    }
    fn setHidden(&self, hidden: bool) {
        self.hidden.set(hidden);
    }
    fn firstResponder(&self) -> Option<Responder> {
        None
    }
}
type NSPopUpButton = Control;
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
struct Tile {
    snippet: RefCell<Option<history::SearchSnippet>>,
    check: Control,
    notifications: Cell<usize>,
}
impl Tile {
    fn sync_snippet(&self, hit: Option<history::SearchSnippet>) {
        self.snippet.replace(hit);
    }
    fn sync_selection(&self, _: Language, selected: bool, make: impl FnOnce() -> NSString) {
        self.check.setState(if selected { NSControlStateValueOn } else { NSControlStateValueOff });
        self.check.label.replace(make().0);
    }
    fn notify_selection(&self) {
        self.notifications.set(self.notifications.get() + 1);
    }
}
#[derive(Default)]
struct State {
    mtm: (),
    search: RefCell<HistorySearch>,
    limit: Cell<usize>,
    loading: Cell<bool>,
    expired: Cell<(usize, u64)>,
    duplicates: Control,
    count: Control,
    empty_title: Control,
    empty_detail: Control,
    empty_reset: Control,
    search_field: Control,
    type_filter: Control,
    time_range: Control,
    sort_label: Control,
    sort_menu: Control,
    preset_menu: Control,
    organize_menu: Control,
    album_menu: Control,
    album_path: RefCell<Option<PathBuf>>,
    album_unavailable: Cell<bool>,
    album_preview: RefCell<Option<Rc<dyn Fn()>>>,
    preset_event: RefCell<Option<HistoryAction>>,
    grid_revision: Cell<u64>,
    status_label: Control,
    status_filter: Control,
    tag_status_label: Control,
    tag_status_filter: Control,
    ocr_length_label: Control,
    ocr_length_filter: Control,
    favorites_only: Control,
    text_only: Control,
    no_text: Control,
    saved_filters: SavedFilterControls,
    window: Control,
    selection_bar: Control,
    overview_bar: Control,
    overview_library: Control,
    overview_filtered: Control,
    overview_copy: Control,
    filtered_ocr_copy: Control,
    visible_text_copy: Control,
    clear_filters: Control,
    selection_label: Control,
    select_all: Control,
    favorite_selected: Control,
    unfavorite_checked: Control,
    favorite_event: RefCell<Option<HistoryAction>>,
    tiles: RefCell<Vec<Tile>>,
    tags: TagControls,
    tag_event: RefCell<Option<HistoryAction>>,
    copy_list: Control,
    ocr_copy_selected: Control,
    selected_ocr_list_copy: Control,
    selected_json_copy: Control,
    selected_tsv_copy: Control,
    selected_csv_copy: Control,
    selected_paths_copy: Control,
    selected_markdown_export: Control,
    selected_tsv_export: Control,
    selected_csv_export: Control,
    selected_json_export: Control,
    list_export: RefCell<Option<HistoryAction>>,
    ocr_export_selected: Control,
    ocr_export_busy: Cell<bool>,
    export_selected: Control,
    trash_selected: Control,
    copied: Cell<Option<HistoryOverview>>,
    clicked: Cell<Language>,
    list: RefCell<Option<history::FavoriteList>>,
    filtered_ocr: RefCell<Option<history::FilteredOcrList>>,
    visible_text_event: RefCell<Option<HistoryAction>>,
    selected_ocr_event: RefCell<Option<HistoryAction>>,
    json_event: RefCell<Option<HistoryAction>>,
    tsv_event: RefCell<Option<HistoryAction>>,
    csv_event: RefCell<Option<HistoryAction>>,
    paths_event: RefCell<Option<HistoryAction>>,
    ocr_event: RefCell<Option<HistoryAction>>,
    ocr_export: RefCell<Option<history::CheckedOcr>>,
    file_export: RefCell<Option<HistoryAction>>,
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
        self.grid_revision.set(self.grid_revision.get().wrapping_add(1));
        self.redraws.set(self.redraws.get() + 1);
        self.focus.set(focus);
        self.update_selection_controls(&self.search.borrow());
        self.update_result_status(&self.search.borrow());
        self.sync_snippets(&self.search.borrow());
    }
    fn emit(&self, action: HistoryAction) {
        let action = self.resolve_open(action);
        match action {
            HistoryAction::Reopen(..) | HistoryAction::LocateOcr(_) => {
                self.preset_event.replace(Some(action));
            }
            HistoryAction::AnnotateWith(..)
            | HistoryAction::AnnotationHint(_)
            | HistoryAction::ApplyTemplates(..)
            | HistoryAction::UndoTemplates => {
                self.preset_event.replace(Some(action));
            }
            HistoryAction::CopyOverview(counts, lang) => {
                self.clicked.set(lang);
                self.copied.set(Some(counts));
            }
            HistoryAction::CopyFilteredOcr(list, lang) => {
                self.clicked.set(lang);
                self.filtered_ocr.replace(Some(list));
            }
            HistoryAction::CopyVisibleText(..) => *self.visible_text_event.borrow_mut() = Some(action),
            HistoryAction::CopySelectedOcr(..) => *self.selected_ocr_event.borrow_mut() = Some(action),
            HistoryAction::CopySelectedJson(..) => *self.json_event.borrow_mut() = Some(action),
            HistoryAction::CopySelectedTsv(..) => *self.tsv_event.borrow_mut() = Some(action),
            HistoryAction::CopySelectedCsv(..) => *self.csv_event.borrow_mut() = Some(action),
            HistoryAction::CopySelectedPaths(..) => *self.paths_event.borrow_mut() = Some(action),
            HistoryAction::CopyFavoriteList(list, lang) => {
                self.clicked.set(lang);
                *self.list.borrow_mut() = Some(list);
            }
            HistoryAction::CopyOcrMarkdown(..) => *self.ocr_event.borrow_mut() = Some(action),
            HistoryAction::ExportOcrMarkdown(rows) => *self.ocr_export.borrow_mut() = Some(rows),
            HistoryAction::ExportSelectedCsv(..)
            | HistoryAction::RenameHint(_)
            | HistoryAction::RenameScreenshots(_)
            | HistoryAction::UndoRename
            | HistoryAction::ProjectWorkspace(_)
            | HistoryAction::ScreenshotInbox
            | HistoryAction::AuditLibrary
            | HistoryAction::UndoAudit
            | HistoryAction::InspectMetadata(_)
            | HistoryAction::AutoTagRules
            | HistoryAction::UndoAutoTags
            | HistoryAction::WindowTimeline(_)
            | HistoryAction::PickColors(_)
            | HistoryAction::WatermarkScreenshots(_)
            | HistoryAction::CompareScreenshots(_)
            | HistoryAction::StitchScreenshots(_)
            | HistoryAction::MaskScreenshots(_)
            | HistoryAction::ReviewOcrTable(_)
            | HistoryAction::OcrWorkbench(_)
            | HistoryAction::TranslateOcr(_)
            | HistoryAction::ReviewOcrWords(_)
            | HistoryAction::FindNearDuplicates
            | HistoryAction::CleanupSimilar
            | HistoryAction::UndoSimilarCleanup
            | HistoryAction::ExtractEntities(_)
            | HistoryAction::ReplaceCheckedOcr(_)
            | HistoryAction::UndoOcrReplace
            | HistoryAction::CheckIntegrity
            | HistoryAction::ArchiveRules
            | HistoryAction::RestoreArchived(..)
            | HistoryAction::LibraryStatistics
            | HistoryAction::BackupIndex
            | HistoryAction::RestoreIndex
            | HistoryAction::ExportPackage(..)
            | HistoryAction::ExportNotes
            | HistoryAction::ExportSelectedJson(..)
            | HistoryAction::ExportSelectedMarkdown(..)
            | HistoryAction::ExportSelectedTsv(..) => *self.list_export.borrow_mut() = Some(action),
            HistoryAction::ExportMany { .. } => *self.file_export.borrow_mut() = Some(action),
            HistoryAction::StoreFilters { previous, updated } => {
                assert_eq!(*self.saved_filters.saved.borrow(), previous);
                self.saved_filters.sync(updated);
            }
            HistoryAction::SetFavorites { .. } | HistoryAction::FavoriteHint(_) => {
                *self.favorite_event.borrow_mut() = Some(action)
            }
            HistoryAction::SetTag { .. }
            | HistoryAction::EditDetails(_)
            | HistoryAction::ClearCheckedTags(_)
            | HistoryAction::ReplaceTag { .. }
            | HistoryAction::TagHint(_)
            | HistoryAction::DeleteTag { .. } => *self.tag_event.borrow_mut() = Some(action),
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
    State::configure_time_range(&state.time_range, range);
    state.configure_sort();
    state.configure_presets();
    state.saved_filters.relabel();
    state.configure_organize();
    state.tags.relabel(&state.search.borrow());
    state.refresh_overview();
    state
}

// Monday, April 1, 2024 at midnight in the simulated calendar.
const APRIL: u64 = 1_711_929_600;

fn assert_status(s: &State, selected: isize, counts: [usize; 4]) {
    let expected =
        [Msg::HistoryStatusAll, Msg::HistoryListFavorites, Msg::HistoryStatusWithOcr, Msg::HistoryStatusWithoutOcr];
    let labels: Vec<_> = expected.into_iter().zip(counts).map(|(msg, n)| trf(msg, &[&n])).collect();
    assert_eq!(*s.status_filter.items.borrow(), labels);
    assert_eq!(s.status_filter.selected.get(), selected);
    assert_eq!(s.status_label.stringValue(), tr(Msg::HistoryStatusLabel));
    assert_eq!(*s.status_filter.label.borrow(), tr(Msg::HistoryStatusLabel));
    assert_eq!(*s.status_filter.help.borrow(), tr(Msg::HistoryStatusHelp));
    assert_eq!(*s.status_filter.tip.borrow(), tr(Msg::HistoryStatusHelp));
    assert_eq!(s.search.borrow().len(), counts[selected as usize]);
}

fn assert_ocr_length(s: &State, selected: isize, counts: [usize; 4]) {
    let expected =
        [Msg::HistoryStatusAll, Msg::HistoryOcrLengthNoText, Msg::HistoryOcrLengthShort, Msg::HistoryOcrLengthLong];
    let labels = expected.into_iter().zip(counts).map(|(msg, n)| trf(msg, &[&n])).collect::<Vec<_>>();
    let help = trf(Msg::HistoryOcrLengthHelp, &[&100]);
    assert_eq!(*s.ocr_length_filter.items.borrow(), labels);
    assert_eq!(s.ocr_length_filter.selected.get(), selected);
    assert_eq!(s.ocr_length_label.stringValue(), tr(Msg::HistoryOcrLengthLabel));
    assert_eq!(*s.ocr_length_filter.label.borrow(), tr(Msg::HistoryOcrLengthLabel));
    assert_eq!(*s.ocr_length_filter.help.borrow(), help);
    assert_eq!(*s.ocr_length_filter.tip.borrow(), help);
    assert_eq!(s.search.borrow().len(), counts[selected as usize]);
}

#[test]
fn ocr_length_recounts_hidden_hits_relabels_restores_and_resets() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    s.loading.set(true);
    w.relabel();
    assert!(!s.ocr_length_filter.enabled.get());
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[0].path = "virtual/plan.png".into();
    data[0].ocr_text = Some(" 字 ".into());
    data[0].favorite = true;
    data[0].tags.insert("work".into());
    data[1].path = "virtual/plot.png".into();
    data[1].ocr_text = Some("字".repeat(101));
    w.set_snapshot(Rc::new(data), 0, 0);
    assert!(s.ocr_length_filter.enabled.get());
    assert_ocr_length(&s, 0, [3, 1, 1, 1]);
    s.update_ocr_length(HistoryOcrLength::Short);
    assert!(!s.clear_filters.hidden.get());
    let redraws = s.redraws.get();
    s.update_query("pl");
    assert_ocr_length(&s, 2, [2, 0, 1, 1]);
    s.update_query("plan");
    assert_ocr_length(&s, 2, [1, 0, 1, 0]);
    assert_eq!(s.redraws.get(), redraws);
    s.update_status(HistoryStatus::Favorites);
    s.update_tag_status(HistoryTagStatus::Tagged);
    s.saved_filter_action(1);
    let saved = s.search.borrow().filters().clone();
    assert_eq!(s.saved_filters.saved.borrow().entries()[0].filters, saved);
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        assert_ocr_length(&s, 2, [1, 0, 1, 0]);
        s.update_ocr_length(HistoryOcrLength::Long);
        assert_ocr_length(&s, 3, [1, 0, 1, 0]);
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        assert!(!s.empty_reset.hidden.get() && !s.overview_copy.enabled.get());
        s.show_all_captures();
        assert!(s.clear_filters.hidden.get() && s.empty_reset.hidden.get());
        assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
        assert_ocr_length(&s, 0, [3, 1, 1, 1]);
        s.saved_filter_action(FIRST_FILTER);
        assert_eq!(s.search.borrow().filters(), &saved);
        assert_ocr_length(&s, 2, [1, 0, 1, 0]);
    }
    s.update_ocr_length(HistoryOcrLength::All);
    assert_eq!(s.search.borrow().filters(), &HistoryFilters { ocr_length: HistoryOcrLength::All, ..saved });
    s.update_ocr_length(HistoryOcrLength::Short);
    w.set_snapshot(Rc::new(Vec::new()), 0, 0);
    assert_ocr_length(&s, 2, [0; 4]);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryEmptyTitle));
    assert_eq!(s.overview_library.stringValue(), tr(Msg::HistoryOverviewNoLibrary));
    assert!(s.overview_filtered.stringValue().is_empty());
}

#[test]
fn ocr_length_no_text_includes_recordings_and_explains_conflicts_without_changing_other_filters() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[0].kind = ItemKind::Recording;
    data[0].path = "virtual/movie.mov".into();
    data[0].ocr_text = Some("review 旧内容".into());
    data[1].ocr_text = Some("\n ".into());
    data[2].ocr_text = Some("ready".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        s.update_ocr_length(HistoryOcrLength::NoText);
        assert_ocr_length(&s, 1, [3, 2, 1, 0]);
        assert_status(&s, 0, [2, 0, 0, 1]);
        // Length alone leaves the usual name and text search in place.
        s.update_query("movie 旧内容");
        assert_ocr_length(&s, 1, [1, 1, 0, 0]);
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistorySearchPlaceholder));
        assert_eq!(*s.search_field.label.borrow(), tr(Msg::HistorySearchPlaceholder));
        assert_eq!(*s.filtered_ocr_copy.help.borrow(), tr(Msg::HistoryFilteredOcrEmpty));
        s.update_query("");
        s.update_status(HistoryStatus::WithOcr);
        assert_ocr_length(&s, 1, [1, 0, 1, 0]);
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryOcrLengthConflict));
        s.update_status(HistoryStatus::All);
        s.update_text_filter(HistorySearch::set_text_only, true);
        assert_ocr_length(&s, 1, [1, 0, 1, 0]);
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryOcrLengthConflict));
        s.update_text_filter(HistorySearch::set_no_text, true);
        assert_ocr_length(&s, 1, [1, 1, 0, 0]);
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistoryNoTextPlaceholder));
        s.update_ocr_length(HistoryOcrLength::Short);
        assert_ocr_length(&s, 2, [1, 1, 0, 0]);
        assert!(s.search.borrow().filters().no_text);
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryOcrLengthConflict));
        s.show_all_captures();
        s.search.borrow_mut().set_filter(Filter::Recordings);
        let app = Rc::new(App::default());
        for (length, warning) in [
            (HistoryOcrLength::Long, Msg::HistoryOverviewCopyNone),
            (HistoryOcrLength::NoText, Msg::HistoryFilteredOcrEmpty),
        ] {
            s.update_ocr_length(length);
            if length == HistoryOcrLength::Long {
                assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryOcrLengthConflict));
            } else {
                assert_ocr_length(&s, 1, [1, 1, 0, 0]);
            }
            s.copy_filtered_ocr();
            app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
            finish_work();
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), vec![tr(warning)]);
            WRITES.with(|writes| assert!(writes.borrow().is_empty()));
        }
        s.show_all_captures();
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistorySearchPlaceholder));
    }
}

#[test]
fn ocr_length_scopes_focus_checks_overview_and_markdown_across_pages() {
    let app = Rc::new(App::default());
    let now = APRIL + 3600;
    NOW.with(|t| t.set(now));
    let mut data = rows(&(0..PAGE + 5).map(|i| now - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/plan-{i}.png").into();
        row.favorite = i != PAGE + 4;
        row.tags.insert("work".into());
        row.ocr_text = if i == 0 {
            None
        } else if i == PAGE + 2 {
            Some("short".into())
        } else {
            Some(format!("{} {i}", "图".repeat(100)))
        };
    }
    data[PAGE + 3].created_at = APRIL - 1;
    let s = window(HistoryTimeRange::Today, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.update_query("plan");
    s.update_status(HistoryStatus::Favorites);
    s.update_tag_status(HistoryTagStatus::Tagged);
    s.search.borrow_mut().set_all_selected(true);
    s.limit.set(PAGE * 2);
    s.focus.set(Some(PAGE));
    s.update_ocr_length(HistoryOcrLength::Long);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.focus.get(), Some(PAGE - 1));
    assert!(s.search.borrow().all_selected());
    assert_ocr_length(&s, 3, [PAGE + 3, 1, 1, PAGE + 1]);
    assert_status(&s, 1, [PAGE + 2, PAGE + 1, PAGE + 2, 0]);
    assert_tag_status(&s, 1, [PAGE + 1, PAGE + 1, 0]);
    s.copy_overview();
    let overview = s.copied.get().unwrap();
    assert_eq!(overview.library.total, PAGE + 5);
    assert_eq!((overview.filtered.total, overview.filtered.ocr_text), (PAGE + 1, PAGE + 1));
    let copy = || {
        s.copy_filtered_ocr();
        app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
        finish_work();
        deliver(&app, 0);
        WRITES.with(|w| w.take().pop().unwrap())
    };
    let long = copy();
    assert_eq!(long.matches("## ").count(), PAGE + 1);
    assert!(long.contains(&format!("plan-{}.png", PAGE + 1)));
    for i in [0, PAGE + 2, PAGE + 3, PAGE + 4] {
        assert!(!long.contains(&format!("plan-{i}.png")));
    }
    // Swap two offscreen lengths without changing the first page or total.
    let redraws = s.redraws.get();
    data[PAGE + 1].ocr_text = Some("new short".into());
    data[PAGE + 2].ocr_text = Some("📷".repeat(101));
    w.set_snapshot(Rc::new(data), 0, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().selected().len(), PAGE);
    let updated = copy();
    assert!(!updated.contains(&format!("plan-{}.png", PAGE + 1)));
    assert!(updated.contains(&format!("plan-{}.png", PAGE + 2)));
    s.update_ocr_length(HistoryOcrLength::Short);
    assert!(s.search.borrow().selected().is_empty());
    let short = copy();
    assert_eq!(short.matches("## ").count(), 1);
    assert!(short.contains("new short"));
    NOW.with(|t| t.set(APRIL + 86_400));
    s.copy_overview();
    assert_ocr_length(&s, 2, [0; 4]);
    assert!(!s.overview_copy.enabled.get());
}

fn assert_tag_status(s: &State, selected: isize, counts: [usize; 3]) {
    let expected = [Msg::HistoryStatusAll, Msg::HistoryTagStatusTagged, Msg::HistoryTagStatusUntagged];
    let labels = expected.into_iter().zip(counts).map(|(msg, n)| trf(msg, &[&n])).collect::<Vec<_>>();
    assert_eq!(*s.tag_status_filter.items.borrow(), labels);
    assert_eq!(s.tag_status_filter.selected.get(), selected);
    assert_eq!(s.tag_status_label.stringValue(), tr(Msg::HistoryTagStatusLabel));
    assert_eq!(*s.tag_status_filter.label.borrow(), tr(Msg::HistoryTagStatusLabel));
    assert_eq!(*s.tag_status_filter.help.borrow(), tr(Msg::HistoryTagStatusHelp));
    assert_eq!(*s.tag_status_filter.tip.borrow(), tr(Msg::HistoryTagStatusHelp));
    assert_eq!(s.search.borrow().len(), counts[selected as usize]);
}

#[test]
fn tag_status_recounts_hidden_search_hits_relabels_and_restores_saved_filters() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    s.loading.set(true);
    w.relabel();
    assert!(!s.tag_status_filter.enabled.get());
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[0].tags.insert("work".into());
    data[0].path = "virtual/plan.png".into();
    data[0].favorite = true;
    data[1].path = "virtual/plot.png".into();
    w.set_snapshot(Rc::new(data), 0, 0);
    assert!(s.tag_status_filter.enabled.get());
    assert_tag_status(&s, 0, [3, 1, 2]);
    s.update_tag_status(HistoryTagStatus::Tagged);
    assert!(!s.clear_filters.hidden.get());
    let redraws = s.redraws.get();
    s.update_query("pl");
    assert_tag_status(&s, 1, [2, 1, 1]);
    s.update_query("plan");
    assert_tag_status(&s, 1, [1, 1, 0]);
    assert_eq!(s.redraws.get(), redraws);
    s.update_status(HistoryStatus::Favorites);
    s.saved_filter_action(1);
    let saved = s.search.borrow().filters().clone();
    assert_eq!(s.saved_filters.saved.borrow().entries()[0].filters, saved);
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        assert_tag_status(&s, 1, [1, 1, 0]);
        s.update_tag_status(HistoryTagStatus::Untagged);
        assert_tag_status(&s, 2, [1, 1, 0]);
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert!(!s.empty_reset.hidden.get() && !s.overview_copy.enabled.get());
        s.show_all_captures();
        assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
        assert!(s.clear_filters.hidden.get() && s.empty_reset.hidden.get());
        assert_tag_status(&s, 0, [3, 1, 2]);
        s.saved_filter_action(FIRST_FILTER);
        assert_eq!(s.search.borrow().filters(), &saved);
        assert_tag_status(&s, 1, [1, 1, 0]);
        assert_status(&s, 1, [1, 1, 0, 1]);
    }
    s.update_tag_status(HistoryTagStatus::All);
    assert_eq!(s.search.borrow().filters(), &HistoryFilters { tag_status: HistoryTagStatus::All, ..saved });
    s.update_tag_status(HistoryTagStatus::Tagged);
    w.set_snapshot(Rc::new(Vec::new()), 0, 0);
    assert_tag_status(&s, 1, [0; 3]);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryEmptyTitle));
    assert_eq!(s.overview_library.stringValue(), tr(Msg::HistoryOverviewNoLibrary));
    assert!(s.overview_filtered.stringValue().is_empty());
}

#[test]
fn tag_status_conflicts_keep_the_selected_tag_or_untagged_checkbox() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[APRIL, APRIL - 1]);
    data[0].tags.insert("alpha".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        s.choose_tag(3); // alpha
        s.update_tag_status(HistoryTagStatus::Untagged);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        assert_tag_status(&s, 2, [1, 1, 0]);
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryTagStatusNamedConflict));
        assert!(s.empty_detail.stringValue().contains(tr(Msg::HistoryAllTags)));
        s.choose_tag(0);
        assert_tag_status(&s, 2, [2, 1, 1]);
        s.choose_tag(3);
        s.update_tag_status(HistoryTagStatus::All);
        assert_eq!(s.search.borrow().tag_filter(), Some("alpha"));
        assert_tag_status(&s, 0, [1, 1, 0]);
        s.update_untagged(true);
        assert_tag_status(&s, 0, [1, 0, 1]);
        s.update_tag_status(HistoryTagStatus::Tagged);
        assert_tag_status(&s, 1, [1, 0, 1]);
        assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOn);
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryTagStatusCheckboxConflict));
        assert!(s.empty_detail.stringValue().contains(tr(Msg::HistoryUntagged)));
        s.update_untagged(false);
        assert_tag_status(&s, 1, [2, 1, 1]);
        s.show_all_captures();
        assert_tag_status(&s, 0, [2, 1, 1]);
    }
}

#[test]
fn tag_status_keeps_focus_on_the_same_capture_or_a_visible_neighbor() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&(0..PAGE + 3).map(|i| APRIL - i as u64).collect::<Vec<_>>());
    data[1].tags.insert("alpha".into());
    data[PAGE + 1].tags.insert("beta".into());
    w.set_snapshot(Rc::new(data.clone()), 0, 0);

    s.limit.set(PAGE * 2);
    s.focus.set(Some(PAGE + 1));
    s.update_tag_status(HistoryTagStatus::Tagged);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.focus.get(), Some(1));
    assert_eq!(s.search.borrow().get(1).unwrap().path, data[PAGE + 1].path);

    // The newly focused item isn't on page one after widening the result.
    s.update_tag_status(HistoryTagStatus::All);
    assert_eq!(s.focus.get(), Some(1));
    s.update_tag_status(HistoryTagStatus::Tagged);
    assert_eq!(s.focus.get(), Some(0));
    s.focus.set(Some(1));
    s.update_tag_status(HistoryTagStatus::Untagged);
    assert_eq!(s.focus.get(), Some(1));
    s.focus.set(None);
    s.update_tag_status(HistoryTagStatus::Tagged);
    assert_eq!(s.focus.get(), None);
}

#[test]
fn tag_status_saved_filter_and_reset_follow_the_focused_capture() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[1].tags.insert("work".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    s.update_tag_status(HistoryTagStatus::Tagged);
    s.saved_filter_action(1);
    s.update_tag_status(HistoryTagStatus::All);
    s.focus.set(Some(1));
    s.saved_filter_action(FIRST_FILTER);
    assert_tag_status(&s, 1, [3, 1, 2]);
    assert_eq!(s.focus.get(), Some(0));
    s.show_all_captures();
    assert_tag_status(&s, 0, [3, 1, 2]);
    assert_eq!(s.focus.get(), Some(1));
}

#[test]
fn tag_status_scopes_checks_overview_and_markdown_beyond_the_first_page() {
    let app = Rc::new(App::default());
    let now = APRIL + 8 * 3600;
    NOW.with(|t| t.set(now));
    let mut data = rows(&(0..PAGE + 4).map(|i| now - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/plan-{i}.png").into();
        row.favorite = i > 0;
        if i <= PAGE + 1 {
            row.tags.insert("work".into());
        }
        row.ocr_text = (i == 0 || i > PAGE).then(|| format!("indexed {i}"));
    }
    data[PAGE + 3].created_at = APRIL - 1;
    let s = window(HistoryTimeRange::Today, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.update_query("plan");
    s.update_status(HistoryStatus::Favorites);
    s.search.borrow_mut().set_all_selected(true);
    s.limit.set(PAGE * 2);
    s.update_tag_status(HistoryTagStatus::Tagged);
    assert_eq!(s.limit.get(), PAGE);
    assert!(s.search.borrow().all_selected());
    assert_tag_status(&s, 1, [PAGE + 2, PAGE + 1, 1]);
    assert_status(&s, 1, [PAGE + 2, PAGE + 1, 2, PAGE]);
    s.copy_overview();
    let overview = s.copied.get().unwrap();
    assert_eq!(overview.library.total, PAGE + 4);
    assert_eq!((overview.filtered.total, overview.filtered.ocr_text), (PAGE + 1, 1));
    let copy = || {
        s.copy_filtered_ocr();
        app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
        finish_work();
        deliver(&app, 0);
        WRITES.with(|w| w.take().pop().unwrap())
    };
    let tagged = copy();
    assert_eq!(tagged.matches("## ").count(), PAGE + 1);
    assert!(tagged.contains(&format!("indexed {}\n", PAGE + 1)));
    assert!(!tagged.contains("plan-0.png"));
    assert!(!tagged.contains(&format!("plan-{}.png", PAGE + 2)));

    // Swap two offscreen rows without changing the number of results.
    let redraws = s.redraws.get();
    data[PAGE + 1].tags.clear();
    data[PAGE + 2].tags.insert("work".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().selected().len(), PAGE);
    let swapped = copy();
    assert!(swapped.contains(&format!("indexed {}\n", PAGE + 2)));
    assert!(!swapped.contains(&format!("plan-{}.png", PAGE + 1)));
    s.update_tag_status(HistoryTagStatus::Untagged);
    assert!(s.search.borrow().selected().is_empty());
    assert_tag_status(&s, 2, [PAGE + 2, PAGE + 1, 1]);
    let untagged = copy();
    assert_eq!(untagged.matches("## ").count(), 1);
    assert!(untagged.contains(&format!("indexed {}\n", PAGE + 1)));
    NOW.with(|t| t.set(APRIL + 86_400));
    s.copy_overview();
    assert_tag_status(&s, 2, [0; 3]);
    assert!(!s.overview_copy.enabled.get());
}

#[test]
fn status_relabels_and_recounts_hidden_candidates_when_the_grid_is_reused() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    s.loading.set(true);
    w.relabel();
    assert!(!s.status_filter.enabled.get());
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[0].path = "virtual/plan.png".into();
    data[0].favorite = true;
    data[0].ocr_text = Some("other".into());
    data[1].path = "virtual/plot.png".into();
    data[2].kind = ItemKind::Recording;
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    assert!(s.status_filter.enabled.get());
    assert_status(&s, 0, [3, 1, 1, 1]);
    s.limit.set(PAGE * 2);
    s.update_status(HistoryStatus::Favorites);
    assert_eq!(s.limit.get(), PAGE);
    assert!(!s.clear_filters.hidden.get());
    let redraws = s.redraws.get();
    s.update_query("pl");
    assert_status(&s, 1, [2, 1, 1, 1]);
    s.update_query("plan");
    assert_status(&s, 1, [1, 1, 1, 0]);
    data[1].ocr_text = Some("plan".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    assert_status(&s, 1, [2, 1, 2, 0]);
    assert_eq!(s.redraws.get(), redraws);
    s.update_status(HistoryStatus::WithoutOcr);
    let preset = s.search.borrow().filters().clone();
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        assert_status(&s, 3, [2, 1, 2, 0]);
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistoryNoTextPlaceholder));
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        assert!(!s.empty_reset.hidden.get() && !s.overview_copy.enabled.get());
        s.show_all_captures();
        assert_status(&s, 0, [3, 1, 2, 0]);
        assert!(s.clear_filters.hidden.get() && s.empty_reset.hidden.get());
        assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
        let (now, day) = local_clock();
        s.search.borrow_mut().apply_filters(&preset, now, &day);
        s.sync_filters(now, day, None);
        assert_status(&s, 3, [2, 1, 2, 0]);
    }
    s.update_status(HistoryStatus::All);
    assert_status(&s, 0, [2, 1, 2, 0]);
    assert_eq!(s.search.borrow().filters().query, "plan");
    s.show_all_captures();
    s.search.borrow_mut().set_filter(Filter::Recordings);
    s.update_status(HistoryStatus::WithOcr);
    assert_status(&s, 2, [1, 0, 0, 0]);
    assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryRecordingTextHelp));
    w.set_snapshot(Rc::new(Vec::new()), 0, 0);
    assert_status(&s, 2, [0; 4]);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryEmptyTitle));
    assert_eq!(s.overview_library.stringValue(), tr(Msg::HistoryOverviewNoLibrary));
    assert!(s.overview_filtered.stringValue().is_empty());
}

#[test]
fn status_relabels_the_independent_favorites_checkbox_and_keeps_saved_conditions() {
    set_language(Language::En);
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[APRIL, APRIL - 1, APRIL - 2]);
    data[0].favorite = true;
    data[1].favorite = true;
    data[0].ocr_text = Some("first".into());
    data[2].ocr_text = Some("outside favorites".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_favorites_only(true);
    let (now, day) = local_clock();
    s.sync_filters(now, day, None);
    s.update_status(HistoryStatus::WithOcr);
    s.saved_filter_action(1);
    for lang in [Language::ZhHans, Language::ZhHant, Language::En] {
        set_language(lang);
        w.relabel();
        assert_status(&s, 2, [2, 2, 1, 1]);
        assert_eq!(s.favorites_only.stringValue(), tr(Msg::HistoryFavoritesOnly));
        assert_eq!(*s.favorites_only.tip.borrow(), tr(Msg::HistoryFavoritesHelp));
        assert_eq!(*s.favorites_only.help.borrow(), tr(Msg::HistoryFavoritesHelp));
        s.update_status(HistoryStatus::All);
        assert_status(&s, 0, [2, 2, 1, 1]);
        assert_eq!(s.favorites_only.selected.get(), NSControlStateValueOn);
        s.show_all_captures();
        assert_status(&s, 0, [3, 2, 2, 1]);
        assert_eq!(s.favorites_only.selected.get(), NSControlStateValueOff);
        s.saved_filter_action(FIRST_FILTER);
        assert_status(&s, 2, [2, 2, 1, 1]);
        assert_eq!(s.favorites_only.selected.get(), NSControlStateValueOn);
    }
}

#[test]
fn status_explains_conflicting_text_filters_and_all_preserves_the_checkbox() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[APRIL, APRIL - 1]);
    data[0].ocr_text = Some("plan".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    for lang in Language::ALL {
        set_language(lang);
        for (status, index, counts) in
            [(HistoryStatus::WithOcr, 2, [1, 0, 0, 1]), (HistoryStatus::WithoutOcr, 3, [1, 0, 1, 0])]
        {
            let setter = if status == HistoryStatus::WithOcr {
                HistorySearch::set_no_text
            } else {
                HistorySearch::set_text_only
            };
            s.update_text_filter(setter, true);
            let filters = s.search.borrow().filters().clone();
            s.update_status(status);
            assert_status(&s, index, counts);
            assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryStatusConflictHelp));
            assert!(!s.empty_reset.hidden.get());
            s.update_status(HistoryStatus::All);
            assert_status(&s, 0, counts);
            assert_eq!(s.search.borrow().filters(), &filters);
            assert!(s.empty_detail.hidden.get() && !s.clear_filters.hidden.get());
        }
    }
}

#[test]
fn status_limits_overview_and_ocr_copy_across_pages_and_midnight() {
    let app = Rc::new(App::default());
    let now = APRIL + 8 * 3600;
    NOW.with(|t| t.set(now));
    let mut data = rows(&(0..PAGE + 3).map(|i| now - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/plan-{i}.png").into();
        row.favorite = i > 0;
        row.tags.insert("work".into());
        row.ocr_text = (i == 0 || i > PAGE).then(|| format!("indexed {i}"));
    }
    data[PAGE + 2].tags.clear();
    let s = window(HistoryTimeRange::Today, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_tag_filter(Some("work"));
    s.update_query("PLAN");
    s.search.borrow_mut().set_all_selected(true);
    s.update_status(HistoryStatus::Favorites);
    let counts = [PAGE + 2, PAGE + 1, 2, PAGE];
    assert_status(&s, 1, counts);
    assert!(s.search.borrow().all_selected());
    s.search.borrow_mut().set_all_selected(false);
    s.copy_overview();
    let overview = s.copied.get().unwrap();
    assert_eq!((overview.library.total, overview.library.ocr_text), (PAGE + 3, 3));
    assert_eq!(
        (overview.filtered.total, overview.filtered.favorites, overview.filtered.ocr_text),
        (PAGE + 1, PAGE + 1, 1)
    );
    let copy = || {
        s.copy_filtered_ocr();
        app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
        finish_work();
        deliver(&app, 0);
    };
    copy();
    let first = WRITES.with(|w| w.borrow()[0].clone());
    assert_eq!(first.matches("## ").count(), PAGE + 1);
    assert!(!first.contains("plan-0.png"));
    assert!(first.contains(&format!("indexed {}\n", PAGE + 1)));
    assert!(!first.contains(&format!("plan-{}.png", PAGE + 2)));
    s.update_status(HistoryStatus::WithOcr);
    assert_status(&s, 2, counts);
    copy();
    let second = WRITES.with(|w| w.borrow()[1].clone());
    let headings: Vec<_> = second.lines().filter(|line| line.starts_with("## ")).collect();
    assert_eq!(headings, ["## 2024-04-01 · plan-0.png", &format!("## 2024-04-01 · plan-{}.png", PAGE + 1)]);
    s.update_status(HistoryStatus::WithoutOcr);
    assert_status(&s, 3, counts);
    copy();
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryFilteredOcrEmpty)]);
    NOW.with(|t| t.set(APRIL + 86_400));
    copy();
    assert_status(&s, 3, [0; 4]);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryOverviewCopyNone)]);
    assert!(!s.overview_copy.enabled.get());
    WRITES.with(|w| assert_eq!(w.take(), [first, second]));
    s.show_all_captures();
    assert_status(&s, 0, [PAGE + 3, PAGE + 2, 3, PAGE]);
}

#[test]
fn calendar_menu_and_clear_actions_relabel_without_losing_the_saved_range() {
    NOW.with(|n| n.set(APRIL + 60));
    let s = window(HistoryTimeRange::All, &[APRIL, APRIL - 1]);
    let w = HistoryWindow { state: s.clone() };
    for (lang, week, month, monday) in [
        (Language::En, "This week", "This month", "Monday"),
        (Language::ZhHans, "本周", "本月", "周一"),
        (Language::ZhHant, "本週", "本月", "週一"),
    ] {
        set_language(lang);
        for (index, range) in [(2, HistoryTimeRange::ThisWeek), (3, HistoryTimeRange::ThisMonth)] {
            s.update_time_range(range);
            w.relabel();
            let labels = s.time_range.items.borrow().clone();
            assert_eq!(labels.len(), 7);
            assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 7);
            assert_eq!(labels[6], tr(Msg::HistoryCalendar));
            assert_eq!((&labels[2][..], &labels[3][..]), (week, month));
            assert_eq!(s.time_range.selected.get(), index);
            assert_eq!(*s.time_range.label.borrow(), tr(Msg::HistoryTimeRangeLabel));
            assert!(s.time_range.tip.borrow().contains(monday));
            assert_eq!(*s.time_range.help.borrow(), tr(Msg::HistoryTimeRangeHelp));
            assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
            assert!(!s.clear_filters.hidden.get() && s.empty_reset.hidden.get());
            assert_eq!(s.clear_filters.stringValue(), tr(Msg::HistoryClearFilters));
            assert_eq!(*s.clear_filters.tip.borrow(), tr(Msg::HistoryClearFiltersHelp));
            assert_eq!(*s.clear_filters.help.borrow(), tr(Msg::HistoryClearFiltersHelp));

            let mut presets = history::SavedHistoryFilters::default();
            presets.save("Date", s.search.borrow().filters().clone()).unwrap();
            s.saved_filters.saved.replace(presets);
            s.show_all_captures();
            assert_eq!(s.search.borrow().len(), 2);
            assert!(s.clear_filters.hidden.get());
            assert_eq!(s.time_range.selected.get(), 0);
            s.saved_filter_action(FIRST_FILTER);
            assert_eq!(s.time_range.selected.get(), index);
            assert_eq!(s.search.borrow().time_range(), range);
            assert_eq!(s.search.borrow().len(), 1);
        }
    }
}

#[test]
fn calendar_ranges_intersect_search_tags_and_no_text_across_all_pages() {
    NOW.with(|n| n.set(APRIL + 3600));
    let hits = PAGE + 1;
    let mut data = rows(&(0..hits + 6).map(|i| APRIL + 3600 - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/plan-{i}.png").into();
        row.favorite = true;
    }
    data[PAGE].ocr_text = Some("　 ".into());
    data[hits].path = "virtual/other.png".into();
    data[hits + 1].kind = ItemKind::Document;
    data[hits + 2].favorite = false;
    data[hits + 3].ocr_text = Some("indexed".into());
    data[hits + 4].tags.insert("review".into());
    data[hits + 5].created_at = APRIL - 1;
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_filter(Filter::Screenshots);
    s.search.borrow_mut().set_favorites_only(true);
    s.update_query("PLAN");
    s.update_untagged(true);
    s.update_text_filter(HistorySearch::set_no_text, true);
    s.search.borrow_mut().set_all_selected(true);
    assert_eq!(s.search.borrow().selected().len(), hits + 1);
    for range in [HistoryTimeRange::ThisWeek, HistoryTimeRange::ThisMonth] {
        s.limit.set(PAGE * 2);
        s.update_time_range(range);
        assert_eq!(s.limit.get(), PAGE);
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&hits]));
        let stats = HistoryStats { total: hits, favorites: hits, last_7_days: hits, ..Default::default() };
        assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewUntaggedNoText, stats));
        assert_eq!(s.search.borrow().selected().len(), hits);
        s.update_time_range(HistoryTimeRange::All);
        assert_eq!(s.search.borrow().len(), hits + 1);
        assert_eq!(s.search.borrow().selected().len(), hits);
    }
    s.search.borrow_mut().set_tag_filter(Some("review"));
    s.update_time_range(HistoryTimeRange::ThisMonth);
    assert_eq!(s.search.borrow().len(), 1);
    assert!(s.search.borrow().get(0).unwrap().tags.contains("review"));
    s.show_all_captures();
    assert_eq!(s.search.borrow().len(), hits + 6);
    assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
    assert_eq!(s.search_field.stringValue(), "");
    assert_eq!(s.time_range.selected.get(), 0);
    assert!(s.clear_filters.hidden.get() && s.empty_reset.hidden.get());
}

#[test]
fn history_keyword_search_combines_metadata_with_full_ocr_filters_and_clear() {
    for lang in Language::ALL {
        set_language(lang);
        let s = window(HistoryTimeRange::All, &[]);
        let w = HistoryWindow { state: s.clone() };
        w.relabel();
        s.update_query("draft");
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryEmptyTitle));
        let mut data = rows(&(0..PAGE + 3).map(|i| MIDNIGHT - 1 - i as u64).collect::<Vec<_>>());
        for row in &mut data[..PAGE + 2] {
            row.source = history::CaptureSource::from_window("Test".into(), "Draft 計畫".into());
            row.tags.insert("Résumé".into());
            row.ocr_text = Some(format!("{}\nTotal", "測試".repeat(500)));
            row.favorite = true;
        }
        data[PAGE + 1].ocr_text = None;
        w.set_snapshot(Rc::new(data), 0, 0);
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&(PAGE + 2)]));
        s.update_query("DRAFT 計畫 réS");
        s.update_query("DRAFT 計畫 résumé totaL");
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&(PAGE + 1)]));
        assert_status(&s, 0, [PAGE + 1, PAGE + 1, PAGE + 1, 0]);
        s.update_text_filter(HistorySearch::set_text_only, true);
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert!(!s.empty_reset.hidden.get());
        s.update_query("total");
        assert_eq!(s.search.borrow().len(), PAGE + 1);
        s.update_text_filter(HistorySearch::set_no_text, true);
        s.update_query("draft RÉSUMÉ");
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
        s.update_query("");
        assert_eq!(s.search.borrow().len(), 2);
        s.show_all_captures();
        assert_eq!(s.search.borrow().len(), PAGE + 3);
        assert_eq!(*s.search_field.help.borrow(), tr(Msg::HistorySearchHelp));
        assert_eq!(*s.search_field.tip.borrow(), tr(Msg::HistorySearchHelp));
    }
}

#[test]
fn clear_filters_tracks_a_query_even_when_every_result_stays_visible() {
    let s = window(HistoryTimeRange::All, &[MIDNIGHT - 1, MIDNIGHT - 2]);
    s.search.borrow_mut().set_all_selected(false);
    assert!(s.clear_filters.hidden.get());
    s.update_query("png");
    assert_eq!(s.search.borrow().len(), 2);
    assert_eq!(s.redraws.get(), 0);
    assert!(!s.clear_filters.hidden.get());
    s.show_all_captures();
    assert!(s.clear_filters.hidden.get());
    assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
    s.update_query("   ");
    assert!(!s.clear_filters.hidden.get());
    s.update_query("");
    assert!(s.clear_filters.hidden.get());
}

#[test]
fn calendar_search_refreshes_equal_hits_before_the_timer_ticks() {
    for (range, boundary) in [
        (HistoryTimeRange::ThisWeek, APRIL + 7 * 86_400),   // Monday, April 8
        (HistoryTimeRange::ThisMonth, APRIL + 30 * 86_400), // Wednesday, May 1
    ] {
        NOW.with(|n| n.set(boundary - 1));
        let s = window(range, &[boundary, boundary - 1]);
        s.search.borrow_mut().set_all_selected(false);
        s.update_query("p");
        assert_eq!(s.search.borrow().get(0).unwrap().created_at, boundary - 1);
        assert_eq!(s.redraws.get(), 0);
        NOW.with(|n| n.set(boundary));
        CLOCK_READS.with(|n| n.set(0));
        s.update_query("png");
        assert_eq!(CLOCK_READS.with(Cell::get), 1);
        assert_eq!(s.search.borrow().len(), 1);
        assert_eq!(s.search.borrow().get(0).unwrap().created_at, boundary, "{range:?}");
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
        assert_eq!(s.redraws.get(), 1);

        // A match can also expire without a replacement.
        NOW.with(|n| n.set(boundary - 1));
        let old = window(range, &[boundary - 1]);
        old.search.borrow_mut().set_all_selected(false);
        NOW.with(|n| n.set(boundary));
        old.update_query("png");
        assert!(old.search.borrow().is_empty());
        assert_eq!(old.count.stringValue(), trf(Msg::HistoryCount, &[&0]));
        assert_eq!(old.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert!(old.clear_filters.hidden.get() && !old.empty_reset.hidden.get());
    }
}

#[test]
fn calendar_rollover_replaces_equal_counts_and_rechecks_actions_before_the_next_tick() {
    for range in [HistoryTimeRange::ThisWeek, HistoryTimeRange::ThisMonth] {
        NOW.with(|n| n.set(APRIL - 1));
        let s = window(range, &[APRIL, APRIL - 1]);
        assert_eq!(s.search.borrow().selected().len(), 1);
        s.watch_clock();
        NOW.with(|n| n.set(APRIL));
        CLOCK_READS.with(|n| n.set(0));
        assert!(tick());
        assert_eq!(CLOCK_READS.with(Cell::get), 1);
        assert_eq!(s.search.borrow().len(), 1);
        assert_eq!(s.search.borrow().get(0).unwrap().created_at, APRIL);
        assert!(s.search.borrow().selected().is_empty());
        assert_eq!(s.redraws.get(), 1);
        drop(s);
        assert!(!tick());

        NOW.with(|n| n.set(APRIL - 1));
        let s = window(range, &[APRIL - 1]);
        NOW.with(|n| n.set(APRIL));
        s.copy_ocr_markdown();
        assert!(s.ocr_event.borrow().is_none());
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoFilterMatches));
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&0]));
        assert!(s.clear_filters.hidden.get() && !s.empty_reset.hidden.get());
        assert!(!s.overview_copy.enabled.get());
        let w = HistoryWindow { state: s.clone() };
        for lang in Language::ALL {
            set_language(lang);
            w.relabel();
            assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoFilterMatches));
            assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryNoFilterMatchesDetail));
        }
        s.show_all_captures();
        assert_eq!(s.search.borrow().len(), 1);
        s.update_time_range(range);
        w.set_snapshot(Rc::new(Vec::new()), 0, 0);
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryEmptyTitle));
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryEmptyDetail));
        assert_eq!(s.overview_library.stringValue(), tr(Msg::HistoryOverviewNoLibrary));
    }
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
    state.copy_ocr_markdown();
    let HistoryAction::CopyOcrMarkdown(rows, _) = state.ocr_event.take().unwrap() else { panic!() };
    let report = rows.export(Language::En).unwrap();
    assert_eq!((report.exported, report.skipped), (0, 1));
    assert!(report.markdown.contains(&format!("{}.png", MIDNIGHT - 1)));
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
    cleanup_running: bool,
    last_rename: Option<history::RenameUndo>,
    last_ocr_replace: Option<Arc<history::ocr_replace::ReplacePlan>>,
    last_templates: Option<history::annotation::TemplatePlan>,
    reviewing_templates: bool,
    last_auto_tags: Option<Arc<history::tag_rules::Batch>>,
    last_cleanup: Option<Arc<history::duplicates::CleanupBatch>>,
    reviewing_auto_tags: bool,
    reviewing_inbox: bool,
    reviewing_audit: bool,
    audit_undo: Vec<Arc<history::audit::Receipt>>,
    integrity_running: bool,
    palette_running: bool,
    long_image_running: bool,
    mask_running: bool,
    refresh_running: bool,
    favorite_request: u64,
    favorite_hint_after: u64,
    batch_tag_request: u64,
    editing_library_tag: bool,
    deferred_snapshot: Option<(Vec<HistoryItem>, u64)>,
    window: Option<HistoryWindow>,
    copy_request: u64,
    ocr_export_request: u64,
    ocr_open_request: u64,
    pending_ocr_export: Option<u64>,
    generation: Arc<AtomicU64>,
    ocr_running: bool,
    snapshot: Rc<Vec<HistoryItem>>,
}
type HistoryState = History;

// The fallback in finish_history_ocr can only read the simulated index.
fn with_index<R>(shared: &SharedIndex, _: &Path, f: impl FnOnce(&mut HistoryIndex, u64) -> (R, bool)) -> (R, u64) {
    let mut guard = shared.lock().unwrap();
    let revision = guard.revision;
    let (result, changed) = f(guard.index.as_mut().unwrap(), revision);
    assert!(!changed);
    (result, revision)
}
#[derive(Default)]
struct App {
    settings_path: Option<PathBuf>,
    editors: RefCell<std::collections::HashMap<u64, MockEditorWindow>>,
    opened: RefCell<Vec<(PathBuf, bool)>>,
    home: PathBuf,
    mtm: (),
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
    fn notify_text(&self, _: lumora_ui::toast::ToastKind, title: &'static str, detail: Option<&str>) {
        self.notices.borrow_mut().push((title, detail.unwrap_or_default().to_owned()));
    }

    fn refresh_history(&self) {
        assert!(near_mock::EXPECT_REFRESH.replace(false), "unexpected scan in synthetic history test");
    }

    fn notify(&self, notice: Notice, detail: Option<String>) {
        match notice {
            Notice::Success(msg) => self.notices.borrow_mut().push((tr(msg), detail.unwrap_or_default())),
            Notice::Warning(msg) | Notice::Error(msg) => self.warnings.borrow_mut().push(tr(msg)),
        }
    }
}
// Markdown uses an in-memory file. Checked lists use the real atomic writer
// on synthetic files in the test runner's private directory.
thread_local! {
    static EXPORTS: RefCell<Vec<String>> = RefCell::new(Vec::new());
    static SAVE_PANELS: RefCell<Vec<(PathBuf, String, String)>> = RefCell::new(Vec::new());
    static SAVE_TO: RefCell<Option<PathBuf>> = RefCell::new(None);
    static FILE_WRITES: Cell<usize> = Cell::new(0);
}
impl Settings {
    fn save_folder(&self, _: &Path) -> PathBuf {
        MOCK_FOLDER.with(|p| p.borrow().clone()).unwrap_or_else(|| "virtual".into())
    }
}
mod lumora_ui {
    pub use crate::ocr_rules;
    pub mod history_window {
        pub use super::super::inbox;
        pub use super::super::audit;
        pub use super::super::integrity;
        pub use super::super::mock_archive as archive;
        pub use super::super::mock_backup as backup;
        pub use super::super::mock_batch_templates as batch_templates;
        pub use super::super::mock_notes as notes;
        pub use super::super::mock_statistics as statistics;
        pub use super::super::ocr_entities;
        pub use super::super::ocr_hits;
        pub use super::super::ocr_replace;
        pub use super::super::ocr_review;
        pub use super::super::ocr_table;
        pub use super::super::ocr_translation;
        pub use super::super::ocr_workbench;
        pub use super::super::projects;
        pub use super::super::rename;
        pub use super::super::tag_rules;
        pub use super::super::timeline;
    }
    pub mod quick_access {
        pub fn open_file(_: &std::path::Path) {
            panic!("a preset cannot open a recording");
        }
    }
    pub mod toast {
        pub enum ToastKind {
            Success,
        }
    }
    pub mod util {
        use std::path::{Path, PathBuf};
        pub fn choose_file_with_extensions(_: (), extensions: &[&str]) -> Option<PathBuf> {
            assert_eq!(extensions, ["lumorabackup"]);
            super::super::SAVE_TO.with(|p| p.take())
        }
        pub fn choose_export_directory(_: (), message: &str, prompt: &str) -> Option<PathBuf> {
            super::super::SAVE_PANELS
                .with(|log| log.borrow_mut().push((PathBuf::new(), message.into(), prompt.into())));
            super::super::SAVE_TO.with(|path| path.take())
        }
        pub fn choose_save_path(_: (), dir: &Path, name: &str, ext: &str) -> Option<PathBuf> {
            if ext == "md" && name == super::super::tr(super::super::Msg::HistoryOcrDefaultName) {
                return Some(dir.join("history.md"));
            }
            super::super::SAVE_PANELS.with(|log| log.borrow_mut().push((dir.into(), name.into(), ext.into())));
            super::super::SAVE_TO.with(|path| path.take())
        }
    }
}
mod lumora_doc {
    pub fn write_atomic(path: &std::path::Path, text: &[u8]) -> Result<(), ()> {
        if path.starts_with(std::env::temp_dir()) {
            super::FILE_WRITES.with(|w| w.set(w.get() + 1));
            return lumora_core::lumora_doc::write_atomic(path, text).map_err(|_| ());
        }
        assert_eq!(path, std::path::Path::new("virtual/history.md"));
        super::EXPORTS.with(|files| files.borrow_mut().push(String::from_utf8(text.to_vec()).unwrap()));
        Ok(())
    }
}
// Only Vision and image decoding are simulated for single-item text copy.
mod objc2 {
    pub mod rc {
        pub fn autoreleasepool<T>(work: impl FnOnce(()) -> T) -> T {
            work(())
        }
    }
}
fn full_image(_: &Path, _: ItemKind) -> Option<()> {
    Some(())
}
thread_local! {
    static RECOGNIZED: RefCell<Option<String>> = RefCell::new(None);
}
mod lumora_capture {
    pub mod image {
        pub fn pixel_size(_: &()) -> (usize, usize) {
            (1200, 900)
        }
    }
    pub mod ocr {
        pub fn recognize_boxes_sync(_: &()) -> Result<Vec<lumora_core::ocr::TextBox>, ()> {
            super::super::ocr_table::BOXES.take().ok_or(())
        }
        pub fn recognize_sync(_: &()) -> Result<String, ()> {
            super::super::RECOGNIZED.with(|value| value.take().ok_or(()))
        }
    }
    pub mod clipboard {
        use super::super::{FAIL_WRITE, WRITES};
        pub fn change_count() -> isize {
            WRITES.with(|w| w.borrow().len() as isize)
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
fn utility() -> Queue {
    Queue
}
fn user_initiated() -> Queue {
    Queue
}
struct PreferenceQueue;
fn preference_queue() -> PreferenceQueue {
    PreferenceQueue
}
impl PreferenceQueue {
    fn exec_async(&self, work: impl FnOnce() + Send + 'static) {
        // finish_work pops from the end. Preferences execute in click order.
        WORK.with(|w| w.borrow_mut().insert(0, Box::new(work)));
    }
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

fn click_favorites(app: &Rc<App>, s: &Rc<State>) {
    s.set_favorites();
    app.dispatch_favorite(s.favorite_event.take().unwrap());
}

fn click_unfavorite(app: &Rc<App>, s: &Rc<State>) {
    s.unfavorite_checked();
    app.dispatch_favorite(s.favorite_event.take().unwrap());
}

fn assert_unfavorite_button(s: &State, count: usize, help: Msg) {
    assert!(s.unfavorite_checked.enabled.get());
    assert_eq!(s.unfavorite_checked.stringValue(), trf(Msg::HistoryUnfavoriteChecked, &[&count]));
    assert_eq!(*s.unfavorite_checked.tip.borrow(), tr(help));
    assert_eq!(*s.unfavorite_checked.help.borrow(), tr(help));
}

#[test]
fn unfavorite_checked_removes_only_filtered_stars_across_mixed_pages() {
    for lang in Language::ALL {
        set_language(lang);
        let total = PAGE * 2 + 4;
        let (app, s) = tag_window(total, false);
        let mut expected = (*app.history.borrow().snapshot).clone();
        s.choose_tag(3); // alpha excludes the first star
        assert_eq!(s.search.borrow().len(), total - 1);
        for index in [0, 1, PAGE + 1, PAGE * 2] {
            s.search.borrow_mut().set_selected(index, true);
        }
        s.update_selection_summary(&s.search.borrow());
        assert_eq!(s.limit.get(), PAGE);
        assert_unfavorite_button(&s, 2, Msg::HistoryUnfavoriteCheckedHelp);
        assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&2]));
        s.unfavorite_checked();
        let action = s.favorite_event.take().unwrap();
        let HistoryAction::SetFavorites { paths, favorite: false } = &action else { panic!("expected removal") };
        assert_eq!(paths.len(), 2);
        for index in [2, PAGE + 2] {
            assert!(paths.contains(&expected[index].path));
            expected[index].favorite = false;
        }
        app.dispatch_favorite(action);
        finish_work();
        assert!(app.notices.borrow().is_empty());
        deliver(&app, 0);
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, expected);
        assert_eq!(*app.history.borrow().snapshot, expected);
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryFavoritesRemoved), trf(Msg::HistoryFavoritesChangedCount, &[&2]))]
        );
        assert_status(&s, 0, [total - 1, total / 2 - 3, 0, total - 1]);
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&4]));
        assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&4]));
        assert_unfavorite_button(&s, 0, Msg::HistoryUnfavoriteCheckedNoFavorites);
        finish_tag_test(&app);
    }
}

#[test]
fn unfavorite_checked_refreshes_both_favorite_filters_and_overview() {
    for checkbox in [false, true] {
        let total = PAGE * 2 + 3;
        let (app, s) = tag_window(total, false);
        if checkbox {
            s.search.borrow_mut().set_favorites_only(true);
            s.rebuild();
        } else {
            s.update_status(HistoryStatus::Favorites);
        }
        let count = PAGE + 2;
        assert_eq!(s.search.borrow().len(), count);
        s.select_all(true);
        s.toggle_selection(PAGE, false);
        assert_unfavorite_button(&s, count - 1, Msg::HistoryUnfavoriteCheckedHelp);
        click_unfavorite(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
        assert_eq!(s.search.borrow().get(0).unwrap().path, app.history.borrow().snapshot[PAGE * 2].path);
        assert!(s.search.borrow().selected().is_empty());
        assert_unfavorite_button(&s, 0, Msg::HistoryUnfavoriteCheckedNone);
        if checkbox {
            assert_status(&s, 0, [1, 1, 0, 1]);
        } else {
            assert_status(&s, 1, [total, 1, 0, total]);
        }
        let (now, day) = local_clock();
        let overview = s.search.borrow().overview(now, day);
        assert_eq!((overview.library.favorites, overview.filtered.favorites), (1, 1));
        assert_eq!(
            s.overview_library.stringValue(),
            State::overview_line(Msg::HistoryOverviewLibrary, overview.library)
        );
        assert_eq!(
            s.overview_filtered.stringValue(),
            State::overview_line(Msg::HistoryOverviewFiltered, overview.filtered)
        );
        s.select_all(true);
        click_unfavorite(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert!(s.selection_bar.hidden.get());
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&0]));
        assert_eq!(s.overview_filtered.stringValue(), tr(Msg::HistoryOverviewNoResults));
        assert_unfavorite_button(&s, 0, Msg::HistoryUnfavoriteCheckedNoMatches);
        finish_tag_test(&app);
    }
}

#[test]
fn unfavorite_checked_distinguishes_empty_states_without_writing_in_all_languages() {
    let (app, s) = tag_window(PAGE + 3, false);
    let before = app.history.borrow().snapshot.clone();
    s.loading.set(true);
    s.update_selection_summary(&s.search.borrow());
    assert!(!s.unfavorite_checked.enabled.get());
    s.unfavorite_checked();
    assert!(s.favorite_event.borrow().is_none());
    s.loading.set(false);
    for lang in Language::ALL {
        set_language(lang);
        s.show_all_captures();
        app.relabel_history();
        let mut messages = HashSet::new();
        for reason in [
            Msg::HistoryUnfavoriteCheckedNone,
            Msg::HistoryUnfavoriteCheckedNoFavorites,
            Msg::HistoryUnfavoriteCheckedNoMatches,
        ] {
            if reason == Msg::HistoryUnfavoriteCheckedNoFavorites {
                s.toggle_selection(1, true);
                s.toggle_selection(PAGE + 1, true);
            } else if reason == Msg::HistoryUnfavoriteCheckedNoMatches {
                s.update_query("absent-from-every-capture");
                assert!(s.selection_bar.hidden.get());
            }
            assert_unfavorite_button(&s, 0, reason);
            assert!(messages.insert(tr(reason)));
            click_unfavorite(&app, &s);
            assert_eq!(app.warnings.take(), [tr(reason)]);
            assert!(WORK.with(|work| work.borrow().is_empty()));
            assert!(MAIN.with(|main| main.borrow().is_empty()));
        }
    }
    assert!(!app.index_path.exists());
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert!(Rc::ptr_eq(&before, &app.history.borrow().snapshot));
    assert_eq!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items, *before);
    finish_tag_test(&app);
}

#[test]
fn unfavorite_checked_rechecks_dates_and_counts_repeated_paths_once() {
    let (app, s) = tag_window(PAGE + 3, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[PAGE].path = rows[0].path.clone();
    rows[PAGE + 2].created_at = MIDNIGHT - 6 * 86400 - 1;
    {
        let h = app.history.borrow();
        let mut shared = h.index.lock().unwrap();
        shared.index.as_mut().unwrap().items = rows.clone();
        shared.revision = 2;
    }
    app.history_loaded((rows.clone(), 2));
    s.update_time_range(HistoryTimeRange::Last7Days);
    s.show_more(s.grid_revision.get());
    for index in [0, PAGE, PAGE + 1, PAGE + 2] {
        s.toggle_selection(index, true);
    }
    assert_unfavorite_button(&s, 2, Msg::HistoryUnfavoriteCheckedHelp);
    NOW.with(|now| now.set(MIDNIGHT));
    click_unfavorite(&app, &s);
    assert_eq!(s.search.borrow().selected().len(), 2);
    assert_unfavorite_button(&s, 1, Msg::HistoryUnfavoriteCheckedHelp);
    finish_work();
    deliver(&app, 0);
    rows[0].favorite = false;
    rows[PAGE].favorite = false;
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryFavoritesRemoved), trf(Msg::HistoryFavoritesChangedCount, &[&1]))]);
    finish_tag_test(&app);
}

#[test]
fn unfavorite_checked_freezes_display_order_and_preserves_literal_paths_and_index_order() {
    for (sort, order) in [
        (HistorySort::NewestFirst, [0, PAGE, PAGE + 2]),
        // The duplicate at PAGE + 4 appears first when sorted oldest first.
        (HistorySort::OldestFirst, [0, PAGE + 2, PAGE]),
        (HistorySort::FileName, [PAGE, PAGE + 2, 0]),
    ] {
        let (app, s) = tag_window(PAGE + 5, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        rows[0].path = "virtual/z\\name\t\"圖\"\r\n.png".into();
        rows[PAGE].path = "virtual/b/a\u{2028}same.png".into();
        rows[PAGE + 2].path = "virtual/a/a\u{2028}same.png".into();
        rows[PAGE + 4].path = rows[0].path.clone();
        // Duplicate the later path in an unstarred row. It must not decide
        // where the starred copy appears in the command.
        rows[1].path = rows[PAGE + 2].path.clone();
        {
            let h = app.history.borrow();
            let mut index = h.index.lock().unwrap();
            index.index.as_mut().unwrap().items = rows.clone();
            index.revision = 2;
        }
        app.history_loaded((rows.clone(), 2));
        for index in [PAGE + 2, 3, 0, PAGE] {
            s.toggle_selection(index, true);
        }
        choose_sort(&s, sort);
        assert_unfavorite_button(&s, 3, Msg::HistoryUnfavoriteCheckedHelp);
        s.unfavorite_checked();
        let action = s.favorite_event.take().unwrap();
        let HistoryAction::SetFavorites { paths, favorite: false } = &action else { panic!("expected removal") };
        let expected = order.map(|i| rows[i].path.clone());
        assert_eq!(paths, &expected, "{sort:?}");
        s.select_all(false);
        choose_sort(&s, HistorySort::OldestFirst);
        s.toggle_selection(6, true); // a different star after queuing
        app.dispatch_favorite(action);
        finish_work();
        deliver(&app, 0);
        for i in [0, PAGE, PAGE + 2, PAGE + 4] {
            rows[i].favorite = false;
        }
        assert_eq!(HistoryIndex::load(&app.index_path).unwrap().items, rows);
        assert_eq!(*app.history.borrow().snapshot, rows);
        assert_eq!(s.search.borrow().selected(), &HashSet::from([rows[PAGE - 2].path.clone()]));
        assert_unfavorite_button(&s, 1, Msg::HistoryUnfavoriteCheckedHelp);
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryFavoritesRemoved), trf(Msg::HistoryFavoritesChangedCount, &[&3]))]
        );
        finish_tag_test(&app);
    }
}

#[test]
fn unfavorite_checked_reports_committed_changes_even_when_preview_is_stale() {
    for already_removed in [1, 2] {
        let (app, s) = tag_window(4, false);
        s.select_all(true);
        let paths =
            app.history.borrow().snapshot.iter().step_by(2).take(already_removed).map(|r| r.path.clone()).collect();
        app.dispatch_favorite(HistoryAction::SetFavorites { paths, favorite: false });
        finish_work(); // first save committed, but the window still shows two stars
        assert_unfavorite_button(&s, 2, Msg::HistoryUnfavoriteCheckedHelp);
        click_unfavorite(&app, &s);
        finish_work();
        deliver(&app, 1);
        deliver(&app, 0);
        let changed = 2 - already_removed;
        let title = if changed == 0 { Msg::HistoryFavoritesUnchanged } else { Msg::HistoryFavoritesRemoved };
        assert_eq!(app.notices.take(), [(tr(title), trf(Msg::HistoryFavoritesChangedCount, &[&changed]))]);
        assert_status(&s, 0, [4, 0, 0, 4]);
        assert_unfavorite_button(&s, 0, Msg::HistoryUnfavoriteCheckedNoFavorites);
        finish_tag_test(&app);
    }
}

#[test]
fn unfavorite_checked_failed_save_preserves_stars_and_counts() {
    let (app, s) = tag_window(PAGE + 2, true);
    let before = app.history.borrow().snapshot.clone();
    for index in [0, 1, PAGE] {
        s.toggle_selection(index, true);
    }
    click_unfavorite(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteFailed)]);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert_eq!(app.history.borrow().index.lock().unwrap().index.as_ref().unwrap().items, *before);
    assert!(Rc::ptr_eq(&before, &app.history.borrow().snapshot));
    assert_unfavorite_button(&s, 2, Msg::HistoryUnfavoriteCheckedHelp);
    assert_status(&s, 0, [PAGE + 2, PAGE / 2 + 1, 0, PAGE + 2]);
    finish_tag_test(&app);
}

#[test]
fn unfavorite_checked_empty_hint_does_not_hide_a_committed_removal() {
    for use_toggle in [false, true] {
        for queued in [false, true] {
            let (app, s) = tag_window(4, false);
            s.update_status(HistoryStatus::Favorites);
            s.select_all(true);
            click_unfavorite(&app, &s);
            finish_work();
            s.select_all(false);
            if use_toggle {
                s.set_favorites();
            } else {
                s.unfavorite_checked();
            }
            let hint = s.favorite_event.take().unwrap();
            if queued {
                app.events.borrow_mut().push(UiEvent::History(hint));
                deliver(&app, 0);
                let UiEvent::History(hint) = app.events.borrow_mut().pop().unwrap();
                app.dispatch_favorite(hint);
            } else {
                app.dispatch_favorite(hint);
                deliver(&app, 0);
            }
            let message = if use_toggle { Msg::HistoryFavoriteNone } else { Msg::HistoryUnfavoriteCheckedNone };
            assert_eq!(app.warnings.take(), [tr(message)]);
            assert!(WORK.with(|work| work.borrow().is_empty()));
            assert_eq!(s.search.borrow().len(), 0, "committed removal missing, toggle={use_toggle}, queued={queued}");
            assert!(app.notices.borrow().is_empty());
            assert_status(&s, 1, [4, 0, 0, 4]);
            assert_unfavorite_button(&s, 0, Msg::HistoryUnfavoriteCheckedNoMatches);
            assert_eq!(app.history.borrow().snapshot_revision, 2);
            finish_tag_test(&app);
        }
    }
}

#[test]
fn checked_favorites_preview_and_commit_mixed_pages_in_all_languages() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(PAGE * 2 + 3, false);
        let before = app.history.borrow().snapshot.clone();
        let checked = [0, 1, PAGE + 1, PAGE * 2];
        for i in checked {
            s.search.borrow_mut().set_selected(i, true);
        }
        s.update_selection_summary(&s.search.borrow());
        assert_eq!(s.limit.get(), PAGE);
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&4]));
        for (title, help, result, count, favorite) in [
            (Msg::HistoryFavoriteSelected, Msg::HistoryFavoriteSelectedHelp, Msg::HistoryFavoritesAdded, 2, true),
            (
                Msg::HistoryUnfavoriteSelected,
                Msg::HistoryUnfavoriteSelectedHelp,
                Msg::HistoryFavoritesRemoved,
                4,
                false,
            ),
        ] {
            assert_eq!(s.favorite_selected.stringValue(), trf(title, &[&count]));
            assert_eq!(*s.favorite_selected.help.borrow(), tr(help));
            assert_eq!(*s.favorite_selected.tip.borrow(), tr(help));
            assert!(s.favorite_selected.enabled.get());
            click_favorites(&app, &s);
            assert_eq!(app.history.borrow().pending_preferences, 1);
            finish_work();
            assert!(app.notices.borrow().is_empty());
            deliver(&app, 0);
            assert_eq!(app.notices.take(), [(tr(result), trf(Msg::HistoryFavoritesChangedCount, &[&count]))]);
            assert!(app.warnings.borrow().is_empty());
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            assert_eq!(saved.items, *app.history.borrow().snapshot);
            assert_eq!(s.search.borrow().selected().len(), checked.len());
            for (i, original) in before.iter().enumerate() {
                let mut expected = original.clone();
                if checked.contains(&i) {
                    expected.favorite = favorite;
                }
                assert_eq!(saved.items[i], expected);
            }
        }
        assert_eq!(app.history.borrow().snapshot_revision, 3);
        finish_tag_test(&app);
    }
}

#[test]
fn checked_favorites_count_a_repeated_path_once_across_pages() {
    let last = PAGE * 2 + 1;
    let (app, s) = tag_window(last + 1, false);
    let mut rows = (*app.history.borrow().snapshot).clone();
    rows[PAGE + 1].path = rows[1].path.clone();
    // A different folder with the same filename is a separate capture.
    rows[last].path = PathBuf::from("other").join(rows[1].path.file_name().unwrap());
    {
        let h = app.history.borrow();
        let mut shared = h.index.lock().unwrap();
        shared.index.as_mut().unwrap().items = rows.clone();
        shared.revision = 2;
    }
    app.history_loaded((rows, 2));
    for i in [0, 1, PAGE + 1, last] {
        s.search.borrow_mut().set_selected(i, true);
    }
    s.update_selection_summary(&s.search.borrow());
    for (title, result, count, favorite) in [
        (Msg::HistoryFavoriteSelected, Msg::HistoryFavoritesAdded, 2, true),
        (Msg::HistoryUnfavoriteSelected, Msg::HistoryFavoritesRemoved, 3, false),
    ] {
        assert_eq!(s.search.borrow().selected().len(), 3);
        assert_eq!(s.favorite_selected.stringValue(), trf(title, &[&count]));
        click_favorites(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.notices.take(), [(tr(result), trf(Msg::HistoryFavoritesChangedCount, &[&count]))]);
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert_eq!(*app.history.borrow().snapshot, saved.items);
        for i in [0, 1, PAGE + 1, last] {
            assert_eq!(saved.items[i].favorite, favorite);
        }
    }
    s.select_all(true);
    assert_eq!(s.search.borrow().selected().len(), last);
    assert_eq!(s.select_all.stringValue(), tr(Msg::HistoryDeselectAll));
    let all = s.search.borrow().all_selected();
    s.select_all(!all);
    assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&0]));
    assert!(s.search.borrow().selected().is_empty());
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_repeated_tiles_share_checks_and_accessibility_labels() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(PAGE + 2, false);
        let mut rows = (*app.history.borrow().snapshot).clone();
        rows[PAGE + 1].path = rows[1].path.clone();
        rows[3].path = PathBuf::from("other").join(rows[1].path.file_name().unwrap());
        s.tiles.replace((0..rows.len()).map(|_| Tile::default()).collect());
        s.limit.set(PAGE * 2);
        app.history_loaded((rows, 2));
        s.focus.set(Some(PAGE + 1));
        for (index, checked, count) in [(1, true, 1), (PAGE + 1, false, 0)] {
            s.toggle_selection(index, checked);
            let tiles = s.tiles.borrow();
            for i in [1, PAGE + 1] {
                assert_eq!(tiles[i].check.state() == NSControlStateValueOn, checked);
                let search = s.search.borrow();
                let mut labels = HistoryLabels::new(lang);
                assert_eq!(*tiles[i].check.label.borrow(), labels.thumbnail(search.get(i).unwrap(), checked));
            }
            assert_eq!(tiles[3].check.state(), NSControlStateValueOff);
            assert_eq!(tiles[1].notifications.get(), 0);
            assert_eq!(tiles[PAGE + 1].notifications.get(), if checked { 1 } else { 2 });
            assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&count]));
        }
        finish_tag_test(&app);
    }
}

#[test]
fn checked_favorites_select_all_across_pages_then_leave_the_favorites_filter() {
    let (app, s) = tag_window(PAGE * 2 + 5, false);
    s.search.borrow_mut().set_favorites_only(true);
    s.rebuild();
    s.search.borrow_mut().set_all_selected(true);
    s.update_selection_summary(&s.search.borrow());
    let count = s.search.borrow().len();
    assert!(count > PAGE);
    assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryUnfavoriteSelected, &[&count]));
    click_favorites(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert!(s.search.borrow().is_empty());
    assert!(s.search.borrow().selected().is_empty());
    assert!(s.selection_bar.hidden.get());
    assert_eq!(
        app.notices.take(),
        [(tr(Msg::HistoryFavoritesRemoved), trf(Msg::HistoryFavoritesChangedCount, &[&count]))]
    );
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_empty_loading_and_elapsed_date_never_write() {
    let (app, s) = tag_window(4, false);
    s.loading.set(true);
    s.update_selection_summary(&s.search.borrow());
    assert!(!s.favorite_selected.enabled.get());
    s.set_favorites();
    assert!(s.favorite_event.borrow().is_none());
    s.loading.set(false);
    let before = app.history.borrow().snapshot.clone();
    for lang in Language::ALL {
        set_language(lang);
        app.relabel_history();
        assert!(s.favorite_selected.enabled.get());
        assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&0]));
        assert_eq!(*s.favorite_selected.tip.borrow(), tr(Msg::HistoryFavoriteNone));
        assert_eq!(*s.favorite_selected.help.borrow(), tr(Msg::HistoryFavoriteNone));
        click_favorites(&app, &s);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteNone)]);
    }
    s.update_time_range(HistoryTimeRange::Today);
    s.search.borrow_mut().set_all_selected(true);
    assert_eq!(s.search.borrow().selected().len(), 4);
    NOW.with(|now| now.set(MIDNIGHT));
    click_favorites(&app, &s);
    assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteNone)]);
    assert!(s.search.borrow().selected().is_empty());
    assert!(WORK.with(|work| work.borrow().is_empty()));
    assert!(MAIN.with(|work| work.borrow().is_empty()));
    assert!(!app.index_path.exists());
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert_eq!(*app.history.borrow().snapshot, *before);
    assert!(app.notices.borrow().is_empty());
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_empty_library_distinguishes_empty_click_from_zero_changes() {
    for lang in Language::ALL {
        set_language(lang);
        let (app, s) = tag_window(0, false);
        let initial = app.history.borrow().snapshot.clone();
        let redraws = s.redraws.get();
        assert!(s.selection_bar.hidden.get());
        assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryFavoriteSelected, &[&0]));
        click_favorites(&app, &s);
        assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteNone)]);
        assert!(WORK.with(|work| work.borrow().is_empty()));
        // A nonempty selection may disappear while the worker waits for the index.
        for favorite in [true, false] {
            app.dispatch_favorite(HistoryAction::SetFavorites { paths: vec!["virtual/gone.png".into()], favorite });
            finish_work();
            deliver(&app, 0);
            assert_eq!(
                app.notices.take(),
                [(tr(Msg::HistoryFavoritesUnchanged), trf(Msg::HistoryFavoritesChangedCount, &[&0]))]
            );
            assert!(Rc::ptr_eq(&initial, &app.history.borrow().snapshot));
            assert_eq!(s.redraws.get(), redraws);
            assert_eq!(app.history.borrow().snapshot_revision, 1);
            assert!(!app.index_path.exists());
        }
        assert!(app.warnings.borrow().is_empty());
        finish_tag_test(&app);
    }
}

#[test]
fn checked_favorites_rapid_repeat_publishes_the_commit_once_and_only_the_latest_count() {
    for first_callback in [0, 1] {
        let (app, s) = tag_window(PAGE + 13, false);
        s.search.borrow_mut().set_all_selected(true);
        click_favorites(&app, &s);
        click_favorites(&app, &s);
        finish_work();
        finish_work();
        deliver(&app, first_callback);
        assert_eq!(app.history.borrow().pending_preferences, 1);
        deliver(&app, 0);
        let saved = HistoryIndex::load(&app.index_path).unwrap();
        assert!(saved.items.iter().all(|row| row.favorite));
        assert_eq!(*app.history.borrow().snapshot, saved.items);
        assert_eq!(app.history.borrow().snapshot_revision, 2);
        assert_eq!(s.favorite_selected.stringValue(), trf(Msg::HistoryUnfavoriteSelected, &[&saved.items.len()]));
        assert_eq!(
            app.notices.take(),
            [(tr(Msg::HistoryFavoritesUnchanged), trf(Msg::HistoryFavoritesChangedCount, &[&0]))]
        );
        assert!(app.warnings.borrow().is_empty());
        finish_tag_test(&app);
    }
}

#[test]
fn checked_favorites_latest_failure_keeps_a_superseded_commit_visible() {
    for first_callback in [0, 1] {
        for batch in [false, true] {
            let (app, s) = tag_window(PAGE + 17, false);
            s.search.borrow_mut().set_all_selected(true);
            click_favorites(&app, &s);
            finish_work();
            let saved = HistoryIndex::load(&app.index_path).unwrap();
            if batch {
                // A directory as the destination forces a rollback of the second write.
                let paths = s.selected_paths();
                app.history_save_preferences(
                    Msg::HistoryFavoriteFailed,
                    PreferenceEdit::BatchFavorites { favorite: false },
                    move |index, file| index.save_favorites_count(file.parent().unwrap(), &paths, false),
                );
            } else {
                app.dispatch_favorite(HistoryAction::SetFavorite { path: "virtual/gone.png".into(), favorite: true });
            }
            finish_work();
            deliver(&app, first_callback);
            if first_callback == 0 {
                // The old callback must not publish its own snapshot or toast.
                assert_eq!(app.history.borrow().snapshot_revision, 1);
                assert!(app.warnings.borrow().is_empty());
            }
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteFailed)]);
            assert!(app.notices.borrow().is_empty());
            assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), saved);
            assert_eq!(app.history.borrow().snapshot_revision, 2);
            assert_eq!(*app.history.borrow().snapshot, saved.items);
            assert_eq!(s.search.borrow().selected_favorite_change(), (false, saved.items.len()));
            finish_tag_test(&app);
        }
    }
}

#[test]
fn checked_favorites_report_actual_changes_after_a_rescan_and_a_repeat() {
    let (app, s) = tag_window(PAGE + 4, false);
    s.search.borrow_mut().set_all_selected(true);
    let paths = s.selected_paths();
    click_favorites(&app, &s);
    s.search.borrow_mut().set_all_selected(false);
    // One row disappeared, and all but one of the survivors are now starred.
    {
        let h = app.history.borrow();
        let mut shared = h.index.lock().unwrap();
        let rows = &mut shared.index.as_mut().unwrap().items;
        rows.pop();
        for row in rows.iter_mut() {
            row.favorite = true;
        }
        rows[PAGE + 1].favorite = false;
        shared.revision += 1;
    }
    finish_work();
    set_language(Language::ZhHant);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryFavoritesAdded), trf(Msg::HistoryFavoritesChangedCount, &[&1]))]);
    assert!(s.search.borrow().selected().is_empty());
    let saved = HistoryIndex::load(&app.index_path).unwrap();
    assert_eq!(saved.items.len(), PAGE + 3);
    assert!(saved.items.iter().all(|item| item.favorite));
    app.dispatch_favorite(HistoryAction::SetFavorites { paths, favorite: true });
    finish_work();
    deliver(&app, 0);
    assert_eq!(
        app.notices.take(),
        [(tr(Msg::HistoryFavoritesUnchanged), trf(Msg::HistoryFavoritesChangedCount, &[&0]))]
    );
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    assert_eq!(HistoryIndex::load(&app.index_path).unwrap(), saved);
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_reversed_callbacks_and_newer_snapshots_do_not_replay_feedback() {
    let (app, s) = tag_window(10, false);
    s.search.borrow_mut().set_selected(1, true);
    click_favorites(&app, &s);
    finish_work();
    s.search.borrow_mut().set_all_selected(true);
    click_favorites(&app, &s);
    finish_work();
    deliver(&app, 1);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryFavoritesAdded), trf(Msg::HistoryFavoritesChangedCount, &[&4]))]);
    assert!(app.history.borrow().snapshot.iter().all(|row| row.favorite));
    assert_eq!(app.history.borrow().snapshot_revision, 3);
    click_favorites(&app, &s);
    finish_work();
    let newer = (*app.history.borrow().snapshot).clone();
    app.history_loaded((newer.clone(), 5));
    deliver(&app, 0);
    assert_eq!(*app.history.borrow().snapshot, newer);
    assert!(app.notices.borrow().is_empty());
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_ignore_a_callback_older_than_a_deferred_scan() {
    let (app, s) = tag_window(7, false);
    s.choose_tag(3);
    s.search.borrow_mut().set_all_selected(true);
    click_favorites(&app, &s);
    finish_work();
    app.dispatch_tag(rename(&s, "fresh", false).unwrap());
    finish_work();
    // The scan already sees both writes. The tag callback must redirect the
    // filter before the window can reconcile its checked paths.
    let newest = HistoryIndex::load(&app.index_path).unwrap().items;
    app.history_loaded((newest.clone(), 3));
    deliver(&app, 0);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert_eq!(app.history.borrow().pending_preferences, 1);
    deliver(&app, 0);
    assert_eq!(app.notices.take(), [(tr(Msg::HistoryTagRenamed), String::new())]);
    assert_eq!(*app.history.borrow().snapshot, newest);
    assert_eq!(s.search.borrow().tag_filter(), Some("fresh"));
    assert_eq!(s.search.borrow().selected_favorite_change(), (false, 6));
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_keep_writes_in_order_when_a_single_star_supersedes_the_batch() {
    let (app, s) = tag_window(5, false);
    let path = app.history.borrow().snapshot[0].path.clone();
    s.search.borrow_mut().set_all_selected(true);
    click_favorites(&app, &s);
    app.dispatch_favorite(HistoryAction::SetFavorite { path, favorite: false });
    finish_work();
    finish_work();
    deliver(&app, 1);
    deliver(&app, 0);
    let saved = HistoryIndex::load(&app.index_path).unwrap();
    assert!(!saved.items[0].favorite);
    assert!(saved.items[1..].iter().all(|item| item.favorite));
    assert_eq!(*app.history.borrow().snapshot, saved.items);
    assert!(app.notices.borrow().is_empty());
    assert!(app.warnings.borrow().is_empty());
    finish_tag_test(&app);
}

#[test]
fn checked_favorites_reject_stale_success_and_failure_on_empty_close_or_queued_click() {
    for fail in [false, true] {
        for interrupt in ["empty", "reopen", "rescan", "queued close", "queued star", "queued batch", "current"] {
            let (app, s) = tag_window(4, fail);
            s.search.borrow_mut().set_all_selected(true);
            let before = app.history.borrow().snapshot.clone();
            click_favorites(&app, &s);
            finish_work();
            match interrupt {
                "empty" => {
                    s.search.borrow_mut().set_all_selected(false);
                    click_favorites(&app, &s);
                    assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteNone)]);
                }
                "reopen" => {
                    app.history.borrow_mut().close_window();
                    app.history.borrow_mut().window = Some(HistoryWindow { state: window(HistoryTimeRange::All, &[]) });
                }
                "rescan" => app.history_loaded(((*before).clone(), 3)),
                "current" => {}
                kind => {
                    let action = match kind {
                        "queued close" => HistoryAction::Closed,
                        "queued star" => HistoryAction::SetFavorite { path: before[0].path.clone(), favorite: false },
                        _ => HistoryAction::SetFavorites { paths: vec![before[1].path.clone()], favorite: true },
                    };
                    app.events.borrow_mut().push(UiEvent::History(action));
                }
            }
            deliver(&app, 0);
            if fail {
                assert_eq!(*app.history.borrow().snapshot, *before);
                let h = app.history.borrow();
                let shared = h.index.lock().unwrap();
                assert_eq!(shared.revision, 1);
                assert_eq!(shared.index.as_ref().unwrap().items, *before);
            }
            if interrupt == "empty" && !fail {
                // The empty click suppresses feedback, but has no save of
                // its own to replace the committed snapshot.
                let h = app.history.borrow();
                assert_eq!(h.snapshot_revision, 2);
                assert_eq!(*h.snapshot, HistoryIndex::load(&app.index_path).unwrap().items);
                assert!(h.snapshot.iter().all(|row| row.favorite));
            } else if interrupt != "current" {
                let h = app.history.borrow();
                assert_eq!(h.snapshot_revision, if interrupt == "rescan" { 3 } else { 1 }, "{interrupt}");
                assert_eq!(*h.snapshot, *before);
            }
            if interrupt == "current" && fail {
                assert_eq!(app.warnings.take(), [tr(Msg::HistoryFavoriteFailed)]);
            }
            assert!(app.warnings.borrow().is_empty(), "{interrupt}");
            assert_eq!(app.notices.borrow().len(), usize::from(interrupt == "current" && !fail), "{interrupt}");
            finish_tag_test(&app);
        }
    }
}

#[test]
fn no_text_syncs_mutually_exclusive_controls_presets_and_empty_reset_in_every_language() {
    let (app, s) = tag_window(6, false);
    let mut data = (*app.history.borrow().snapshot).clone();
    data[0].ocr_text = Some("indexed".into());
    app.history_loaded((data, 2));
    s.update_text_filter(HistorySearch::set_text_only, true);
    assert_eq!(s.search.borrow().len(), 1);
    assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistoryTextPlaceholder));
    s.update_text_filter(HistorySearch::set_no_text, true);
    assert_eq!(s.search.borrow().len(), 5);
    assert_eq!(s.text_only.selected.get(), NSControlStateValueOff);
    s.update_text_filter(HistorySearch::set_text_only, true);
    assert_eq!(s.no_text.selected.get(), NSControlStateValueOff);
    assert_eq!(s.text_only.selected.get(), NSControlStateValueOn);
    s.update_text_filter(HistorySearch::set_no_text, true);
    s.search.borrow_mut().set_filter(Filter::Screenshots);
    s.search.borrow_mut().set_favorites_only(true);
    s.update_time_range(HistoryTimeRange::Today);
    s.update_untagged(true);
    s.update_query("missing");
    assert!(s.search.borrow().is_empty());
    assert!(!s.overview_copy.enabled.get());
    s.saved_filter_action(1);
    let saved = s.search.borrow().filters().clone();
    assert!(saved.no_text && saved.untagged_only);
    assert_eq!(s.saved_filters.saved.borrow().entries()[0].filters, saved);
    for lang in Language::ALL {
        set_language(lang);
        app.relabel_history();
        assert!(!s.empty_reset.hidden.get());
        assert_eq!(s.empty_reset.stringValue(), tr(Msg::HistoryShowAllCaptures));
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&0]));
        assert_eq!(s.no_text.stringValue(), tr(Msg::HistoryNoText));
        assert_eq!(*s.no_text.tip.borrow(), tr(Msg::HistoryNoTextHelp));
        assert_eq!(*s.no_text.help.borrow(), tr(Msg::HistoryNoTextHelp));
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistoryNoTextPlaceholder));
        assert_eq!(*s.search_field.label.borrow(), tr(Msg::HistoryNoTextPlaceholder));
        assert_eq!(
            s.overview_filtered.stringValue(),
            State::overview_line(Msg::HistoryOverviewUntaggedNoText, HistoryStats::default())
        );
        s.show_all_captures();
        assert_eq!(s.search.borrow().filters(), &history::HistoryFilters::default());
        assert_eq!(s.search.borrow().len(), 6);
        assert!(s.empty_reset.hidden.get() && s.empty_title.hidden.get() && s.empty_detail.hidden.get());
        assert_eq!(s.search_field.stringValue(), "");
        assert_eq!(*s.search_field.placeholder.borrow(), tr(Msg::HistorySearchPlaceholder));
        assert_eq!(s.type_filter.selected.get(), 0);
        assert_eq!(s.time_range.selected.get(), 0);
        for button in [&s.no_text, &s.text_only, &s.favorites_only, &s.tags.untagged] {
            assert_eq!(button.selected.get(), NSControlStateValueOff);
        }
        s.update_text_filter(HistorySearch::set_text_only, true);
        s.saved_filter_action(FIRST_FILTER);
        assert_eq!(s.search.borrow().filters(), &saved);
        assert_eq!(s.no_text.selected.get(), NSControlStateValueOn);
        assert_eq!(s.text_only.selected.get(), NSControlStateValueOff);
        assert_eq!(s.tags.untagged.selected.get(), NSControlStateValueOn);
        assert_eq!(s.search_field.stringValue(), "missing");
        assert_eq!(s.favorites_only.selected.get(), NSControlStateValueOn);
    }
    finish_tag_test(&app);
}

#[test]
fn no_text_explains_recordings_and_allows_reset_when_the_last_item_disappears() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut movie = rows(&[MIDNIGHT - 1]);
    movie[0].kind = ItemKind::Recording;
    movie[0].path = "virtual/clip.mov".into();
    w.set_snapshot(Rc::new(movie), 0, 0);
    s.search.borrow_mut().set_filter(Filter::Recordings);
    for lang in Language::ALL {
        set_language(lang);
        for setter in [HistorySearch::set_no_text, HistorySearch::set_text_only] {
            s.update_text_filter(setter, true);
            assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistoryRecordingTextHelp));
            assert!(!s.empty_detail.hidden.get() && !s.empty_reset.hidden.get());
        }
    }
    s.update_text_filter(HistorySearch::set_no_text, true);
    assert_eq!(
        s.overview_filtered.stringValue(),
        State::overview_line(Msg::HistoryOverviewNoText, HistoryStats::default())
    );
    s.show_all_captures();
    assert_eq!(s.search.borrow().len(), 1);
    assert_eq!(s.count.stringValue(), trf(Msg::HistoryCountOne, &[&1]));
    s.update_text_filter(HistorySearch::set_no_text, true);
    w.set_snapshot(Rc::new(vec![]), 0, 0);
    assert!(!s.empty_reset.hidden.get());
    s.show_all_captures();
    assert_eq!(s.search.borrow().filters(), &HistoryFilters::default());
    assert!(s.empty_reset.hidden.get());
}

#[test]
fn no_text_counts_all_pages_and_never_rechecks_hidden_paths_after_an_offscreen_swap() {
    let times: Vec<_> = (1..=PAGE * 2 + 4).map(|i| MIDNIGHT - i as u64).collect();
    let mut data = rows(&times);
    let hidden = PAGE * 2 + 1;
    data[0].ocr_text = Some("first".into());
    data[hidden].ocr_text = Some("indexed".into());
    data[PAGE + 1].ocr_text = Some("　 ".into());
    data[PAGE + 1].favorite = true;
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    s.limit.set(PAGE * 3);
    s.search.borrow_mut().set_all_selected(true);
    s.update_text_filter(HistorySearch::set_no_text, true);
    assert_eq!(s.limit.get(), PAGE);
    let total = data.len() - 2;
    let stats = HistoryStats { total, favorites: 1, last_7_days: total, ..Default::default() };
    assert_eq!(s.search.borrow().len(), total);
    assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&total]));
    assert!(s.search.borrow().all_selected());
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewNoText, stats));
    s.copy_overview();
    let before = s.copied.get().unwrap();
    assert_eq!((before.library.total, before.library.ocr_text, before.filtered), (data.len(), 2, stats));
    let redraws = s.redraws.get();
    data[PAGE + 1].ocr_text = Some("now read".into());
    data[hidden].ocr_text = None;
    w.set_snapshot(Rc::new(data.clone()), 0, 0);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().selected().len(), total - 1);
    assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&(total - 1)]));
    let filtered = HistoryStats { favorites: 0, ..stats };
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewNoText, filtered));
    s.copy_overview();
    assert_eq!(s.copied.get().unwrap(), HistoryOverview { filtered, ..before });
    s.update_text_filter(HistorySearch::set_no_text, false);
    let search = s.search.borrow();
    assert_eq!(search.len(), data.len());
    assert!(search.selected().contains(&data[PAGE * 2].path));
    for i in [0, PAGE + 1, hidden] {
        assert!(!search.selected().contains(&data[i].path));
    }
}

#[test]
fn no_text_pinned_snapshot_fallback_applies_only_to_the_originating_window() {
    for reopen in [false, true] {
        let (app, original) = tag_window(PAGE + 2, false);
        original.update_text_filter(HistorySearch::set_no_text, true);
        original.search.borrow_mut().set_all_selected(true);
        // A dialog holds a third reference, so the patch must take the
        // asynchronous full-snapshot path even though its revision is current.
        let pinned = app.history.borrow().snapshot.clone();
        let generation = app.history.borrow().generation.load(Ordering::SeqCst);
        let patch = {
            let history = app.history.borrow();
            let mut guard = history.index.lock().unwrap();
            let index = guard.index.as_mut().unwrap();
            let batch = vec![(PAGE, pinned[PAGE].clone(), "now indexed".into())];
            let (_, patch) = index.backfill_ocr_batch(batch, true);
            guard.revision = 2;
            OcrUpdate::Patch(patch.unwrap())
        };
        app.finish_history_ocr(generation, (Some(patch), 2));
        assert!(app.history.borrow().ocr_running);
        assert_eq!(original.search.borrow().len(), PAGE + 2);
        finish_work();
        let active = if reopen {
            app.history.borrow_mut().close_window();
            let next = window(HistoryTimeRange::All, &[]);
            app.history.borrow_mut().window = Some(HistoryWindow { state: next.clone() });
            app.history_loaded((pinned.as_ref().clone(), 1));
            next.update_text_filter(HistorySearch::set_no_text, true);
            next.choose_tag(3); // alpha, all except the first row
            next.search.borrow_mut().set_selected(PAGE - 1, true);
            next
        } else {
            original
        };
        deliver(&app, 0);
        assert!(!app.history.borrow().ocr_running);
        assert!(active.search.borrow().filters().no_text);
        assert_eq!(active.search.borrow().len(), PAGE + 1);
        if reopen {
            assert_eq!(app.history.borrow().snapshot_revision, 1);
            assert_eq!(active.search.borrow().tag_filter(), Some("alpha"));
            assert_eq!(active.selected_paths(), vec![pinned[PAGE].path.clone()]);
        } else {
            assert_eq!(app.history.borrow().snapshot_revision, 2);
            assert!(active.search.borrow().all_selected());
            assert!(!active.search.borrow().selected().contains(&pinned[PAGE].path));
        }
        active.copy_overview();
        let overview = active.copied.get().unwrap();
        assert_eq!(overview.library.ocr_text, usize::from(!reopen));
        assert_eq!(overview.filtered.total, PAGE + 1);
        assert_eq!(
            active.overview_filtered.stringValue(),
            State::overview_line(Msg::HistoryOverviewNoText, overview.filtered)
        );
        assert!(pinned[PAGE].ocr_text.is_none());
        finish_tag_test(&app);
    }
}

#[test]
fn no_text_reopened_window_ignores_old_ocr_then_tracks_current_backfill_and_focus() {
    let (app, previous) = tag_window(PAGE + 2, false);
    previous.update_text_filter(HistorySearch::set_text_only, true);
    let old = app.history.borrow().generation.load(Ordering::SeqCst);
    let data = (*app.history.borrow().snapshot).clone();
    app.history.borrow_mut().close_window();
    let s = window(HistoryTimeRange::All, &[]);
    s.update_text_filter(HistorySearch::set_no_text, true);
    app.history.borrow_mut().window = Some(HistoryWindow { state: s.clone() });
    app.history_loaded((data.clone(), 1));
    s.search.borrow_mut().set_all_selected(true);
    s.focus.set(Some(1));
    let current = app.history.borrow().generation.load(Ordering::SeqCst);
    assert_ne!(current, old);
    let before = s.overview_filtered.stringValue();
    let redraws = s.redraws.get();
    app.finish_history_ocr(old, (Some(OcrUpdate::Full(Vec::new())), 2));
    let patch = || {
        let mut index = HistoryIndex::default();
        index.items = data.clone();
        let batch = vec![(0, data[0].clone(), "read".into()), (PAGE, data[PAGE].clone(), " ".into())];
        OcrUpdate::Patch(index.backfill_ocr_batch(batch, true).1.unwrap())
    };
    app.finish_history_ocr(old, (Some(patch()), 2));
    assert_eq!(app.history.borrow().snapshot_revision, 1);
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.overview_filtered.stringValue(), before);
    assert_eq!(s.search.borrow().selected().len(), data.len());
    assert_eq!(s.no_text.selected.get(), NSControlStateValueOn);
    app.finish_history_ocr(current, (Some(patch()), 2));
    assert_eq!(app.history.borrow().snapshot_revision, 2);
    assert_eq!(s.focus.get(), Some(0));
    assert_eq!(s.search.borrow().get(0), Some(&data[1]));
    assert_eq!(s.search.borrow().len(), PAGE + 1);
    assert!(s.search.borrow().all_selected());
    s.copy_overview();
    let after = s.copied.get().unwrap();
    assert_eq!((after.library.ocr_text, after.filtered.total, after.filtered.ocr_text), (1, PAGE + 1, 0));
    assert_eq!(s.overview_filtered.stringValue(), State::overview_line(Msg::HistoryOverviewNoText, after.filtered));
    finish_tag_test(&app);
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
                (
                    &state.selected_ocr_list_copy,
                    Msg::HistoryCopySelectedOcr,
                    Msg::HistoryCopySelectedOcrHelp,
                    Msg::HistorySelectedOcrNone,
                ),
                (
                    &state.selected_json_copy,
                    Msg::HistoryCopySelectedJson,
                    Msg::HistoryCopySelectedJsonHelp,
                    Msg::HistorySelectedJsonNone,
                ),
                (
                    &state.selected_tsv_copy,
                    Msg::HistoryCopySelectedTsv,
                    Msg::HistoryCopySelectedTsvHelp,
                    Msg::HistorySelectedTsvNoMatches,
                ),
                (
                    &state.selected_csv_copy,
                    Msg::HistoryCopySelectedCsv,
                    Msg::HistoryCopySelectedCsvHelp,
                    Msg::HistorySelectedCsvNoMatches,
                ),
                (
                    &state.selected_paths_copy,
                    Msg::HistoryCopySelectedPaths,
                    Msg::HistoryCopySelectedPathsHelp,
                    Msg::HistorySelectedPathsNoMatches,
                ),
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
                WRITES.with(|w| assert_eq!(w.borrow().last(), Some(&text)));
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

fn click_json(app: &App, state: &Rc<State>) {
    state.copy_selected_json();
    app.dispatch_checked_copy(state.json_event.take().unwrap());
}

fn click_tsv(app: &App, state: &Rc<State>) {
    state.copy_selected_tsv();
    app.dispatch_checked_copy(state.tsv_event.take().unwrap());
}

fn click_csv(app: &App, state: &Rc<State>) {
    state.copy_selected_csv();
    app.dispatch_checked_copy(state.csv_event.take().unwrap());
}

fn click_paths(app: &App, state: &Rc<State>) {
    state.copy_selected_paths();
    app.dispatch_checked_copy(state.paths_event.take().unwrap());
}

#[test]
fn checked_paths_freeze_filtered_pages_and_escape_only_inside_each_path() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let mut data = rows(&(0..=PAGE as u64 + 2).rev().collect::<Vec<_>>());
    data[0].path = "virtual/excluded.png".into();
    data[1].path = "/virtual/选中/last\nrow\t\\n.png".into();
    data[PAGE + 2].path = "/virtual/选中/first\r\n\u{85}\u{2028}\u{2029}.mov".into();
    data[PAGE + 2].kind = ItemKind::Recording;
    for item in &mut data[1..] {
        item.tags.insert("keep".into());
    }
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_tag_filter(Some("keep"));
    s.rebuild();
    assert_eq!(s.search.borrow().len(), PAGE + 2);
    s.select_all(true);
    choose_sort(&s, HistorySort::OldestFirst);
    s.toggle_selection(1, false);
    let checked = s.search.borrow().selected().clone();
    assert_eq!(checked.len(), PAGE + 1);
    assert_eq!(s.limit.get(), PAGE);
    s.copy_selected_paths();
    assert_eq!(s.search.borrow().selected(), &checked);
    choose_sort(&s, HistorySort::NewestFirst);
    s.update_query("absent");
    app.dispatch_checked_copy(s.paths_event.take().unwrap());
    finish_work();
    set_language(Language::ZhHant);
    deliver(&app, 0);
    let mut expected = vec![r"/virtual/选中/first\r\n\u0085\u2028\u2029.mov".to_string()];
    expected.extend((2..=PAGE).map(|i| format!("virtual/{i}.png")));
    expected.push(r"/virtual/选中/last\nrow\t\\n.png".to_string());
    assert_eq!(WRITES.with(|w| w.take()), [expected.join("\n")]);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedPathsCopied), trf(Msg::HistoryCount, &[&checked.len()]))]);
    assert!(app.warnings.borrow().is_empty());
}

#[test]
fn checked_paths_recount_distinct_paths_when_only_some_results_expire_before_click() {
    let app = Rc::new(App::default());
    let mut data = rows(&(1..=PAGE as u64 + 2).map(|i| MIDNIGHT - i).collect::<Vec<_>>());
    data[0].path = "virtual/z/same.png".into();
    data[PAGE].path = data[0].path.clone();
    data[PAGE + 1].path = "virtual/a/same.png".into();
    // At midnight only this checked result leaves the seven-day window.
    data.extend(rows(&[MIDNIGHT - 6 * 86400 - 1]));
    let data = Rc::new(data);
    for lang in Language::ALL {
        set_language(lang);
        for keep_pair in [true, false] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Last7Days, &[]);
            HistoryWindow { state: s.clone() }.set_snapshot(data.clone(), 0, 0);
            s.show_more(s.grid_revision.get());
            assert!(s.limit.get() > PAGE);
            if keep_pair {
                s.toggle_selection(PAGE + 1, true);
                s.toggle_selection(PAGE, true);
            }
            s.toggle_selection(PAGE + 2, true);
            let count = if keep_pair { 2 } else { 0 };
            assert_eq!(s.search.borrow().selected().len(), count + 1);
            NOW.with(|now| now.set(MIDNIGHT));
            click_paths(&app, &s);
            assert_eq!(s.search.borrow().len(), PAGE + 2);
            assert_eq!(s.search.borrow().selected().len(), count);
            assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&count]));
            finish_work();
            deliver(&app, 0);
            if keep_pair {
                // Display order differs from both the checkbox order and the full-path sort.
                assert_eq!(WRITES.with(|w| w.take()), ["virtual/z/same.png\nvirtual/a/same.png"]);
                assert_eq!(
                    app.notices.take(),
                    [(tr(Msg::HistorySelectedPathsCopied), trf(Msg::HistoryCount, &[&count]))]
                );
                assert!(app.warnings.borrow().is_empty());
            } else {
                assert!(WRITES.with(|w| w.borrow().is_empty()));
                assert!(app.notices.borrow().is_empty());
                assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedPathsNone)]);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn checked_paths_reject_empty_or_non_utf8_paths_without_writing_a_valid_prefix() {
    use std::os::unix::ffi::OsStringExt;
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("unchanged"));
    let invalid = std::ffi::OsString::from_vec(b"virtual/\xff.png".to_vec());
    for path in [PathBuf::new(), PathBuf::from(invalid)] {
        let mut data = rows(&[3, 2, 1]);
        data[1].path = path;
        let s = window(HistoryTimeRange::All, &[]);
        HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
        s.select_all(true);
        assert_eq!(s.search.borrow().selected().len(), 3);
        click_paths(&app, &s);
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
        assert!(app.notices.borrow().is_empty());
        WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["unchanged"]));
    }
}

#[test]
fn checked_paths_explain_unchecked_or_expired_results_and_cancel_older_writes() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("unchanged"));
    for lang in Language::ALL {
        set_language(lang);
        for expired in [false, true] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
            s.loading.set(true);
            s.update_selection_controls(&s.search.borrow());
            assert!(!s.selected_paths_copy.enabled.get());
            s.copy_selected_paths();
            assert!(s.paths_event.borrow().is_none());
            s.loading.set(false);
            click_csv(&app, &s);
            finish_work();
            let expected = if expired {
                NOW.with(|now| now.set(MIDNIGHT));
                Msg::HistorySelectedPathsNoMatches
            } else {
                s.select_all(false);
                Msg::HistorySelectedPathsNone
            };
            click_paths(&app, &s);
            assert!(s.selected_paths_copy.enabled.get());
            assert_eq!(*s.selected_paths_copy.tip.borrow(), tr(expected));
            assert_eq!(*s.selected_paths_copy.help.borrow(), tr(expected));
            finish_work();
            deliver(&app, 0);
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(expected)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["unchanged"]));
        }
    }
}

#[test]
fn checked_paths_respect_intervening_clipboard_changes_newer_requests_and_write_failure() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[1]);
    s.copy_selected_paths();
    assert!(lumora_capture::clipboard::copy_text("external"));
    app.dispatch_checked_copy(s.paths_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    click_paths(&app, &s);
    finish_work();
    click_paths(&app, &s);
    finish_work();
    FAIL_WRITE.with(|f| f.set(true));
    deliver(&app, 1);
    FAIL_WRITE.with(|f| f.set(false));
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["external"]);
    assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
    assert!(app.notices.borrow().is_empty());
    click_paths(&app, &s);
    finish_work();
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["virtual/1.png"]);
    assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedPathsCopied), trf(Msg::HistoryCountOne, &[&1]))]);
}

#[test]
fn checked_paths_messages_and_readmes_explain_line_escapes() {
    use std::io::{BufRead, BufReader};
    for msg in [
        Msg::HistoryCopySelectedPaths,
        Msg::HistoryCopySelectedPathsHelp,
        Msg::HistorySelectedPathsNone,
        Msg::HistorySelectedPathsNoMatches,
        Msg::HistorySelectedPathsCopied,
    ] {
        let translations: HashSet<_> = Language::ALL.iter().map(|&lang| msg.text(lang)).collect();
        assert_eq!(translations.len(), Language::ALL.len());
    }
    for lang in Language::ALL {
        assert_ne!(Msg::HistorySelectedPathsNone.text(lang), Msg::HistorySelectedPathsNoMatches.text(lang));
    }
    for (path, lang) in [("README.md", Language::En), ("README.zh-CN.md", Language::ZhHans)] {
        let title = format!("**{}**", Msg::HistoryCopySelectedPaths.text(lang));
        let mut lines = BufReader::new(std::fs::File::open(path).unwrap()).lines().map(Result::unwrap);
        let row = lines.find(|line| line.contains(&title)).unwrap();
        for escape in [r"\\", r"\t", r"\r", r"\n", r"\u2028"] {
            assert!(row.contains(escape));
        }
    }
}

#[test]
fn checked_csv_freezes_filtered_pages_before_dispatch_and_reports_the_count_at_delivery() {
    use std::fmt::Write;
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
    for item in &mut data {
        item.ocr_text = Some(" =keep,\"A\"\r\n字".into());
    }
    data[0].tags.insert("a,b".into());
    data[PAGE].favorite = true;
    data.extend(rows(&[999]));
    HistoryWindow { state: s.clone() }.set_snapshot(Rc::new(data), 0, 0);
    for (lang, count) in [(Language::En, 1), (Language::ZhHans, PAGE + 1), (Language::ZhHant, PAGE + 1)] {
        s.update_query("keep");
        choose_sort(&s, HistorySort::OldestFirst);
        if count == 1 {
            s.toggle_selection(0, true);
        } else {
            s.select_all(true);
        }
        assert_eq!(s.limit.get(), PAGE);
        let checked = s.search.borrow().selected().clone();
        s.copy_selected_csv();
        assert_eq!(s.search.borrow().selected(), &checked);
        s.update_query("absent");
        app.dispatch_checked_copy(s.csv_event.take().unwrap());
        finish_work();
        set_language(lang);
        deliver(&app, 0);
        let mut expected = String::from("file_name,created_at_utc,tags,favorite,ocr_text");
        for i in 0..count {
            let date = lumora_core::format::format_utc(i as u64).replace(' ', "T");
            let tags = if i == PAGE { r#""[""a,b""]""# } else { "[]" };
            write!(expected, "\r\n{i}.png,{date},{tags},{},\"' =keep,\"\"A\"\"\r\n字\"", i == 0).unwrap();
        }
        assert_eq!(WRITES.with(|w| w.take()), [expected]);
        let unit = if count == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
        assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedCsvCopied), trf(unit, &[&count]))]);
        assert!(app.warnings.borrow().is_empty());
    }
}

#[test]
fn checked_csv_handles_loading_unchecked_and_expired_results_without_overwriting_the_clipboard() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("unchanged"));
    for lang in Language::ALL {
        set_language(lang);
        for expired in [false, true] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
            s.loading.set(true);
            s.update_selection_controls(&s.search.borrow());
            assert!(!s.selected_csv_copy.enabled.get());
            s.copy_selected_csv();
            assert!(s.csv_event.borrow().is_none());
            s.loading.set(false);
            click_tsv(&app, &s);
            finish_work();
            let expected = if expired {
                NOW.with(|now| now.set(MIDNIGHT));
                Msg::HistorySelectedCsvNoMatches
            } else {
                s.select_all(false);
                Msg::HistorySelectedCsvNone
            };
            click_csv(&app, &s);
            assert!(s.selected_csv_copy.enabled.get());
            assert_eq!(*s.selected_csv_copy.help.borrow(), tr(expected));
            assert_eq!(*s.selected_csv_copy.tip.borrow(), tr(expected));
            finish_work();
            deliver(&app, 0);
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(expected)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["unchanged"]));
        }
    }
}

#[test]
fn checked_csv_protects_newer_copies_and_reports_write_failure() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[1]);
    s.copy_selected_csv();
    assert!(lumora_capture::clipboard::copy_text("external"));
    app.dispatch_checked_copy(s.csv_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert!(app.warnings.borrow().is_empty());
    click_csv(&app, &s);
    finish_work();
    click_csv(&app, &s);
    finish_work();
    FAIL_WRITE.with(|f| f.set(true));
    deliver(&app, 1);
    FAIL_WRITE.with(|f| f.set(false));
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["external"]);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
}

#[test]
fn checked_csv_messages_and_readmes_cover_the_format_and_formula_guard() {
    use std::io::{BufRead, BufReader};
    for msg in [
        Msg::HistoryCopySelectedCsv,
        Msg::HistoryCopySelectedCsvHelp,
        Msg::HistorySelectedCsvCopied,
        Msg::HistorySelectedCsvNone,
        Msg::HistorySelectedCsvNoMatches,
    ] {
        let translations: HashSet<_> = Language::ALL.iter().map(|&lang| msg.text(lang)).collect();
        assert_eq!(translations.len(), Language::ALL.len());
        assert!(translations.iter().all(|text| text.contains("CSV")));
    }
    for lang in Language::ALL {
        let help = Msg::HistoryCopySelectedCsvHelp.text(lang);
        assert!(help.contains("UTC") && help.contains("OCR"));
        assert_ne!(Msg::HistorySelectedCsvNone.text(lang), Msg::HistorySelectedCsvNoMatches.text(lang));
    }
    for (path, lang) in [("README.md", Language::En), ("README.zh-CN.md", Language::ZhHans)] {
        let title = format!("**{}**", Msg::HistoryCopySelectedCsv.text(lang));
        let mut lines = BufReader::new(std::fs::File::open(path).unwrap()).lines().map(Result::unwrap);
        let row = lines.find(|line| line.contains(&title)).unwrap();
        let mut rest = row.as_str();
        for field in ["file_name", "created_at_utc", "tags", "favorite", "ocr_text"] {
            rest = rest.split_once(&format!("`{field}`")).unwrap().1;
        }
        for term in ["ISO 8601", "JSON", "`=`", "`+`", "`-`", "`@`"] {
            assert!(row.contains(term), "{path} missing {term}");
        }
    }
}

#[test]
fn checked_tsv_copies_filtered_pages_at_click_time_and_localizes_the_count_at_delivery() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&(0..=PAGE as u64).rev().collect::<Vec<_>>());
    for item in &mut data {
        item.ocr_text = Some("keep\tA\r\nB\\n".into());
    }
    data[0].tags.insert("a\tb".into());
    data[PAGE].favorite = true;
    data.extend(rows(&[999]));
    w.set_snapshot(Rc::new(data), 0, 0);
    for (lang, count) in [(Language::En, 1), (Language::ZhHans, PAGE + 1), (Language::ZhHant, PAGE + 1)] {
        s.update_query("keep");
        choose_sort(&s, HistorySort::OldestFirst);
        if count == 1 {
            s.toggle_selection(0, true);
        } else {
            s.select_all(true);
        }
        assert_eq!(s.limit.get(), PAGE);
        s.copy_selected_tsv();
        assert_eq!(s.search.borrow().selected().len(), count);
        s.update_query("absent");
        app.dispatch_checked_copy(s.tsv_event.take().unwrap());
        finish_work();
        set_language(lang);
        deliver(&app, 0);
        let writes = WRITES.with(|w| w.take());
        assert_eq!(writes.len(), 1);
        let mut lines = writes[0].lines();
        assert_eq!(lines.next(), Some("file_name\tcreated_at_utc\ttags\tfavorite\tocr_text"));
        for i in 0..count {
            let fields: Vec<_> = lines.next().unwrap().split('\t').collect();
            assert_eq!(fields.len(), 5);
            assert_eq!(fields[0], format!("{i}.png"));
            assert_eq!(fields[2], if i == PAGE { r#"["a\tb"]"# } else { "[]" });
            assert_eq!(fields[3], if i == 0 { "true" } else { "false" });
            assert_eq!(fields[4], r"keep\tA\r\nB\\n");
        }
        assert_eq!(lines.next(), None);
        let unit = if count == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
        assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedTsvCopied), trf(unit, &[&count]))]);
        assert!(app.warnings.borrow().is_empty());
    }
}

#[test]
fn checked_tsv_distinguishes_unchecked_and_expired_results_and_cancels_pending_copies() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("unchanged"));
    for lang in Language::ALL {
        set_language(lang);
        for expired in [false, true] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
            s.loading.set(true);
            s.update_selection_controls(&s.search.borrow());
            assert!(!s.selected_tsv_copy.enabled.get());
            s.copy_selected_tsv();
            assert!(s.tsv_event.borrow().is_none());
            s.loading.set(false);
            click_json(&app, &s);
            finish_work();
            let expected = if expired {
                NOW.with(|now| now.set(MIDNIGHT));
                Msg::HistorySelectedTsvNoMatches
            } else {
                s.select_all(false);
                Msg::HistorySelectedTsvNone
            };
            click_tsv(&app, &s);
            assert!(s.selected_tsv_copy.enabled.get());
            assert_eq!(*s.selected_tsv_copy.help.borrow(), tr(expected));
            assert_eq!(*s.selected_tsv_copy.tip.borrow(), tr(expected));
            finish_work();
            deliver(&app, 1);
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(expected)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["unchanged"]));
        }
    }
}

#[test]
fn checked_tsv_respects_newer_clipboard_contents_and_reports_only_the_latest_failure() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[1]);
    s.copy_selected_tsv();
    assert!(lumora_capture::clipboard::copy_text("external"));
    app.dispatch_checked_copy(s.tsv_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert!(app.warnings.borrow().is_empty());
    click_tsv(&app, &s);
    finish_work();
    click_tsv(&app, &s);
    finish_work();
    FAIL_WRITE.with(|f| f.set(true));
    deliver(&app, 1);
    FAIL_WRITE.with(|f| f.set(false));
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["external"]);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
}

#[test]
fn checked_tsv_help_and_both_readmes_describe_the_clipboard_format() {
    for lang in Language::ALL {
        let help = Msg::HistoryCopySelectedTsvHelp.text(lang);
        assert!(help.contains("TSV") && help.contains("UTC") && help.contains("OCR"));
        for msg in [
            Msg::HistoryCopySelectedTsv,
            Msg::HistorySelectedTsvCopied,
            Msg::HistorySelectedTsvNone,
            Msg::HistorySelectedTsvNoMatches,
        ] {
            assert!(msg.text(lang).contains("TSV"));
        }
        assert_ne!(Msg::HistorySelectedTsvNone.text(lang), Msg::HistorySelectedTsvNoMatches.text(lang));
    }
    for (path, lang) in [("README.md", Language::En), ("README.zh-CN.md", Language::ZhHans)] {
        let readme = std::fs::read_to_string(path).unwrap();
        let title = format!("**{}**", Msg::HistoryCopySelectedTsv.text(lang));
        let row = readme.lines().find(|line| line.contains(&title)).unwrap();
        for term in
            ["file_name", "created_at_utc", "tags", "favorite", "ocr_text", "ISO 8601", r"\\", r"\t", r"\r", r"\n"]
        {
            assert!(row.contains(term), "{path} missing {term}");
        }
    }
}

#[test]
fn checked_json_freezes_distinct_paths_across_pages_and_counts_at_delivery() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let times: Vec<_> = (0..PAGE * 2 + 2).map(|i| MIDNIGHT - 1 - i as u64).collect();
    let mut data = rows(&times);
    data[1].path = "virtual/first.png".into();
    data[1].ocr_text = Some("  a\nb ".into());
    data[1].tags.insert("review".into());
    data[PAGE].path = data[1].path.clone();
    data[PAGE].ocr_text = Some("duplicate".into());
    data[PAGE * 2].path = "virtual/last.mov".into();
    data[PAGE * 2].kind = ItemKind::Recording;
    data[PAGE * 2].favorite = true;
    w.set_snapshot(Rc::new(data), 0, 0);
    for (click, delivery) in
        [(Language::En, Language::ZhHans), (Language::ZhHans, Language::ZhHant), (Language::ZhHant, Language::En)]
    {
        set_language(click);
        s.update_query("");
        s.toggle_selection(PAGE * 2, true);
        s.toggle_selection(PAGE, true);
        assert_eq!(s.limit.get(), PAGE);
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&2]));
        assert!(s.selected_json_copy.enabled.get());
        s.copy_selected_json();
        assert_eq!(s.search.borrow().selected().len(), 2);
        s.update_query("absent");
        app.dispatch_checked_copy(s.json_event.take().unwrap());
        finish_work();
        set_language(delivery);
        deliver(&app, 0);
        let writes = WRITES.with(|w| w.take());
        assert_eq!(writes.len(), 1);
        let json = &writes[0];
        assert_eq!(json.matches("\"file_name\"").count(), 2);
        assert!(json.find("first.png").unwrap() < json.find("last.mov").unwrap());
        assert!(json.contains("review") && json.contains("a b") && json.contains("null"));
        assert!(!json.contains("duplicate") && !json.contains("virtual"));
        assert_eq!(app.notices.take(), [(tr(Msg::HistorySelectedJsonCopied), trf(Msg::HistoryCount, &[&2]))]);
        assert!(app.warnings.borrow().is_empty());
        assert!(s.search.borrow().is_empty());
    }
}

#[test]
fn checked_json_empty_library_zero_checked_and_expired_selection_never_write() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("unchanged"));
    for lang in Language::ALL {
        set_language(lang);
        for case in ["empty", "unchecked", "expired"] {
            NOW.with(|now| now.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Today, if case == "empty" { &[] } else { &[MIDNIGHT - 1] });
            s.loading.set(true);
            s.update_selection_controls(&s.search.borrow());
            assert!(!s.selected_json_copy.enabled.get());
            s.copy_selected_json();
            assert!(s.json_event.borrow().is_none());
            s.loading.set(false);
            s.update_selection_controls(&s.search.borrow());
            if case == "empty" {
                assert!(s.selection_bar.hidden.get());
            } else {
                click_json(&app, &s);
                finish_work();
                if case == "expired" {
                    NOW.with(|now| now.set(MIDNIGHT));
                } else {
                    s.select_all(false);
                    assert!(s.selected_json_copy.enabled.get());
                }
            }
            click_json(&app, &s);
            assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&0]));
            assert_eq!(*s.selected_json_copy.help.borrow(), tr(Msg::HistorySelectedJsonNone));
            finish_work();
            if case != "empty" {
                deliver(&app, 0);
            }
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedJsonNone)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["unchanged"]));
        }
    }
}

#[test]
fn checked_json_repeated_clicks_only_deliver_the_latest_result_or_failure() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[3, 2, 1]);
    for lang in Language::ALL {
        set_language(lang);
        // The worker stack finishes the last pair in reverse order. Deliver the
        // winning callback (#2) either first or last, removing each as it runs.
        for order in [[2, 0, 0, 0], [0, 0, 1, 0]] {
            for fail in [false, true] {
                s.select_all(true);
                click_json(&app, &s);
                finish_work();
                s.select_all(false);
                click_json(&app, &s);
                finish_work();
                s.toggle_selection(1, true);
                click_json(&app, &s);
                click_json(&app, &s);
                finish_work();
                finish_work();
                FAIL_WRITE.with(|f| f.set(fail));
                for index in order {
                    deliver(&app, index);
                }
                FAIL_WRITE.with(|f| f.set(false));
                let writes = WRITES.with(|w| w.take());
                if fail {
                    assert!(writes.is_empty() && app.notices.borrow().is_empty());
                    assert_eq!(app.warnings.take(), [tr(Msg::TextCopyFailed)]);
                } else {
                    assert_eq!(writes.len(), 1);
                    assert!(writes[0].contains("2.png") && writes[0].contains("null"));
                    assert!(!writes[0].contains("3.png") && !writes[0].contains("1.png"));
                    assert_eq!(
                        app.notices.take(),
                        [(tr(Msg::HistorySelectedJsonCopied), trf(Msg::HistoryCountOne, &[&1]))]
                    );
                    assert!(app.warnings.borrow().is_empty());
                }
            }
        }
    }
}

#[test]
fn checked_json_respects_clipboard_changes_while_the_click_is_queued() {
    for checked in [true, false] {
        let app = Rc::new(App::default());
        let s = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
        s.select_all(checked);
        s.copy_selected_json();
        // The event sink queues the click. Another app can copy before drain_events.
        assert!(lumora_capture::clipboard::copy_text("external"));
        app.dispatch_checked_copy(s.json_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        assert_eq!(WRITES.with(|w| w.take()), ["external"]);
        assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    }
}

#[test]
fn checked_json_drops_late_success_and_warnings_after_close_or_new_copy() {
    for checked in [false, true] {
        for cause in ["clipboard", "reopen", "queued close", "queued copy", "other copy"] {
            let app = Rc::new(App::default());
            let s = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
            app.history.borrow_mut().window = Some(HistoryWindow { state: s.clone() });
            s.select_all(checked);
            click_json(&app, &s);
            finish_work();
            match cause {
                "clipboard" => assert!(lumora_capture::clipboard::copy_text("external")),
                "reopen" => {
                    app.history.borrow_mut().close_window();
                    app.history.borrow_mut().window = Some(HistoryWindow { state: window(HistoryTimeRange::All, &[]) });
                }
                "queued close" => app.events.borrow_mut().push(UiEvent::History(HistoryAction::Closed)),
                "queued copy" => {
                    app.events.borrow_mut().push(UiEvent::History(State::copy_text_action("virtual/a.png".into())))
                }
                _ => app.history_copy_overview(s.refresh_overview(), language()),
            }
            deliver(&app, 0);
            assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
            let writes = WRITES.with(|w| w.take());
            if cause == "clipboard" {
                assert_eq!(writes, ["external"]);
            } else {
                assert!(writes.is_empty());
            }
            if cause == "other copy" {
                finish_work();
                deliver(&app, 0);
                assert_eq!(app.notices.take()[0].0, tr(Msg::HistoryOverviewCopied));
                assert_eq!(WRITES.with(|w| w.take()).len(), 1);
            }
        }
    }
}

#[test]
fn checked_json_help_and_readmes_describe_the_same_button_and_fields() {
    for lang in Language::ALL {
        let help = Msg::HistoryCopySelectedJsonHelp.text(lang);
        assert!(help.contains("160") && help.contains("UTC") && help.contains("OCR"));
        for msg in [Msg::HistoryCopySelectedJson, Msg::HistorySelectedJsonCopied, Msg::HistorySelectedJsonNone] {
            assert!(msg.text(lang).contains("JSON"));
        }
    }
    for (path, lang, count, empty, newer) in [
        ("README.md", Language::En, "number copied", "clipboard unchanged", "newer clipboard contents"),
        ("README.zh-CN.md", Language::ZhHans, "复制条数", "剪贴板内容不变", "较新的剪贴板内容"),
    ] {
        let readme = std::fs::read_to_string(path).unwrap();
        let title = format!("**{}**", Msg::HistoryCopySelectedJson.text(lang));
        let row = readme.lines().find(|line| line.contains(&title)).unwrap();
        for term in [
            "file_name",
            "created_at_utc",
            "tags",
            "favorite",
            "ocr_summary",
            "160",
            "null",
            "ISO 8601",
            count,
            empty,
            newer,
        ] {
            assert!(row.contains(term), "{path} missing {term}");
        }
    }
}

#[test]
fn checked_ocr_click_freezes_only_checked_hits_across_pages_and_relabels_feedback() {
    let app = Rc::new(App::default());
    let mut data = rows(&(0..PAGE + 2).map(|i| APRIL - i as u64).collect::<Vec<_>>());
    for (i, item) in data.iter_mut().enumerate() {
        item.path = format!("virtual/plan-{i}.png").into();
        item.ocr_text = Some(format!("body {i}"));
    }
    data[1].tags.insert("first".into());
    data[PAGE].favorite = true;
    data[PAGE].kind = ItemKind::Recording;
    data[PAGE].path = "virtual/plan-clip.mov".into();
    data[PAGE + 1].path = "virtual/unmatched.png".into();
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data), 0, 0);
    for (click, delivery) in
        [(Language::En, Language::ZhHans), (Language::ZhHans, Language::ZhHant), (Language::ZhHant, Language::En)]
    {
        set_language(click);
        s.update_query("plan");
        assert_eq!(s.search.borrow().len(), PAGE + 1);
        s.search.borrow_mut().set_selected(PAGE, true);
        s.search.borrow_mut().set_selected(1, true);
        w.relabel();
        assert_eq!(s.limit.get(), PAGE);
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&2]));
        let button = &s.selected_ocr_list_copy;
        assert!(button.enabled.get());
        assert_eq!(*button.title.borrow(), tr(Msg::HistoryCopySelectedOcr));
        assert_ne!(*button.title.borrow(), *s.filtered_ocr_copy.title.borrow());
        assert_eq!(*button.tip.borrow(), tr(Msg::HistoryCopySelectedOcrHelp));
        assert_eq!(*button.help.borrow(), tr(Msg::HistoryCopySelectedOcrHelp));
        s.copy_selected_ocr();
        assert_eq!(s.search.borrow().selected().len(), 2);
        s.update_query("absent");
        set_language(delivery);
        app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        let writes = WRITES.with(|w| w.take());
        assert_eq!(writes.len(), 1);
        let md = &writes[0];
        let names: Vec<_> = md.lines().filter_map(|l| l.strip_prefix("## ")?.split_once(" · ").map(|p| p.1)).collect();
        assert_eq!(names, ["plan-1.png", "plan-clip.mov"]);
        assert!(md.contains("body 1\n") && md.contains("`first`"));
        assert_eq!(md.matches("body ").count(), 1);
        assert!(md.contains(Msg::HistoryOcrFavorite.text(click)));
        assert!(md.contains(Msg::HistoryOcrRecording.text(click)));
        assert_eq!(app.notices.take(), vec![(tr(Msg::HistorySelectedOcrCopied), String::new())]);
        assert!(app.warnings.borrow().is_empty());
    }
}

#[test]
fn checked_ocr_tracks_offscreen_reordering_then_clears_even_when_the_query_keeps_every_hit() {
    for lang in Language::ALL {
        set_language(lang);
        let app = Rc::new(App::default());
        let s = window(HistoryTimeRange::All, &[]);
        let w = HistoryWindow { state: s.clone() };
        let times: Vec<_> = (0..PAGE + 3).map(|i| MIDNIGHT - 1 - i as u64).collect();
        let mut data = rows(&times);
        for (i, name) in ["z", "unchecked", "a"].iter().enumerate() {
            data[PAGE + i].path = format!("virtual/{name}.png").into();
            data[PAGE + i].ocr_text = Some(format!("text {name}"));
        }
        w.set_snapshot(Rc::new(data.clone()), 0, 0);
        s.search.borrow_mut().set_selected(PAGE, true);
        s.search.borrow_mut().set_selected(PAGE + 2, true);
        s.update_selection_controls(&s.search.borrow());
        let redraws = s.redraws.get();
        data.swap(PAGE, PAGE + 2);
        data[PAGE].created_at = times[PAGE];
        data[PAGE + 2].created_at = times[PAGE + 2];
        data[PAGE].ocr_text = Some("updated".into());
        w.set_snapshot(Rc::new(data), 0, 0);
        assert_eq!(s.redraws.get(), redraws);
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&2]));
        assert_eq!(*s.selection_label.tip.borrow(), s.selection_label.stringValue());
        s.copy_selected_ocr();
        app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        WRITES.with(|w| {
            let writes = w.borrow();
            assert_eq!(writes.len(), 1);
            let md = &writes[0];
            assert_eq!(md.matches("## ").count(), 2);
            assert!(md.find("a.png").unwrap() < md.find("z.png").unwrap());
            assert!(md.contains("updated") && md.contains("text z"));
            assert!(!md.contains("unchecked") && !md.contains("text a"));
        });

        s.update_query("png");
        assert_eq!(s.search.borrow().len(), PAGE + 3);
        assert!(!s.selection_bar.hidden.get());
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&0]));
        assert_eq!(*s.selection_label.tip.borrow(), tr(Msg::HistoryOcrSelectHint));
        s.copy_selected_ocr();
        app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedOcrNone)]);
        assert_eq!(WRITES.with(|w| w.take().len()), 1);
    }
}

#[test]
fn checked_ocr_empty_click_warns_and_supersedes_older_work_even_if_selection_just_expired() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("keep me"));
    for lang in Language::ALL {
        set_language(lang);
        for expire in [false, true] {
            NOW.with(|n| n.set(MIDNIGHT - 1));
            let s = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
            s.copy_selected_ocr();
            app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
            if expire {
                NOW.with(|n| n.set(MIDNIGHT));
            } else {
                s.search.borrow_mut().set_all_selected(false);
                s.update_selection_controls(&s.search.borrow());
                assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&0]));
                assert!(s.selected_ocr_list_copy.enabled.get());
                assert!(!s.ocr_copy_selected.enabled.get());
            }
            s.copy_selected_ocr();
            assert!(s.search.borrow().selected().is_empty());
            assert_eq!(*s.selected_ocr_list_copy.help.borrow(), tr(Msg::HistorySelectedOcrNone));
            assert_eq!(*s.selected_ocr_list_copy.tip.borrow(), tr(Msg::HistorySelectedOcrNone));
            app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
            finish_work();
            finish_work();
            deliver(&app, 1);
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), vec![tr(Msg::HistorySelectedOcrNone)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(w.borrow().as_slice(), ["keep me"]));
        }
    }
}

#[test]
fn checked_ocr_can_copy_only_placeholders_and_respects_clipboard_and_window_changes() {
    let app = Rc::new(App::default());
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    let list = state.search.borrow().selected_ocr_list();
    for change in ["external", "closed", "failed", "success"] {
        app.history_copy_selected_ocr(list.clone(), language(), lumora_capture::clipboard::change_count());
        finish_work();
        match change {
            "external" => assert!(lumora_capture::clipboard::copy_text("external")),
            "closed" => drop(app.history.borrow_mut().close_window()),
            "failed" => FAIL_WRITE.with(|f| f.set(true)),
            _ => {}
        }
        deliver(&app, 0);
        FAIL_WRITE.with(|f| f.set(false));
        let writes = WRITES.with(|w| w.take());
        match change {
            "external" => assert_eq!(writes, ["external"]),
            "failed" => {
                assert_eq!(app.warnings.take(), vec![tr(Msg::TextCopyFailed)]);
                assert!(writes.is_empty());
            }
            "success" => {
                assert_eq!(writes.len(), 1);
                assert!(writes[0].contains(tr(Msg::HistoryFilteredOcrMissing)));
                assert_eq!(app.notices.take(), vec![(tr(Msg::HistorySelectedOcrCopied), String::new())]);
            }
            _ => assert!(writes.is_empty()),
        }
        assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
    }
}

#[test]
fn visible_text_one_item_uses_full_recognition_and_never_replaces_newer_clipboard() {
    let path = std::env::temp_dir().join("synthetic-text.png");
    std::fs::write(&path, b"synthetic image").unwrap();
    let full = format!("{}\n尾行", "字".repeat(history::OCR_TEXT_MAX_CHARS));
    for lang in Language::ALL {
        set_language(lang);
        for (cached, recognized, expected) in [
            ("line 1\n第二行", None, Some("line 1\n第二行")),
            (&full[..history::OCR_TEXT_MAX_CHARS * 3], Some(full.as_str()), Some(full.as_str())),
            ("", Some("　\t\n "), None),
        ] {
            let app = Rc::new(App::default());
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.ocr_text = Some(cached.to_owned());
            let mut index = HistoryIndex::default();
            index.items = vec![row.clone()];
            app.history.borrow().index.lock().unwrap().index = Some(index);
            app.history.borrow_mut().snapshot = Rc::new(vec![row]);
            RECOGNIZED.with(|value| value.replace(recognized.map(str::to_owned)));
            app.dispatch_text(State::copy_text_action(path.clone()));
            finish_work();
            deliver(&app, 0);
            assert_eq!(WRITES.with(|w| w.take()), expected.into_iter().collect::<Vec<_>>());
            if expected.is_some() {
                assert_eq!(app.notices.take(), [(tr(Msg::ToastTextCopied), String::new())]);
            } else {
                assert_eq!(app.warnings.take(), [tr(Msg::ToastNoText)]);
            }
            let event = State::copy_text_action(path.clone());
            assert!(lumora_capture::clipboard::copy_text("later"));
            app.dispatch_text(event);
            finish_work();
            deliver(&app, 0);
            assert_eq!(WRITES.with(|w| w.take()), ["later"]);
            assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
        }
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn visible_text_freezes_unchecked_pages_sort_and_verbatim_text_at_click() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&(0..PAGE + 2).map(|i| MIDNIGHT - 1 - i as u64).collect::<Vec<_>>());
    for row in &mut data[..=PAGE] {
        row.tags.insert("Scope".into());
    }
    data[0].ocr_text = Some("  first\n## 原文".into());
    data[PAGE].ocr_text = Some("last\trow".into());
    data[PAGE + 1].ocr_text = Some("unrelated".into());
    w.set_snapshot(Rc::new(data), 0, 0);
    s.update_query("scope");
    choose_sort(&s, HistorySort::OldestFirst);
    for lang in Language::ALL {
        set_language(lang);
        w.relabel();
        s.update_query("scope");
        assert_eq!(s.limit.get(), PAGE);
        assert_eq!(*s.visible_text_copy.title.borrow(), tr(Msg::HistoryCopyVisibleText));
        assert_eq!(*s.visible_text_copy.help.borrow(), tr(Msg::HistoryCopyVisibleTextHelp));
        assert!(s.visible_text_copy.enabled.get());
        s.copy_visible_text();
        assert!(s.search.borrow().selected().is_empty());
        s.update_query("unrelated");
        app.dispatch_checked_copy(s.visible_text_event.take().unwrap());
        finish_work();
        deliver(&app, 0);
        assert_eq!(WRITES.with(|w| w.take()), ["last\trow\n\n  first\n## 原文"]);
        assert_eq!(app.notices.take(), [(tr(Msg::HistoryVisibleTextCopied), String::new())]);
    }
    s.copy_visible_text();
    assert!(lumora_capture::clipboard::copy_text("external"));
    app.dispatch_checked_copy(s.visible_text_event.take().unwrap());
    finish_work();
    deliver(&app, 0);
    assert_eq!(WRITES.with(|w| w.take()), ["external"]);
    assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
}

#[test]
fn visible_text_empty_library_no_matches_and_blank_ocr_explain_without_writes() {
    let app = Rc::new(App::default());
    for lang in Language::ALL {
        set_language(lang);
        for (times, query, warning) in [
            (&[][..], "", Msg::HistoryOverviewNoLibrary),
            (&[APRIL], "absent", Msg::HistoryOverviewCopyNone),
            (&[APRIL], "", Msg::HistoryFilteredOcrEmpty),
        ] {
            let s = window(HistoryTimeRange::All, times);
            s.update_query(query);
            s.copy_visible_text();
            assert_eq!(*s.visible_text_copy.tip.borrow(), tr(warning));
            app.dispatch_checked_copy(s.visible_text_event.take().unwrap());
            finish_work();
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), [tr(warning)]);
            assert!(app.notices.borrow().is_empty());
            assert!(WRITES.with(|w| w.borrow().is_empty()));
            s.loading.set(true);
            s.copy_visible_text();
            assert!(s.visible_text_event.borrow().is_none());
        }
    }
}

#[test]
fn filtered_ocr_click_freezes_all_pages_after_combined_filters_and_localizes_at_delivery() {
    let app = Rc::new(App::default());
    let now = APRIL + 8 * 3600;
    NOW.with(|n| n.set(now));
    let hits = PAGE + 1;
    let mut data = rows(&(0..hits + 5).map(|i| now - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/plan-{i}.png").into();
        row.tags.insert("work".into());
        row.favorite = true;
        // All visible hits are blank. The only matching text is on page two.
        row.ocr_text = (i >= PAGE).then(|| format!("indexed {i}"));
    }
    data[hits].path = "virtual/other.png".into();
    data[hits + 1].tags.clear();
    data[hits + 2].kind = ItemKind::Document;
    data[hits + 3].favorite = false;
    data[hits + 4].created_at = APRIL - 1;
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_filter(Filter::Screenshots);
    s.search.borrow_mut().set_tag_filter(Some("work"));
    s.search.borrow_mut().set_favorites_only(true);
    s.update_query("PLAN");
    s.update_time_range(HistoryTimeRange::ThisWeek);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.search.borrow().len(), hits);
    for (click, delivery) in
        [(Language::En, Language::ZhHans), (Language::ZhHans, Language::ZhHant), (Language::ZhHant, Language::En)]
    {
        set_language(click);
        s.update_query("PLAN");
        w.relabel();
        assert!(s.search.borrow().selected().is_empty());
        assert!(!s.ocr_copy_selected.enabled.get());
        let button = &s.filtered_ocr_copy;
        assert!(button.enabled.get());
        assert_eq!(*button.title.borrow(), tr(Msg::HistoryCopyFilteredOcr));
        assert_eq!(*button.tip.borrow(), tr(Msg::HistoryCopyFilteredOcrHelp));
        assert_eq!(*button.help.borrow(), tr(Msg::HistoryCopyFilteredOcrHelp));
        s.copy_filtered_ocr();
        assert!(s.search.borrow().selected().is_empty());
        s.update_query("absent");
        set_language(delivery);
        app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
        finish_work();
        deliver(&app, 0);
        let writes = WRITES.with(|w| w.take());
        assert_eq!(writes.len(), 1);
        let md = &writes[0];
        let headings: Vec<_> = md.lines().filter(|line| line.starts_with("## ")).collect();
        assert_eq!(headings.len(), hits);
        for (i, heading) in headings.iter().enumerate() {
            assert_eq!(*heading, format!("## 2024-04-01 · plan-{i}.png"));
        }
        assert_eq!(md.matches(Msg::HistoryFilteredOcrMissing.text(click)).count(), PAGE);
        assert!(md.contains(&format!("indexed {PAGE}\n")));
        assert_eq!(app.notices.take(), vec![(tr(Msg::HistoryFilteredOcrCopied), String::new())]);
        assert!(app.warnings.borrow().is_empty());
    }
}

#[test]
fn filtered_ocr_uses_local_dates_on_both_sides_of_midnight_in_the_same_utc_day() {
    let app = Rc::new(App::default());
    let midnight = APRIL + 7 * 3600;
    let mut data = rows(&[midnight, midnight - 1]);
    data[0].ocr_text = Some("new day".into());
    let list = HistorySearch::new(Rc::new(data), Filter::All, "").filtered_ocr_list();
    app.history_copy_filtered_ocr(list, Language::En);
    finish_work();
    deliver(&app, 0);
    let writes = WRITES.with(|w| w.take());
    assert_eq!(writes.len(), 1);
    let dates: Vec<_> = writes[0].lines().filter_map(|line| line.strip_prefix("## ")).map(|line| &line[..10]).collect();
    assert_eq!(dates, ["2024-04-01", "2024-03-31"]);
}

#[test]
fn filtered_ocr_empty_or_blank_explains_without_writing_even_at_midnight() {
    let app = Rc::new(App::default());
    assert!(lumora_capture::clipboard::copy_text("keep me"));
    for lang in Language::ALL {
        set_language(lang);
        NOW.with(|n| n.set(MIDNIGHT - 1));
        let s = window(HistoryTimeRange::Today, &[MIDNIGHT - 1]);
        for (now, warning) in [(MIDNIGHT - 1, Msg::HistoryFilteredOcrEmpty), (MIDNIGHT, Msg::HistoryOverviewCopyNone)] {
            NOW.with(|n| n.set(now));
            s.copy_filtered_ocr();
            assert!(s.filtered_ocr_copy.enabled.get());
            assert_eq!(*s.filtered_ocr_copy.help.borrow(), tr(warning));
            assert_eq!(*s.filtered_ocr_copy.tip.borrow(), tr(warning));
            app.history_copy_filtered_ocr(s.filtered_ocr.take().unwrap(), s.clicked.get());
            finish_work();
            deliver(&app, 0);
            assert_eq!(app.warnings.take(), vec![tr(warning)]);
            assert!(app.notices.borrow().is_empty());
            WRITES.with(|w| assert_eq!(*w.borrow(), ["keep me"]));
        }
    }
}

#[test]
fn filtered_ocr_guard_rejects_stale_success_and_warning_and_reports_write_failure() {
    let app = Rc::new(App::default());
    let mut data = rows(&[APRIL]);
    data[0].ocr_text = Some("old".into());
    let text = HistorySearch::new(Rc::new(data), Filter::All, "").filtered_ocr_list();
    let empty = HistorySearch::default().filtered_ocr_list();
    for pending in [text.clone(), empty.clone()] {
        for close in [true, false] {
            app.history_copy_filtered_ocr(pending.clone(), language());
            finish_work();
            if close {
                app.history.borrow_mut().close_window();
            } else {
                assert!(lumora_capture::clipboard::copy_text("external"));
            }
            deliver(&app, 0);
            assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
            assert_eq!(lumora_capture::clipboard::change_count(), if close { 0 } else { 1 });
            WRITES.with(|w| w.take());
        }
    }
    app.history_copy_filtered_ocr(text.clone(), language());
    app.history_copy_filtered_ocr(empty, language());
    finish_work();
    finish_work();
    deliver(&app, 1);
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), vec![tr(Msg::HistoryOverviewCopyNone)]);
    FAIL_WRITE.with(|f| f.set(true));
    app.history_copy_filtered_ocr(text, language());
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.warnings.take(), vec![tr(Msg::TextCopyFailed)]);
    assert!(app.notices.borrow().is_empty());
    assert_eq!(lumora_capture::clipboard::change_count(), 0);
}

#[test]
fn ocr_and_overview_share_the_same_copy_guard() {
    let app = Rc::new(App::default());
    let mut data = rows(&[MIDNIGHT - 1]);
    data[0].ocr_text = Some("sample".into());
    let mut search = HistorySearch::new(Rc::new(data), Filter::All, "");
    search.set_all_selected(true);
    let checked = search.checked_ocr().unwrap();
    let state = window(HistoryTimeRange::All, &[MIDNIGHT - 1]);
    let overview = state.refresh_overview();
    for latest_is_ocr in [true, false] {
        if latest_is_ocr {
            app.history_copy_overview(overview, language());
            app.history_copy_ocr_markdown(checked.clone(), lumora_capture::clipboard::change_count());
        } else {
            app.history_copy_ocr_markdown(checked.clone(), lumora_capture::clipboard::change_count());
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
        HistoryAction::CopyFilteredOcr(state.search.borrow().filtered_ocr_list(), language()),
        HistoryAction::CopySelectedOcr(
            state.search.borrow().selected_ocr_list(),
            language(),
            lumora_capture::clipboard::change_count(),
        ),
        HistoryAction::CopySelectedJson(
            state.search.borrow().selected_ocr_list(),
            lumora_capture::clipboard::change_count(),
        ),
        HistoryAction::CopySelectedTsv(
            state.search.borrow().selected_ocr_list(),
            lumora_capture::clipboard::change_count(),
        ),
        HistoryAction::CopySelectedCsv(
            state.search.borrow().selected_ocr_list(),
            lumora_capture::clipboard::change_count(),
        ),
        HistoryAction::CopySelectedPaths(
            state.search.borrow().selected_path_list(),
            lumora_capture::clipboard::change_count(),
        ),
        HistoryAction::CopyFavoriteList(list, language()),
        HistoryAction::CopyOcrMarkdown(
            state.search.borrow().checked_ocr().unwrap(),
            lumora_capture::clipboard::change_count(),
        ),
        State::copy_text_action("virtual/text.png".into()),
        HistoryAction::CopyVisibleText(state.search.borrow().filtered_ocr_list(), 0),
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

fn choose_sort(s: &Rc<State>, sort: HistorySort) {
    let index = HistorySort::ALL.iter().position(|&choice| choice == sort).unwrap();
    s.sort_menu.selectItemAtIndex(index as isize);
    s.update_sort();
    assert_eq!(s.search.borrow().sort(), sort);
}

fn assert_name_order(text: &str, names: &[&str]) {
    let mut rest = text;
    for name in names {
        rest = rest.split_once(name).unwrap_or_else(|| panic!("missing or out of order: {name}")).1;
    }
}

#[test]
fn history_sort_menu_keeps_loading_empty_and_zero_matches_in_every_language() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    assert_eq!(s.search.borrow().sort(), HistorySort::NewestFirst);
    assert_eq!(s.sort_menu.indexOfSelectedItem(), 0);
    s.loading.set(true);
    w.relabel();
    choose_sort(&s, HistorySort::OldestFirst);
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryLoading));
    for (lang, labels) in [
        (Language::En, ["Newest first", "Oldest first", "File name A–Z"]),
        (Language::ZhHans, ["最新优先", "最早优先", "文件名 A–Z"]),
        (Language::ZhHant, ["最新優先", "最早優先", "檔名 A–Z"]),
    ] {
        set_language(lang);
        w.set_snapshot(Rc::new(Vec::new()), 0, 0);
        choose_sort(&s, HistorySort::OldestFirst);
        w.relabel();
        assert_eq!(*s.sort_menu.items.borrow(), labels);
        assert_eq!(s.sort_menu.indexOfSelectedItem(), 1);
        assert_eq!(s.sort_label.stringValue(), tr(Msg::HistorySortLabel));
        assert_eq!(*s.sort_menu.label.borrow(), tr(Msg::HistorySortLabel));
        assert_eq!(*s.sort_menu.help.borrow(), tr(Msg::HistorySortHelp));
        assert_eq!(*s.sort_menu.tip.borrow(), tr(Msg::HistorySortHelp));
        if lang != Language::ZhHant {
            let path = if lang == Language::En { "README.md" } else { "README.zh-CN.md" };
            let readme = std::fs::read_to_string(path).unwrap();
            for label in labels.into_iter().chain([tr(Msg::HistorySortLabel)]) {
                assert!(readme.contains(&format!("**{label}**")));
            }
        }
        for empty_library in [true, false] {
            if !empty_library {
                w.set_snapshot(Rc::new(rows(&[5, 4])), 0, 0);
                s.update_query("absent");
            }
            let title = if empty_library { Msg::HistoryEmptyTitle } else { Msg::HistoryNoMatches };
            let detail = s.empty_detail.stringValue();
            for sort in HistorySort::ALL {
                choose_sort(&s, sort);
                assert_eq!(s.empty_title.stringValue(), tr(title));
                assert_eq!(s.empty_detail.stringValue(), detail);
                assert_eq!(s.empty_reset.hidden.get(), empty_library);
                assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&0]));
                assert!(s.selection_bar.hidden.get());
                // The hidden selection bar still supports an explanatory empty click.
                assert_eq!(*s.selected_json_copy.help.borrow(), tr(Msg::HistorySelectedJsonNone));
                click_json(&app, &s);
                finish_work();
                deliver(&app, 0);
                assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedJsonNone)]);
                assert_eq!(*s.selected_tsv_copy.help.borrow(), tr(Msg::HistorySelectedTsvNoMatches));
                click_tsv(&app, &s);
                finish_work();
                deliver(&app, 0);
                assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedTsvNoMatches)]);
                assert_eq!(*s.selected_csv_copy.help.borrow(), tr(Msg::HistorySelectedCsvNoMatches));
                click_csv(&app, &s);
                finish_work();
                deliver(&app, 0);
                assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedCsvNoMatches)]);
                assert!(!s.overview_bar.hidden.get());
                assert!(s.selected_paths_copy.enabled.get());
                assert_eq!(*s.selected_paths_copy.help.borrow(), tr(Msg::HistorySelectedPathsNoMatches));
                click_paths(&app, &s);
                finish_work();
                deliver(&app, 0);
                assert_eq!(app.warnings.take(), [tr(Msg::HistorySelectedPathsNoMatches)]);
                assert_eq!(lumora_capture::clipboard::change_count(), 0);
                assert!(!s.overview_copy.enabled.get());
                s.export_selection();
                s.export_ocr_selection();
                assert!(s.file_export.borrow().is_none() && s.ocr_export.borrow().is_none());
                let redraws = s.redraws.get();
                s.update_sort();
                for invalid in [-1, 3] {
                    s.sort_menu.selected.set(invalid);
                    s.update_sort();
                    assert_eq!(s.search.borrow().sort(), sort);
                }
                assert_eq!(s.redraws.get(), redraws);
            }
        }
        s.show_all_captures();
        assert_eq!(s.search.borrow().sort(), HistorySort::FileName);
        assert_eq!(s.search.borrow().len(), 2);
    }
}

#[test]
fn history_sort_combines_filters_preserves_pages_and_freezes_every_output_order() {
    let now = APRIL + 3600;
    NOW.with(|n| n.set(now));
    let hits = PAGE * 2 + 1;
    let mut data = rows(&(0..hits + 6).map(|i| now - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/p{i:03}.png").into();
        row.ocr_text = Some(format!("needle {i}"));
        row.tags.insert("work".into());
        row.favorite = true;
    }
    data[0].path = "virtual/a/zulu.png".into();
    data[PAGE].path = "virtual/z/alpha.png".into();
    data[2 * PAGE].path = "virtual/q/Mike.png".into();
    data[hits].favorite = false;
    data[hits + 1].tags.clear();
    data[hits + 2].kind = ItemKind::Recording;
    data[hits + 3].ocr_text = Some("other".into());
    data[hits + 4].ocr_text = Some("needle".repeat(20));
    data[hits + 5].created_at = APRIL - 1;
    let s = window(HistoryTimeRange::Today, &[]);
    let w = HistoryWindow { state: s.clone() };
    w.set_snapshot(Rc::new(data), 0, 0);
    s.search.borrow_mut().set_filter(Filter::Screenshots);
    s.search.borrow_mut().set_tag_filter(Some("work"));
    s.update_query("NEEDLE");
    s.update_status(HistoryStatus::Favorites);
    s.update_tag_status(HistoryTagStatus::Tagged);
    s.update_ocr_length(HistoryOcrLength::Short);
    s.copy_overview();
    let summary = s.copied.get().unwrap();
    assert_eq!((summary.library.total, summary.filtered.total), (hits + 6, hits));
    let counts = s.search.borrow().quick_filter_counts();
    let filters = s.search.borrow().filters().clone();
    let original = s.grid_revision.get();
    s.toggle_cell(original, 0, true);
    s.show_more(original);
    s.show_more(original);
    assert_eq!(s.limit.get(), PAGE * 2);
    s.toggle_selection(PAGE, true);
    let old_grid = s.grid_revision.get();
    choose_sort(&s, HistorySort::OldestFirst);
    s.show_more(old_grid);
    s.toggle_cell(old_grid, PAGE, false);
    assert_eq!(s.limit.get(), 2 * PAGE);
    assert_eq!(s.search.borrow().selected().len(), 2);
    s.show_more(s.grid_revision.get());
    s.toggle_selection(0, true);
    s.focus.set(Some(PAGE));
    let checked = s.search.borrow().selected().clone();
    assert_eq!(checked.len(), 3);
    for (sort, names) in [
        (HistorySort::FileName, ["alpha.png", "Mike.png", "zulu.png"]),
        (HistorySort::NewestFirst, ["zulu.png", "alpha.png", "Mike.png"]),
        (HistorySort::OldestFirst, ["Mike.png", "alpha.png", "zulu.png"]),
    ] {
        choose_sort(&s, sort);
        let redraws = s.redraws.get();
        choose_sort(&s, sort);
        assert_eq!(s.redraws.get(), redraws);
        assert_eq!(s.limit.get(), 3 * PAGE);
        assert_eq!(s.search.borrow().get(s.focus.get().unwrap()).unwrap().file_name(), "alpha.png");
        assert_eq!(s.search.borrow().selected(), &checked);
        assert_eq!(s.search.borrow().filters(), &filters);
        assert_eq!(s.search.borrow().quick_filter_counts(), counts);
        assert_eq!(s.count.stringValue(), trf(Msg::HistoryCount, &[&hits]));
        assert_eq!(s.selection_label.stringValue(), trf(Msg::HistorySelectedCount, &[&3]));
        s.copy_overview();
        assert_eq!(s.copied.get(), Some(summary));
        s.copy_selected_ocr();
        s.copy_selected_json();
        s.copy_selected_tsv();
        s.copy_selected_csv();
        s.copy_selected_paths();
        s.copy_filtered_ocr();
        s.copy_ocr_markdown();
        s.export_ocr_selection();
        s.export_selection();
        // A later choice must not reorder any queued copy or export.
        choose_sort(&s, if sort == HistorySort::FileName { HistorySort::NewestFirst } else { HistorySort::FileName });
        let HistoryAction::CopySelectedJson(list, _) = s.json_event.take().unwrap() else { panic!() };
        let HistoryAction::CopySelectedTsv(tsv, _) = s.tsv_event.take().unwrap() else { panic!() };
        let HistoryAction::CopySelectedCsv(csv, _) = s.csv_event.take().unwrap() else { panic!() };
        let HistoryAction::CopySelectedPaths(checked_paths, _) = s.paths_event.take().unwrap() else { panic!() };
        let HistoryAction::ExportMany { skipped, sources } = s.file_export.take().unwrap() else { panic!() };
        assert_eq!(skipped, 0);
        let paths: Vec<_> = sources.iter().map(|s| s.path().file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(paths, names);
        let HistoryAction::CopySelectedOcr(selected, lang, _) = s.selected_ocr_event.take().unwrap() else { panic!() };
        let HistoryAction::CopyOcrMarkdown(rows, _) = s.ocr_event.take().unwrap() else { panic!() };
        for text in [
            list.json().unwrap(),
            tsv.tsv().unwrap(),
            csv.csv().unwrap(),
            checked_paths.text().unwrap(),
            selected.markdown(lang).unwrap(),
            rows.copy().unwrap().markdown,
            s.ocr_export.take().unwrap().export(language()).unwrap().markdown,
        ] {
            assert_name_order(&text, &names);
            assert_eq!(text.matches(".png").count(), 3);
        }
        let filtered = s.filtered_ocr.take().unwrap().markdown(language(), local_capture_dates()).unwrap();
        assert_name_order(&filtered, &names);
        assert_eq!(filtered.matches("## ").count(), hits);
    }
    s.show_all_captures();
    s.search.borrow_mut().apply_filters(&filters, now, local_clock().1);
    assert_eq!(s.search.borrow().sort(), HistorySort::FileName);
    assert_eq!(s.search.borrow().get(0).unwrap().file_name(), "alpha.png");
    assert_eq!(s.search.borrow().quick_filter_counts(), counts);
}

#[test]
fn history_sort_select_all_includes_unloaded_pages_and_keeps_same_names_from_different_folders() {
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&(0..=PAGE * 2).map(|i| MIDNIGHT - 1 - i as u64).collect::<Vec<_>>());
    for (i, row) in data.iter_mut().enumerate() {
        row.path = format!("virtual/{i:03}/same.png").into();
        row.ocr_text = Some(format!("text{i:03}"));
    }
    let expected: Vec<_> = data.iter().rev().map(|r| r.path.clone()).collect();
    w.set_snapshot(Rc::new(data), 0, 0);
    s.select_all(true);
    choose_sort(&s, HistorySort::OldestFirst);
    assert_eq!(s.limit.get(), PAGE);
    assert_eq!(s.search.borrow().selected().len(), 2 * PAGE + 1);
    s.export_selection();
    s.copy_selected_json();
    s.copy_selected_ocr();
    choose_sort(&s, HistorySort::FileName);
    assert!(s.search.borrow().all_selected());
    let HistoryAction::ExportMany { skipped, sources } = s.file_export.take().unwrap() else { panic!() };
    assert_eq!(skipped, 0);
    assert!(sources.iter().map(|source| source.path()).eq(expected.iter().map(|path| path.as_path())));
    let HistoryAction::CopySelectedJson(list, _) = s.json_event.take().unwrap() else { panic!() };
    let first = format!("text{:03}", PAGE * 2);
    let middle = format!("text{PAGE:03}");
    let HistoryAction::CopySelectedOcr(selected, lang, _) = s.selected_ocr_event.take().unwrap() else { panic!() };
    for text in [list.json().unwrap(), selected.markdown(lang).unwrap()] {
        assert_eq!(text.matches("same.png").count(), expected.len());
        assert_name_order(&text, &[&first, &middle, "text000"]);
    }
}

#[test]
fn history_sort_ignores_stale_copies_and_export_callbacks_after_reordering() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[8, 7, 6, 5]);
    for (row, name) in data.iter_mut().zip(["z.png", "a.png", "b.lumora", "z.png"]) {
        row.path = Path::new("virtual").join(name);
        row.ocr_text = Some("indexed".into());
    }
    data[2].kind = ItemKind::Document;
    w.set_snapshot(Rc::new(data), 0, 0);
    app.history.borrow_mut().window = Some(w);
    s.select_all(true);
    click_json(&app, &s);
    finish_work();
    choose_sort(&s, HistorySort::FileName);
    s.copy_selected_ocr();
    app.dispatch_checked_copy(s.selected_ocr_event.take().unwrap());
    finish_work();
    choose_sort(&s, HistorySort::NewestFirst);
    deliver(&app, 1);
    deliver(&app, 0);
    let writes = WRITES.with(|w| w.take());
    assert_eq!(writes.len(), 1);
    assert_name_order(&writes[0], &["a.png", "b.lumora", "z.png"]);
    assert_eq!(writes[0].matches("z.png").count(), 1);
    assert_eq!(app.notices.take().len(), 1);

    choose_sort(&s, HistorySort::FileName);
    s.export_selection();
    let HistoryAction::ExportMany { skipped, sources } = s.file_export.take().unwrap() else { panic!() };
    assert_eq!(skipped, 1);
    assert_eq!(
        sources.iter().map(|r| r.path()).collect::<Vec<_>>(),
        [Path::new("virtual/a.png"), Path::new("virtual/z.png")]
    );
    s.export_ocr_selection();
    let rows = s.ocr_export.take().unwrap();
    assert!(!format!("{rows:?}").contains("indexed"));
    app.history_export_ocr_markdown(rows.clone());
    app.history_export_ocr_markdown(rows);
    let old = app.history.borrow().pending_ocr_export.unwrap();
    choose_sort(&s, HistorySort::NewestFirst);
    assert!(!s.ocr_export_selected.enabled.get());
    s.export_ocr_selection();
    assert!(s.ocr_export.borrow().is_none());
    assert_eq!(WORK.with(|q| q.borrow().len()), 1);
    finish_work();
    deliver(&app, 0);
    assert_eq!(app.notices.take().len(), 1);
    assert!(s.ocr_export_selected.enabled.get());
    let exports = EXPORTS.with(|e| e.take());
    assert_eq!(exports.len(), 1);
    assert_name_order(&exports[0], &["a.png", "b.lumora", "z.png"]);
    assert_eq!(exports[0].matches("z.png").count(), 1);

    s.export_ocr_selection();
    app.history_export_ocr_markdown(s.ocr_export.take().unwrap());
    assert!(!app.history.borrow_mut().finish_ocr_export(old));
    assert!(s.ocr_export_busy.get());
    finish_work();
    app.history.borrow_mut().close_window();
    deliver(&app, 0);
    assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
}

#[test]
fn history_sort_follows_only_current_ocr_and_date_updates() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::Today, &[]);
    app.history.borrow_mut().window = Some(HistoryWindow { state: s.clone() });
    let mut data = rows(&[MIDNIGHT - 1, MIDNIGHT - 2, MIDNIGHT - 3]);
    for (item, name) in data.iter_mut().zip(["m.png", "z.png", "a.png"]) {
        item.path = Path::new("virtual").join(name);
    }
    data[0].ocr_text = Some("ready".into());
    app.history_loaded((data.clone(), 1));
    s.update_status(HistoryStatus::WithOcr);
    s.select_all(true);
    s.focus.set(Some(0));
    let generation = app.history.borrow().generation.load(Ordering::SeqCst);
    let mut index = HistoryIndex::default();
    index.items = data.clone();
    let updates = vec![(1, data[1].clone(), "second".into()), (2, data[2].clone(), "third".into())];
    let patch = index.backfill_ocr_batch(updates, true).1.unwrap();
    choose_sort(&s, HistorySort::FileName);
    app.finish_history_ocr(generation, (Some(OcrUpdate::Patch(patch)), 2));
    assert_eq!(s.focus.get(), Some(1));
    assert_eq!(s.search.borrow().get(1).unwrap().path, data[0].path);
    assert_eq!(s.search.borrow().selected(), &HashSet::from([data[0].path.clone()]));
    let redraws = s.redraws.get();
    app.finish_history_ocr(generation, (Some(OcrUpdate::Full(data)), 1));
    app.finish_history_ocr(generation.wrapping_add(1), (Some(OcrUpdate::Full(Vec::new())), 3));
    assert_eq!(s.redraws.get(), redraws);
    assert_eq!(s.search.borrow().iter().map(HistoryItem::file_name).collect::<Vec<_>>(), ["a.png", "m.png", "z.png"]);
    s.watch_clock();
    NOW.with(|now| now.set(MIDNIGHT));
    assert!(tick());
    assert_eq!(s.search.borrow().sort(), HistorySort::FileName);
    assert!(s.search.borrow().selected().is_empty());
    assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoFilterMatches));
    s.show_all_captures();
    assert_eq!(s.search.borrow().get(0).unwrap().file_name(), "a.png");
}

#[test]
fn history_sort_queued_checked_copies_never_replace_a_newer_clipboard() {
    let app = Rc::new(App::default());
    let s = window(HistoryTimeRange::All, &[]);
    let w = HistoryWindow { state: s.clone() };
    let mut data = rows(&[3, 2, 1]);
    for (row, name) in data.iter_mut().zip(["z.png", "a.png", "m.png"]) {
        row.path = Path::new("virtual").join(name);
        row.ocr_text = Some("indexed".into());
    }
    w.set_snapshot(Rc::new(data), 0, 0);
    s.select_all(true);
    for sort in HistorySort::ALL {
        choose_sort(&s, sort);
        s.copy_selected_ocr();
        s.copy_selected_json();
        s.copy_ocr_markdown();
        // Another app writes after the clicks but before drain_events assigns request numbers.
        assert!(lumora_capture::clipboard::copy_text("newer clipboard"));
        choose_sort(&s, if sort == HistorySort::FileName { HistorySort::NewestFirst } else { HistorySort::FileName });
        for event in [s.selected_ocr_event.take(), s.json_event.take(), s.ocr_event.take()] {
            app.dispatch_checked_copy(event.unwrap());
            finish_work();
            deliver(&app, 0);
            assert!(app.notices.borrow().is_empty() && app.warnings.borrow().is_empty());
            assert_eq!(lumora_capture::clipboard::change_count(), 1);
        }
        assert_eq!(WRITES.with(|w| w.take()), ["newer clipboard"]);
    }
}

#[test]
fn history_keyword_search_boolean_snippets_refresh_without_replacing_tiles() {
    for lang in Language::ALL {
        set_language(lang);
        let s = window(HistoryTimeRange::All, &[]);
        let w = HistoryWindow { state: s.clone() };
        s.tiles.borrow_mut().push(Tile::default());
        let mut data = rows(&[MIDNIGHT - 1, MIDNIGHT - 2]);
        data[0].ocr_text = Some("🙂图 Alpha Beta".into());
        data[1].details.note = "Gamma".into();
        w.set_snapshot(Rc::new(data.clone()), 0, 0);
        s.update_query("alpha OR gamma");
        assert_status(&s, 0, [2, 0, 1, 1]);
        let first = || s.tiles.borrow()[0].snippet.borrow().clone().unwrap();
        assert_eq!(history_labels::highlight_ranges(&first()).collect::<Vec<_>>(), [(4, 5)]);
        s.update_query("alpha AND beta OR gamma");
        assert_eq!(history_labels::highlight_ranges(&first()).collect::<Vec<_>>(), [(4, 5), (10, 4)]);
        s.update_text_filter(HistorySearch::set_text_only, true);
        assert_eq!(s.search.borrow().len(), 1);
        s.update_query("alpha");
        let grid = s.grid_revision.get();
        s.update_query("alpha beta");
        assert_eq!(grid, s.grid_revision.get());
        assert_eq!(first().highlights.len(), 2);
        data[0].ocr_text = Some("Beta then Alpha".into());
        w.set_snapshot(Rc::new(data), 0, 0);
        assert_eq!(first().text, "Beta then Alpha");
        s.update_query("absent OR missing");
        assert_eq!(s.empty_title.stringValue(), tr(Msg::HistoryNoMatches));
        assert_eq!(s.empty_detail.stringValue(), tr(Msg::HistorySearchEmptyHelp));
        s.show_all_captures();
        assert!(s.tiles.borrow()[0].snippet.borrow().is_none());
    }
}
