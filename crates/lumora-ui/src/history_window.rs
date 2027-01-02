//! The capture history window (⌥⇧H): a grid of thumbnails of past
//! screenshots, recordings and `.lumora` documents, with type, favorites,
//! tag and search filters along the top.
//!
//! Each cell has Reopen in editor (recordings: Play), Copy, Copy Text (images), Show in Finder
//! and Move to Trash; clicking the thumbnail reopens too. The app owns the
//! index and the files: the window shows what [`HistoryWindow::set_items`]
//! gives it, asks for thumbnails it hasn't got
//! ([`HistoryAction::NeedThumbnails`]) and reports every button as a
//! [`UiEvent::History`]. Esc (when no field is being edited) and ⌘W close it.
//!
//! Cells are built a page at a time ([`PAGE`] per "Show More") so a folder
//! with thousands of captures still opens at once.

mod albums;
pub mod archive;
pub mod audit;
pub mod backup;
pub mod batch_templates;
mod calendar;
pub mod collage;
pub mod duplicates;
mod image_controls;
pub mod inbox;
pub mod integrity;
mod keyboard;
pub mod long_image;
pub mod mask;
pub mod metadata_inspector;
pub mod notes;
pub mod ocr_entities;
pub mod ocr_hits;
pub mod ocr_replace;
pub mod ocr_review;
pub mod ocr_table;
pub mod ocr_translation;
pub mod ocr_workbench;
pub mod palette;
pub mod projects;
pub mod rename;
mod saved_filters;
pub mod statistics;
pub mod tag_rules;
mod tags;
pub mod timeline;
pub mod watermark;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use lumora_core::annotate::template::AnnotationTemplate;
use lumora_core::geometry::Rect;
use lumora_core::history::{
    Filter, Grid, HistoryDay, HistoryFilters, HistoryItem, HistoryOcrLength, HistoryOverview, HistorySearch,
    HistorySort, HistoryStats, HistoryStatus, HistoryTagStatus, HistoryTimeRange, ItemKind, OcrPatch, TagChange,
    ThumbnailCache,
};
use lumora_core::i18n::{language, tr, trf, Language, Msg};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityPostNotification, NSAccessibilityTitleChangedNotification, NSApplication,
    NSAutoresizingMaskOptions, NSBezelStyle, NSBorderType, NSButton, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSFont, NSImage, NSImageScaling, NSImageView, NSLineBreakMode, NSPopUpButton, NSResponder,
    NSScrollView, NSSearchField, NSSegmentDistribution, NSSegmentSwitchTracking, NSSegmentedControl, NSTextAlignment,
    NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGImage;
use objc2_foundation::{
    NSArray, NSCalendar, NSCalendarUnit, NSDate, NSDateFormatter, NSDateFormatterStyle, NSNotification, NSObject,
    NSObjectProtocol, NSString,
};

use crate::events::{EventSink, HistoryAction, ThumbRequest, UiEvent};
use crate::history_labels::{metadata, HistoryLabels, HistoryTip, HistoryTips, ThumbnailLabels};
use crate::tokens::typography;
use crate::util::{cg_rect, screen_under_mouse, weight, ActionTarget};

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 640.0;
const BAR: f64 = 52.0;
const OVERVIEW_H: f64 = 72.0;
const STATUS_H: f64 = 36.0;
const TOOLBAR: f64 = BAR + OVERVIEW_H + 3.0 * STATUS_H + 36.0;
const BANNER: f64 = 40.0;
const SELECT_BAR: f64 = 40.0;
const PAD: f64 = 20.0;
const MIN_W: f64 = 680.0;
const MIN_H: f64 = TOOLBAR + 196.0;
const SEARCH_W: f64 = 240.0;
/// Cells built per page ("Show More" adds another).
pub const PAGE: usize = 120;
const BUTTON: f64 = 24.0;

/// Resolve the boundaries with the same local calendar as the history cards.
/// Subtracting wall-clock hours from now would be wrong on a DST transition.
fn local_clock() -> (u64, impl Fn(u64) -> HistoryDay) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    (now, local_calendar())
}

pub(crate) fn local_calendar() -> impl Fn(u64) -> HistoryDay {
    let calendar = NSCalendar::currentCalendar();
    move |instant| {
        let date = NSDate::dateWithTimeIntervalSince1970(instant as f64);
        HistoryDay {
            start: calendar.startOfDayForDate(&date).timeIntervalSince1970() as u64,
            weekday: calendar.component_fromDate(NSCalendarUnit::Weekday, &date) as u8,
            day_of_month: calendar.component_fromDate(NSCalendarUnit::Day, &date) as u8,
        }
    }
}

define_class!(
    /// A top-down (flipped) view: the grid document and each cell.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraHistoryFlippedView"]
    struct FlippedView;

    unsafe impl NSObjectProtocol for FlippedView {}

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl FlippedView {
    fn new(mtm: MainThreadMarker, frame: CGRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

struct DelegateIvars {
    state: RefCell<Weak<State>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "LumoraHistoryWindowDelegate"]
    #[ivars = DelegateIvars]
    struct WindowDelegate;

    unsafe impl NSObjectProtocol for WindowDelegate {}

    unsafe impl NSWindowDelegate for WindowDelegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            if let Some(s) = self.ivars().state.borrow().upgrade() {
                (s.sink)(UiEvent::History(HistoryAction::Closed));
            }
        }

        /// Re-flow the grid once a live resize ends (and for zoom / tiling,
        /// which resize without a live phase).
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            if let Some(s) = self.ivars().state.borrow().upgrade() {
                if !s.window.inLiveResize() {
                    s.relayout_if_needed();
                }
            }
        }

        #[unsafe(method(windowDidEndLiveResize:))]
        fn window_did_end_live_resize(&self, _notification: &NSNotification) {
            if let Some(s) = self.ivars().state.borrow().upgrade() {
                s.relayout_if_needed();
            }
        }
    }
);

impl WindowDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars { state: RefCell::new(Weak::new()) });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// Decoded images reusable on subsequent opens, confined to the main thread.
#[derive(Clone, Default)]
pub struct HistoryThumbnails(Rc<RefCell<ThumbnailCache<Retained<NSImage>>>>);

struct Tile {
    thumb: Retained<NSButton>,
    snippet: Retained<NSTextField>,
    check: Retained<NSButton>,
    labels: ThumbnailLabels<Retained<NSString>>,
}

impl HistoryLabels {
    fn set_action(&mut self, button: &NSButton, tip: &mut HistoryTip, name: &str) {
        let label = NSString::from_str(self.plain(tip, name));
        button.setAccessibilityLabel(Some(&label));
    }
}

impl Tile {
    fn sync_snippet(&self, hit: Option<lumora_core::history::SearchSnippet>) {
        use objc2_foundation::{NSMutableAttributedString, NSRange};
        let frame = self.snippet.frame();
        let height = if hit.is_some() { frame.origin.y } else { frame.origin.y + frame.size.height };
        self.thumb.setFrame(cg_rect(Rect::new(0.0, 0.0, frame.size.width, height)));
        self.snippet.setHidden(hit.is_none());
        let Some(hit) = hit else { return };
        let text = NSString::from_str(&hit.text);
        let styled = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &text);
        let font = NSFont::systemFontOfSize_weight(typography::CAPTION, weight::REGULAR);
        let all = NSRange::new(0, hit.text.encode_utf16().count());
        // SAFETY: all ranges refer to the same NSString in UTF-16 units.
        // AppKit supplies the attribute keys and their typed color/font values.
        unsafe {
            use objc2_app_kit::{NSBackgroundColorAttributeName, NSFontAttributeName, NSForegroundColorAttributeName};
            styled.addAttribute_value_range(NSFontAttributeName, &font, all);
            styled.addAttribute_value_range(NSForegroundColorAttributeName, &NSColor::labelColor(), all);
            for (start, length) in crate::history_labels::highlight_ranges(&hit) {
                let range = NSRange::new(start, length);
                styled.addAttribute_value_range(NSBackgroundColorAttributeName, &NSColor::systemYellowColor(), range);
                styled.addAttribute_value_range(NSForegroundColorAttributeName, &NSColor::blackColor(), range);
            }
        }
        self.snippet.setAttributedStringValue(&styled);
        self.snippet.setToolTip(Some(&text));
        self.snippet.setAccessibilityLabel(Some(&NSString::from_str(&trf(Msg::HistoryMatchContext, &[&hit.text]))));
    }

    fn notify_selection(&self) {
        // SAFETY: the focused thumbnail is a live accessibility element.
        unsafe { NSAccessibilityPostNotification(&self.thumb, NSAccessibilityTitleChangedNotification) };
    }

    fn sync_selection(&self, lang: Language, selected: bool, make: impl FnOnce() -> Retained<NSString>) {
        self.check.setState(if selected { NSControlStateValueOn } else { NSControlStateValueOff });
        let label = self.labels.for_state(lang, selected, make);
        self.thumb.setAccessibilityLabel(Some(&label));
    }
}

struct State {
    mtm: MainThreadMarker,
    sink: EventSink,
    window: Retained<NSWindow>,
    scroll: Retained<NSScrollView>,
    grid: Retained<FlippedView>,
    count: Retained<NSTextField>,
    type_filter: Retained<NSSegmentedControl>,
    time_range: Retained<NSPopUpButton>,
    sort_label: Retained<NSTextField>,
    sort_menu: Retained<NSPopUpButton>,
    preset_menu: Retained<NSPopUpButton>,
    organize_menu: Retained<NSPopUpButton>,
    album_menu: Retained<NSPopUpButton>,
    album_path: RefCell<Option<PathBuf>>,
    album_unavailable: Cell<bool>,
    album_preview: RefCell<Option<Rc<dyn Fn()>>>,
    status_label: Retained<NSTextField>,
    status_filter: Retained<NSSegmentedControl>,
    tag_status_label: Retained<NSTextField>,
    tag_status_filter: Retained<NSSegmentedControl>,
    ocr_length_label: Retained<NSTextField>,
    ocr_length_filter: Retained<NSSegmentedControl>,
    favorites_only: Retained<NSButton>,
    text_only: Retained<NSButton>,
    no_text: Retained<NSButton>,
    duplicates: Retained<NSButton>,
    selection_bar: Retained<NSView>,
    selection_label: Retained<NSTextField>,
    overview_bar: Retained<NSView>,
    overview_library: Retained<NSTextField>,
    overview_filtered: Retained<NSTextField>,
    overview_copy: Retained<NSButton>,
    filtered_ocr_copy: Retained<NSButton>,
    visible_text_copy: Retained<NSButton>,
    clear_filters: Retained<NSButton>,
    select_all: Retained<NSButton>,
    favorite_selected: Retained<NSButton>,
    unfavorite_checked: Retained<NSButton>,
    copy_list: Retained<NSButton>,
    ocr_copy_selected: Retained<NSButton>,
    selected_ocr_list_copy: Retained<NSButton>,
    selected_json_copy: Retained<NSButton>,
    selected_tsv_copy: Retained<NSButton>,
    selected_csv_copy: Retained<NSButton>,
    selected_paths_copy: Retained<NSButton>,
    selected_markdown_export: Retained<NSButton>,
    selected_tsv_export: Retained<NSButton>,
    selected_csv_export: Retained<NSButton>,
    selected_json_export: Retained<NSButton>,
    ocr_export_selected: Retained<NSButton>,
    ocr_export_busy: Cell<bool>,
    export_selected: Retained<NSButton>,
    trash_selected: Retained<NSButton>,
    empty_title: Retained<NSTextField>,
    empty_detail: Retained<NSTextField>,
    empty_reset: Retained<NSButton>,
    banner: Retained<NSView>,
    banner_label: Retained<NSTextField>,
    search: RefCell<HistorySearch>,
    search_field: Retained<NSSearchField>,
    tags: tags::TagControls,
    saved_filters: saved_filters::SavedFilterControls,
    /// In result order, only for the loaded pages.
    tiles: RefCell<Vec<Tile>>,
    /// Cells shown (a multiple of [`PAGE`]).
    limit: Cell<usize>,
    /// Callbacks that address a row by position belong to one grid only.
    grid_revision: Cell<u64>,
    loading: Cell<bool>,
    /// Eligible items after retention protections, and the age threshold in days.
    expired: Cell<(usize, u64)>,
    /// Last layout's width and content height, before filling the viewport.
    grid_content: Cell<CGSize>,
    cache: HistoryThumbnails,
    // Retain only images in the current grid, including pages past the
    // cache bound. Filtering must not pin every image ever displayed.
    displayed: RefCell<HashMap<Rc<str>, Retained<NSImage>>>,
    requested: RefCell<HashSet<Rc<str>>>,
    /// Thumbnail buttons by thumbnail key, for late images.
    thumb_buttons: RefCell<HashMap<Rc<str>, Vec<Retained<NSButton>>>>,
    cell_targets: RefCell<Vec<Retained<ActionTarget>>>,
    _bar_targets: RefCell<Vec<Retained<ActionTarget>>>,
    _delegate: RefCell<Option<Retained<WindowDelegate>>>,
    dates: Retained<NSDateFormatter>,
}

/// The open history window.
pub struct HistoryWindow {
    state: Rc<State>,
}

impl std::fmt::Debug for HistoryWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryWindow").finish_non_exhaustive()
    }
}

fn symbol_button(mtm: MainThreadMarker, symbol: &str, tip: &str, target: &ActionTarget) -> Retained<NSButton> {
    let b = match crate::util::symbol(symbol, tip) {
        // SAFETY: the target is kept alive by the window state.
        Some(img) => unsafe {
            NSButton::buttonWithImage_target_action(&img, Some(target), Some(ActionTarget::action()), mtm)
        },
        // SAFETY: as above.
        None => unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tip),
                Some(target),
                Some(ActionTarget::action()),
                mtm,
            )
        },
    };
    b.setBordered(false);
    b.setToolTip(Some(&NSString::from_str(tip)));
    b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    b
}

// These titles change in place when the language changes. Reserve enough
// room before the neighboring labels and selection actions are positioned.
fn localized_button_width(button: &NSButton, title: Msg) -> f64 {
    let mut width: f64 = 0.0;
    for lang in Language::ALL {
        button.setTitle(&NSString::from_str(title.text(lang)));
        button.sizeToFit();
        width = width.max(button.frame().size.width);
    }
    button.setTitle(&NSString::from_str(tr(title)));
    width.ceil()
}

fn kind_symbol(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Screenshot => "photo",
        ItemKind::Recording => "video.fill",
        ItemKind::Document => "pencil.and.outline",
    }
}

impl State {
    fn emit(&self, action: HistoryAction) {
        (self.sink)(UiEvent::History(self.resolve_open(action)));
    }

    // Thumbnails, the open button and Return all arrive here. Resolve the
    // live query, not the one active when a reusable tile was first drawn.
    fn resolve_open(&self, action: HistoryAction) -> HistoryAction {
        if let HistoryAction::Reopen(path) = &action {
            if let Some(request) = self.search.borrow().ocr_request(path) {
                return HistoryAction::LocateOcr(Box::new(request));
            }
        }
        action
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.search.borrow().selected().iter().cloned().collect();
        paths.sort();
        paths
    }

    fn update_layout(&self) {
        let content = self.window.contentView().map(|v| v.frame().size).unwrap_or(CGSize::new(WIDTH, HEIGHT));
        let bar_h = self.selection_bar.frame().size.height;
        let selection_h = if self.selection_bar.isHidden() { 0.0 } else { bar_h };
        let show_expired = self.expired.get().0 > 0 && !self.search.borrow().in_archive();
        let top = TOOLBAR + selection_h + if show_expired { BANNER } else { 0.0 };
        self.selection_bar.setFrame(cg_rect(Rect::new(0.0, content.height - TOOLBAR - bar_h, content.width, bar_h)));
        self.overview_bar.setFrame(cg_rect(Rect::new(
            0.0,
            content.height - BAR - OVERVIEW_H,
            content.width,
            OVERVIEW_H,
        )));
        self.banner.setHidden(!show_expired);
        self.banner.setFrame(cg_rect(Rect::new(
            0.0,
            content.height - TOOLBAR - selection_h - BANNER,
            content.width,
            BANNER,
        )));
        let scroll_height = (content.height - top).max(0.0);
        self.scroll.setFrame(cg_rect(Rect::new(0.0, 0.0, content.width, scroll_height)));
        // Keep the empty state centered in the actual viewport when a
        // retention or selection bar reduces its height.
        let mid = scroll_height / 2.0;
        self.empty_title.setFrame(cg_rect(Rect::new(
            PAD,
            mid + 4.0,
            (content.width - 2.0 * PAD).max(0.0),
            typography::BODY + 5.0 + 8.0,
        )));
        self.empty_detail.setFrame(cg_rect(Rect::new(
            PAD,
            mid - 22.0,
            (content.width - 2.0 * PAD).max(0.0),
            typography::BODY + 8.0,
        )));
        self.empty_reset.setFrame(cg_rect(Rect::new(
            (content.width - self.empty_reset.frame().size.width) / 2.0,
            mid - 62.0,
            self.empty_reset.frame().size.width,
            30.0,
        )));
    }

    fn update_selection_summary(&self, visible: &HistorySearch) {
        let help = NSString::from_str(tr(Self::annotation_target(visible).err().unwrap_or(Msg::HistoryAnnotateHelp)));
        self.preset_menu.setToolTip(Some(&help));
        self.preset_menu.setAccessibilityHelp(Some(&help));
        self.preset_menu.setEnabled(!self.loading.get());
        self.organize_menu.setEnabled(!self.loading.get());
        let selected_count = visible.selected().len();
        let all_visible = visible.all_selected();
        let has_selection = selected_count > 0;
        let label = trf(Msg::HistorySelectedCount, &[&selected_count]);
        self.selection_label.setStringValue(&NSString::from_str(&label));
        let tip = if has_selection { label.as_str() } else { tr(Msg::HistoryOcrSelectHint) };
        self.selection_label.setToolTip(Some(&NSString::from_str(tip)));
        for (button, title, help, empty) in [
            (&self.copy_list, Msg::HistoryCopyList, Msg::HistoryCopyListHelp, Msg::HistoryCopyListNone),
            (&self.ocr_copy_selected, Msg::HistoryCopyOcr, Msg::HistoryCopyOcrHelp, Msg::HistoryOcrNone),
            (
                &self.selected_ocr_list_copy,
                Msg::HistoryCopySelectedOcr,
                Msg::HistoryCopySelectedOcrHelp,
                Msg::HistorySelectedOcrNone,
            ),
            (
                &self.selected_json_copy,
                Msg::HistoryCopySelectedJson,
                Msg::HistoryCopySelectedJsonHelp,
                Msg::HistorySelectedJsonNone,
            ),
            (
                &self.selected_tsv_copy,
                Msg::HistoryCopySelectedTsv,
                Msg::HistoryCopySelectedTsvHelp,
                if visible.is_empty() { Msg::HistorySelectedTsvNoMatches } else { Msg::HistorySelectedTsvNone },
            ),
            (
                &self.selected_csv_copy,
                Msg::HistoryCopySelectedCsv,
                Msg::HistoryCopySelectedCsvHelp,
                if visible.is_empty() { Msg::HistorySelectedCsvNoMatches } else { Msg::HistorySelectedCsvNone },
            ),
            (
                &self.selected_paths_copy,
                Msg::HistoryCopySelectedPaths,
                Msg::HistoryCopySelectedPathsHelp,
                if visible.is_empty() { Msg::HistorySelectedPathsNoMatches } else { Msg::HistorySelectedPathsNone },
            ),
            (
                &self.selected_csv_export,
                Msg::HistoryExportSelectedCsv,
                Msg::HistoryExportSelectedCsvHelp,
                if visible.is_empty() {
                    Msg::HistoryExportSelectedCsvNoMatches
                } else {
                    Msg::HistoryExportSelectedCsvNone
                },
            ),
            (
                &self.selected_json_export,
                Msg::HistoryExportSelectedJson,
                Msg::HistoryExportSelectedJsonHelp,
                if visible.is_empty() {
                    Msg::HistoryExportSelectedJsonNoMatches
                } else {
                    Msg::HistoryExportSelectedJsonNone
                },
            ),
            (
                &self.selected_markdown_export,
                Msg::HistoryExportSelectedMarkdown,
                Msg::HistoryExportSelectedMarkdownHelp,
                if visible.is_empty() {
                    Msg::HistoryExportSelectedMarkdownNoMatches
                } else {
                    Msg::HistoryExportSelectedMarkdownNone
                },
            ),
            (
                &self.selected_tsv_export,
                Msg::HistoryExportSelectedTsv,
                Msg::HistoryExportSelectedTsvHelp,
                if visible.is_empty() {
                    Msg::HistoryExportSelectedTsvNoMatches
                } else {
                    Msg::HistoryExportSelectedTsvNone
                },
            ),
            (&self.ocr_export_selected, Msg::HistoryExportOcr, Msg::HistoryOcrHelp, Msg::HistoryOcrNone),
        ] {
            button.setTitle(&NSString::from_str(tr(title)));
            let help = NSString::from_str(tr(if has_selection { help } else { empty }));
            button.setToolTip(Some(&help));
            button.setAccessibilityHelp(Some(&help));
        }
        self.select_all.setTitle(&NSString::from_str(tr(if all_visible {
            Msg::HistoryDeselectAll
        } else {
            Msg::HistorySelectAll
        })));
        let (favorite, affected) = visible.selected_favorite_change();
        let (title, help) = if favorite {
            (Msg::HistoryFavoriteSelected, Msg::HistoryFavoriteSelectedHelp)
        } else {
            (Msg::HistoryUnfavoriteSelected, Msg::HistoryUnfavoriteSelectedHelp)
        };
        self.favorite_selected.setTitle(&NSString::from_str(&trf(title, &[&affected])));
        let help = NSString::from_str(tr(if has_selection { help } else { Msg::HistoryFavoriteNone }));
        self.favorite_selected.setToolTip(Some(&help));
        self.favorite_selected.setAccessibilityHelp(Some(&help));
        self.favorite_selected.setEnabled(!self.loading.get());
        let (count, help) = match Self::unfavorite_targets(visible) {
            Ok(paths) => (paths.count(), Msg::HistoryUnfavoriteCheckedHelp),
            Err(reason) => (0, reason),
        };
        self.unfavorite_checked.setTitle(&NSString::from_str(&trf(Msg::HistoryUnfavoriteChecked, &[&count])));
        let help = NSString::from_str(tr(help));
        self.unfavorite_checked.setToolTip(Some(&help));
        self.unfavorite_checked.setAccessibilityHelp(Some(&help));
        self.unfavorite_checked.setEnabled(!self.loading.get());
        // Keep Add Tag available with no selection so it can explain the
        // required action instead of silently ignoring the click.
        self.tags.set_editable(!self.loading.get());
        self.copy_list.setEnabled(has_selection);
        self.ocr_copy_selected.setEnabled(has_selection);
        // Allow an empty click to explain the selection requirement.
        self.selected_ocr_list_copy.setEnabled(!self.loading.get());
        self.selected_json_copy.setEnabled(!self.loading.get());
        self.selected_tsv_copy.setEnabled(!self.loading.get());
        self.selected_csv_copy.setEnabled(!self.loading.get());
        self.selected_paths_copy.setEnabled(!self.loading.get());
        self.update_export_controls(has_selection);
        self.export_selected.setTitle(&NSString::from_str(tr(Msg::HistoryExport)));
        self.trash_selected.setTitle(&NSString::from_str(tr(Msg::HistoryTrashSelected)));
        self.export_selected.setEnabled(has_selection);
        self.trash_selected.setEnabled(has_selection);
    }

    fn update_export_controls(&self, has_selection: bool) {
        let ready = !self.loading.get() && !self.ocr_export_busy.get();
        self.selected_csv_export.setEnabled(ready);
        self.selected_json_export.setEnabled(ready);
        self.selected_markdown_export.setEnabled(ready);
        self.selected_tsv_export.setEnabled(ready);
        self.ocr_export_selected.setEnabled(ready && has_selection);
    }

    fn overview_line(label: Msg, stats: HistoryStats) -> String {
        trf(
            Msg::HistoryOverviewLine,
            &[
                &tr(label),
                &stats.total,
                &tr(Msg::HistoryOverviewFavorites),
                &stats.favorites,
                &tr(Msg::HistoryOverviewOcr),
                &stats.ocr_text,
                &tr(Msg::HistoryOverviewTags),
                &stats.tag_kinds,
                &tr(Msg::HistoryOverviewRecent7),
                &stats.last_7_days,
            ],
        )
    }

    fn show_overview(&self, overview: HistoryOverview) {
        self.overview_bar.setHidden(self.loading.get());
        self.overview_copy.setTitle(&NSString::from_str(tr(Msg::HistoryOverviewCopy)));
        self.clear_filters.setTitle(&NSString::from_str(tr(Msg::HistoryClearFilters)));
        let reset_help = NSString::from_str(tr(Msg::HistoryClearFiltersHelp));
        self.clear_filters.setToolTip(Some(&reset_help));
        self.clear_filters.setAccessibilityHelp(Some(&reset_help));
        let archive = self.search.borrow().in_archive();
        let library = if archive && overview.library.total == 0 {
            tr(Msg::HistoryArchiveEmpty).to_owned()
        } else if archive {
            Self::overview_line(Msg::HistoryArchiveLabel, overview.library)
        } else if overview.library.total == 0 {
            tr(Msg::HistoryOverviewNoLibrary).to_owned()
        } else {
            Self::overview_line(Msg::HistoryOverviewLibrary, overview.library)
        };
        let search = self.search.borrow();
        let filters = search.filters();
        self.sync_reset_controls(&search);
        self.sync_status(&search);
        let filtered = if overview.library.total == 0 {
            String::new()
        } else if overview.filtered.total == 0 && filters.has_status_filter() {
            tr(Msg::HistoryOverviewNoResults).to_owned()
        } else if filters.no_text && filters.untagged_only {
            Self::overview_line(Msg::HistoryOverviewUntaggedNoText, overview.filtered)
        } else if filters.no_text {
            Self::overview_line(Msg::HistoryOverviewNoText, overview.filtered)
        } else if filters.untagged_only {
            Self::overview_line(Msg::HistoryOverviewUntagged, overview.filtered)
        } else if overview.filtered.total == 0 {
            tr(Msg::HistoryOverviewNoResults).to_owned()
        } else {
            Self::overview_line(Msg::HistoryOverviewFiltered, overview.filtered)
        };
        drop(search);
        for (label, line) in [(&self.overview_library, library), (&self.overview_filtered, filtered)] {
            let text = NSString::from_str(&line);
            label.setStringValue(&text);
            label.setToolTip(Some(&text));
        }
        let can_copy = overview.can_copy();
        self.overview_copy.setEnabled(can_copy);
        let help = NSString::from_str(tr(if can_copy {
            Msg::HistoryOverviewCopyHelp
        } else if overview.library.total == 0 {
            Msg::HistoryOverviewNoLibrary
        } else {
            Msg::HistoryOverviewCopyNone
        }));
        self.overview_copy.setToolTip(Some(&help));
        self.overview_copy.setAccessibilityHelp(Some(&help));

        // Keep the action available so a click can explain empty results,
        // including a date range that expired just before the click.
        self.filtered_ocr_copy.setTitle(&NSString::from_str(tr(Msg::HistoryCopyFilteredOcr)));
        self.filtered_ocr_copy.setEnabled(!self.loading.get());
        let help = NSString::from_str(tr(if !can_copy {
            Msg::HistoryOverviewCopyNone
        } else if overview.filtered.ocr_text == 0 {
            Msg::HistoryFilteredOcrEmpty
        } else {
            Msg::HistoryCopyFilteredOcrHelp
        }));
        self.filtered_ocr_copy.setToolTip(Some(&help));
        self.filtered_ocr_copy.setAccessibilityHelp(Some(&help));

        self.visible_text_copy.setTitle(&NSString::from_str(tr(Msg::HistoryCopyVisibleText)));
        self.visible_text_copy.setEnabled(!self.loading.get());
        let help = NSString::from_str(tr(if overview.library.total == 0 {
            Msg::HistoryOverviewNoLibrary
        } else if !can_copy {
            Msg::HistoryOverviewCopyNone
        } else if overview.filtered.ocr_text == 0 {
            Msg::HistoryFilteredOcrEmpty
        } else {
            Msg::HistoryCopyVisibleTextHelp
        }));
        self.visible_text_copy.setToolTip(Some(&help));
        self.visible_text_copy.setAccessibilityHelp(Some(&help));
    }

    fn item_at(&self, index: Option<usize>) -> Option<(usize, PathBuf)> {
        let index = index?;
        self.search.borrow().get_before_ocr(index).map(|item| (index, item.path.clone()))
    }

    fn restored_index(&self, index: usize, path: &std::path::Path) -> usize {
        crate::history_keys::restore(&self.search.borrow(), self.limit.get(), index, path).unwrap_or(0)
    }

    fn refresh_overview(self: &Rc<Self>) -> HistoryOverview {
        self.refresh_grid(self.focused_index(), false)
    }

    fn refresh_grid(self: &Rc<Self>, focus: Option<usize>, force_rebuild: bool) -> HistoryOverview {
        let previous = self.item_at(focus);
        let (now, local_day) = local_clock();
        let (overview, changed) = self.search.borrow_mut().refresh_overview(now, local_day);
        self.show_overview(overview);
        if changed {
            self.rebuild_grid(previous.map(|(index, path)| self.restored_index(index, &path)));
        } else if force_rebuild {
            self.rebuild_grid(focus);
        }
        overview
    }

    // The upper bound can move within a day, including when the clock is
    // corrected. A weak reference lets the timer stop after the window closes.
    fn watch_clock(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        crate::util::schedule_timer(60.0, true, move || {
            let Some(state) = weak.upgrade() else { return false };
            state.refresh_overview();
            true
        });
    }

    fn update_selection_controls(&self, visible: &HistorySearch) {
        self.update_selection_summary(visible);
        // Select All stays reachable before the first individual selection.
        self.selection_bar.setHidden(visible.is_empty());
        self.update_layout();
    }

    // A query or OCR backfill can change a snippet without moving any tile.
    fn sync_snippets(&self, search: &HistorySearch) {
        for (tile, item) in self.tiles.borrow().iter().zip(search.iter()) {
            tile.sync_snippet(search.snippet(item));
        }
    }

    fn update_query(self: &Rc<Self>, query: &str) {
        let mut search = self.search.borrow_mut();
        let had_selection = !search.selected().is_empty();
        let changed = search.set_query(query);
        let cleared = had_selection && search.selected().is_empty();
        let has_date_filter = search.time_range() != HistoryTimeRange::All;
        drop(search);
        if !changed && !cleared {
            self.sync_snippets(&self.search.borrow());
        }
        if changed || cleared {
            self.limit.set(PAGE);
            self.rebuild();
        } else if has_date_filter {
            // All prior hits may still match the query, but midnight can
            // replace them before the next clock tick.
            self.refresh_overview();
        } else {
            let search = self.search.borrow();
            self.sync_reset_controls(&search);
            // Narrowing the query can remove candidates from other segments
            // even when every row in the selected segment still matches.
            if search.filters().has_status_filter() {
                self.sync_status(&search);
            }
        }
    }

    fn sync_reset_controls(&self, visible: &HistorySearch) {
        let can_reset = !self.loading.get()
            && (visible.active_album().is_some() || visible.filters() != &HistoryFilters::default());
        self.clear_filters.setHidden(!can_reset || visible.is_empty());
        self.empty_reset.setHidden(!can_reset || !visible.is_empty());
    }

    fn update_result_status(&self, visible: &HistorySearch) {
        let total = visible.len();
        let count = if total == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
        self.count.setStringValue(&NSString::from_str(&trf(count, &[&total])));
        self.empty_title.setHidden(total != 0);
        let filters = visible.filters();
        let loading = self.loading.get();
        if !visible.is_empty() {
            self.empty_detail.setHidden(true);
            return;
        }
        let (title, detail) = if loading {
            (Msg::HistoryLoading, "")
        } else if visible.active_album().is_some_and(|i| visible.album_counts()[i] == 0) {
            (Msg::HistoryAlbumNoMatches, tr(Msg::HistoryAlbumNoMatchesHelp))
        } else if !visible.has_items() && visible.in_archive() {
            (Msg::HistoryArchiveEmpty, tr(Msg::HistoryArchiveEmptyHelp))
        } else if !visible.has_items() && visible.has_archived_items() {
            (Msg::HistoryArchiveActiveEmpty, tr(Msg::HistoryArchiveActiveHelp))
        } else if !visible.has_items() {
            (Msg::HistoryEmptyTitle, tr(Msg::HistoryEmptyDetail))
        } else if filters.filter == Filter::Recordings
            && (filters.text_only
                || filters.no_text
                || matches!(filters.status, HistoryStatus::WithOcr | HistoryStatus::WithoutOcr))
        {
            (Msg::HistoryNoFilterMatches, tr(Msg::HistoryRecordingTextHelp))
        } else if (filters.text_only && filters.status == HistoryStatus::WithoutOcr)
            || (filters.no_text && filters.status == HistoryStatus::WithOcr)
        {
            (Msg::HistoryNoFilterMatches, tr(Msg::HistoryStatusConflictHelp))
        } else if (filters.ocr_length == HistoryOcrLength::NoText
            && (filters.text_only || filters.status == HistoryStatus::WithOcr))
            || (matches!(filters.ocr_length, HistoryOcrLength::Short | HistoryOcrLength::Long)
                && (filters.filter == Filter::Recordings
                    || filters.no_text
                    || filters.status == HistoryStatus::WithoutOcr))
        {
            (Msg::HistoryNoFilterMatches, tr(Msg::HistoryOcrLengthConflict))
        } else if filters.untagged_only && filters.tag_status == HistoryTagStatus::Tagged {
            (Msg::HistoryNoFilterMatches, tr(Msg::HistoryTagStatusCheckboxConflict))
        } else if filters.tag_filter.is_some() && filters.tag_status == HistoryTagStatus::Untagged {
            (Msg::HistoryNoFilterMatches, tr(Msg::HistoryTagStatusNamedConflict))
        } else if matches!(filters.time_range, HistoryTimeRange::Day(_)) {
            (Msg::HistoryCalendarEmptyDay, tr(Msg::HistoryCalendarEmptyHelp))
        } else {
            if visible.has_query() {
                (Msg::HistoryNoMatches, tr(Msg::HistorySearchEmptyHelp))
            } else {
                (Msg::HistoryNoFilterMatches, tr(Msg::HistoryNoFilterMatchesDetail))
            }
        };
        self.empty_title.setStringValue(&NSString::from_str(tr(title)));
        self.empty_detail.setStringValue(&NSString::from_str(detail));
        self.empty_detail.setHidden(detail.is_empty());
    }

    fn show_all_captures(self: &Rc<Self>) {
        let previous = self.item_at(self.focused_index());
        self.search.borrow_mut().reset_filters();
        let (now, local_day) = local_clock();
        self.sync_filters(now, local_day, previous);
    }

    fn sync_filters(
        self: &Rc<Self>,
        now: u64,
        local_day: impl Fn(u64) -> HistoryDay,
        previous: Option<(usize, PathBuf)>,
    ) {
        let search = self.search.borrow();
        let filters = search.filters();
        self.search_field.setStringValue(&NSString::from_str(&filters.query));
        self.sync_filter_checkboxes();
        let kind = Filter::ALL.iter().position(|&f| f == filters.filter).unwrap_or(0);
        self.type_filter.setSelectedSegment(kind as isize);
        Self::configure_time_range(&self.time_range, filters.time_range);
        self.tags.sync(&search);
        self.configure_albums(&search);
        drop(search);
        self.rebuild_filtered(now, local_day, previous);
    }

    fn update_text_filter(self: &Rc<Self>, set: fn(&mut HistorySearch, bool), enabled: bool) {
        set(&mut self.search.borrow_mut(), enabled);
        self.sync_filter_checkboxes();
        self.limit.set(PAGE);
        self.rebuild();
    }

    fn update_status(self: &Rc<Self>, status: HistoryStatus) {
        self.search.borrow_mut().set_status(status);
        self.sync_filter_checkboxes();
        self.limit.set(PAGE);
        self.rebuild();
    }

    fn update_tag_status(self: &Rc<Self>, status: HistoryTagStatus) {
        // Resolve the focused path before the result positions change.
        let previous = self.item_at(self.focused_index());
        self.search.borrow_mut().set_tag_status(status);
        self.limit.set(PAGE);
        self.rebuild_at(previous.map(|(index, path)| self.restored_index(index, &path)));
    }

    fn update_ocr_length(self: &Rc<Self>, length: HistoryOcrLength) {
        let previous = self.item_at(self.focused_index());
        self.search.borrow_mut().set_ocr_length(length);
        self.limit.set(PAGE);
        self.rebuild_at(previous.map(|(index, path)| self.restored_index(index, &path)));
    }

    fn sync_status(&self, search: &HistorySearch) {
        let counts = search.quick_filter_counts();
        let status = counts.status.map(|(s, n)| (s.msg(), n, s == search.filters().status));
        let tags = counts.tag_status.map(|(s, n)| (s.msg(), n, s == search.filters().tag_status));
        let lengths = counts.ocr_length.map(|(s, n)| (s.msg(), n, s == search.filters().ocr_length));
        let length_help = trf(Msg::HistoryOcrLengthHelp, &[&HistoryOcrLength::SHORT_MAX_CHARS]);
        for (label, control, title, help, segments) in [
            (&self.status_label, &self.status_filter, Msg::HistoryStatusLabel, tr(Msg::HistoryStatusHelp), &status[..]),
            (
                &self.tag_status_label,
                &self.tag_status_filter,
                Msg::HistoryTagStatusLabel,
                tr(Msg::HistoryTagStatusHelp),
                &tags[..],
            ),
            (
                &self.ocr_length_label,
                &self.ocr_length_filter,
                Msg::HistoryOcrLengthLabel,
                length_help.as_str(),
                &lengths[..],
            ),
        ] {
            let title = NSString::from_str(tr(title));
            label.setStringValue(&title);
            control.setAccessibilityLabel(Some(&title));
            let help = NSString::from_str(help);
            control.setToolTip(Some(&help));
            control.setAccessibilityHelp(Some(&help));
            control.setEnabled(!self.loading.get());
            for (index, &(msg, total, selected)) in segments.iter().enumerate() {
                let text = NSString::from_str(&trf(msg, &[&total]));
                control.setLabel_forSegment(&text, index as isize);
                if selected {
                    control.setSelectedSegment(index as isize);
                }
            }
        }
    }

    fn sync_filter_checkboxes(&self) {
        let search = self.search.borrow();
        let filters = search.filters();
        for (button, title, help, enabled) in [
            (&self.favorites_only, Msg::HistoryFavoritesOnly, Msg::HistoryFavoritesHelp, filters.favorites_only),
            (&self.text_only, Msg::HistoryTextOnly, Msg::HistoryTextOnlyHelp, filters.text_only),
            (&self.no_text, Msg::HistoryNoText, Msg::HistoryNoTextHelp, filters.no_text),
        ] {
            button.setTitle(&NSString::from_str(tr(title)));
            button.setState(if enabled { NSControlStateValueOn } else { NSControlStateValueOff });
            let help = NSString::from_str(tr(help));
            button.setToolTip(Some(&help));
            button.setAccessibilityHelp(Some(&help));
        }
        let hint = if filters.text_only {
            Msg::HistoryTextPlaceholder
        } else if filters.no_text || filters.status == HistoryStatus::WithoutOcr {
            Msg::HistoryNoTextPlaceholder
        } else {
            Msg::HistorySearchPlaceholder
        };
        let hint = NSString::from_str(tr(hint));
        self.search_field.setPlaceholderString(Some(&hint));
        self.search_field.setAccessibilityLabel(Some(&hint));
        let help = NSString::from_str(tr(Msg::HistorySearchHelp));
        self.search_field.setAccessibilityHelp(Some(&help));
        self.search_field.setToolTip(Some(&help));
    }

    fn configure_time_range(popup: &NSPopUpButton, selected: HistoryTimeRange) {
        popup.removeAllItems();
        for range in HistoryTimeRange::ALL {
            popup.addItemWithTitle(&NSString::from_str(tr(range.msg())));
        }
        popup.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryCalendar)));
        let index = if let HistoryTimeRange::Day(date) = selected {
            popup.addItemWithTitle(&NSString::from_str(&date.to_string()));
            HistoryTimeRange::ALL.len() + 1
        } else {
            HistoryTimeRange::ALL.iter().position(|&r| r == selected).unwrap_or(0)
        };
        popup.selectItemAtIndex(index as isize);
        popup.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryTimeRangeLabel))));
        let help = NSString::from_str(tr(Msg::HistoryTimeRangeHelp));
        popup.setToolTip(Some(&help));
        popup.setAccessibilityHelp(Some(&help));
    }

    fn configure_sort(&self) {
        let label = NSString::from_str(tr(Msg::HistorySortLabel));
        self.sort_label.setStringValue(&label);
        self.sort_menu.setAccessibilityLabel(Some(&label));
        let help = NSString::from_str(tr(Msg::HistorySortHelp));
        self.sort_menu.setToolTip(Some(&help));
        self.sort_menu.setAccessibilityHelp(Some(&help));
        self.sort_menu.removeAllItems();
        let selected = self.search.borrow().sort();
        for (index, sort) in HistorySort::ALL.into_iter().enumerate() {
            self.sort_menu.addItemWithTitle(&NSString::from_str(tr(sort.msg())));
            if sort == selected {
                self.sort_menu.selectItemAtIndex(index as isize);
            }
        }
    }

    fn configure_presets(&self) {
        self.preset_menu.removeAllItems();
        let title = NSString::from_str(tr(Msg::HistoryAnnotateWith));
        self.preset_menu.setAccessibilityLabel(Some(&title));
        self.preset_menu.addItemWithTitle(&title);
        for (label, _) in AnnotationTemplate::presets() {
            self.preset_menu.addItemWithTitle(&NSString::from_str(tr(label)));
        }
        self.preset_menu.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryBatchTemplates)));
        self.preset_menu.addItemWithTitle(&NSString::from_str(tr(Msg::HistoryBatchUndo)));
        self.preset_menu.selectItemAtIndex(0);
    }

    fn annotation_target(visible: &HistorySearch) -> Result<&HistoryItem, Msg> {
        if !visible.has_items() {
            return Err(Msg::HistoryOverviewNoLibrary);
        }
        if visible.is_empty() {
            return Err(Msg::HistoryNoFilterMatches);
        }
        if visible.selected().is_empty() {
            return Err(Msg::HistoryAnnotateOne);
        }
        let item = visible.checked_items().next().ok_or(Msg::HistoryAnnotateOne)?;
        if item.kind == ItemKind::Recording && visible.selected().len() == 1 {
            return Err(Msg::HistoryAnnotateRecording);
        }
        Ok(item)
    }

    fn annotate_with_preset(self: &Rc<Self>) {
        let index = self.preset_menu.indexOfSelectedItem();
        self.preset_menu.selectItemAtIndex(0);
        if self.loading.get() || index <= 0 {
            return;
        }
        let presets = AnnotationTemplate::presets();
        let slot = index as usize - 1;
        if slot == presets.len() + 1 {
            return self.emit(HistoryAction::UndoTemplates);
        }
        if slot > presets.len() {
            return;
        }
        let selected = presets.get(slot).map(|&(_, template)| template);
        self.refresh_overview();
        let search = self.search.borrow();
        let action = match Self::annotation_target(&search) {
            Ok(item) => match selected {
                Some(template) if search.selected().len() == 1 => {
                    HistoryAction::AnnotateWith(item.path.clone(), template)
                }
                _ => {
                    let targets = search.checked_annotations();
                    if targets.eligible() == 0 {
                        HistoryAction::AnnotationHint(Msg::HistoryAnnotateRecording)
                    } else {
                        HistoryAction::ApplyTemplates(targets, selected)
                    }
                }
            },
            Err(reason) => HistoryAction::AnnotationHint(reason),
        };
        drop(search);
        self.emit(action);
    }

    fn update_sort(self: &Rc<Self>) {
        // Read the live menu, never a queued index from a previous choice.
        let index = self.sort_menu.indexOfSelectedItem();
        let Some(&sort) = HistorySort::ALL.get(index as usize) else { return };
        let previous = self.item_at(self.focused_index());
        if self.search.borrow_mut().set_sort(sort) {
            // No filter or date refresh. Keep counts, loaded pages and checked paths.
            self.rebuild_grid(previous.map(|(index, path)| self.restored_index(index, &path)));
        }
    }

    fn update_time_range(self: &Rc<Self>, range: HistoryTimeRange) {
        let (now, local_day) = local_clock();
        self.apply_time_range(range, now, local_day);
    }

    fn apply_time_range(self: &Rc<Self>, range: HistoryTimeRange, now: u64, local_day: impl Fn(u64) -> HistoryDay) {
        let previous = self.item_at(self.focused_index());
        self.search.borrow_mut().set_time_range(range, now, &local_day);
        Self::configure_time_range(&self.time_range, range);
        self.rebuild_filtered(now, local_day, previous);
    }

    // The filter was just applied with this clock. Use it for the counters too.
    fn rebuild_filtered(
        self: &Rc<Self>,
        now: u64,
        local_day: impl Fn(u64) -> HistoryDay,
        previous: Option<(usize, PathBuf)>,
    ) {
        self.limit.set(PAGE);
        let overview = self.search.borrow().overview(now, local_day);
        self.show_overview(overview);
        self.rebuild_grid(previous.map(|(index, path)| self.restored_index(index, &path)));
    }

    fn toggle_cell(&self, revision: u64, index: usize, selected: bool) {
        if self.grid_revision.get() == revision {
            self.toggle_selection(index, selected);
        }
    }

    fn show_more(self: &Rc<Self>, revision: u64) {
        if self.grid_revision.get() == revision && self.limit.get() < self.search.borrow().len() {
            self.limit.set(self.limit.get().saturating_add(PAGE));
            self.rebuild();
        }
    }

    fn toggle_selection(&self, index: usize, selected: bool) {
        self.search.borrow_mut().set_selected(index, selected);
        let visible = self.search.borrow();
        if let Some(checked) = visible.get(index) {
            // A checked path can appear on multiple loaded pages. Keep every
            // matching checkbox and its accessibility label in sync.
            let focus = self.focused_index();
            let lang = language();
            let mut labels = HistoryLabels::new(lang);
            for (i, (tile, item)) in self.tiles.borrow().iter().zip(visible.iter()).enumerate() {
                if item.path == checked.path {
                    tile.sync_selection(lang, selected, || NSString::from_str(labels.thumbnail(item, selected)));
                    if focus == Some(i) {
                        tile.notify_selection();
                    }
                }
            }
        }
        self.update_selection_summary(&visible);
    }

    fn select_all(&self, selected: bool) {
        self.search.borrow_mut().set_all_selected(selected);
        self.sync_checks();
    }

    fn sync_checks(&self) {
        let visible = self.search.borrow();
        // Preserve native focus and all loaded thumbnails and action targets.
        let focus = self.focused_index();
        // Resolve the language once for the whole selection, including cache misses.
        let lang = language();
        let mut labels = HistoryLabels::new(lang);
        for (index, (tile, item)) in self.tiles.borrow().iter().zip(visible.iter()).enumerate() {
            let selected = visible.selected().contains(&item.path);
            if (tile.check.state() == NSControlStateValueOn) != selected {
                tile.sync_selection(lang, selected, || NSString::from_str(labels.thumbnail(item, selected)));
                if focus == Some(index) {
                    tile.notify_selection();
                }
            }
        }
        self.update_selection_summary(&visible);
    }

    fn export_selection(self: &Rc<Self>) {
        self.refresh_overview();
        let search = self.search.borrow();
        let count = search.selected().len();
        if count == 0 {
            return;
        }
        let sources: Vec<_> = search.checked_items().filter_map(lumora_core::export::ExportSource::from_item).collect();
        drop(search);
        self.emit(HistoryAction::ExportMany { skipped: count - sources.len(), sources });
    }

    fn set_favorites(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        // A relative date filter can expire between the last timer tick and the click.
        self.refresh_overview();
        let search = self.search.borrow();
        let paths = search.selected().iter().cloned().collect();
        let (favorite, _) = search.selected_favorite_change();
        drop(search);
        // An empty click still supersedes pending feedback and explains how to select.
        self.emit(HistoryAction::SetFavorites { favorite, paths });
    }

    fn unfavorite_targets(visible: &HistorySearch) -> Result<impl Iterator<Item = &std::path::Path>, Msg> {
        if visible.is_empty() {
            return Err(Msg::HistoryUnfavoriteCheckedNoMatches);
        }
        if visible.selected().is_empty() {
            return Err(Msg::HistoryUnfavoriteCheckedNone);
        }
        let mut paths = visible.selected_paths_with_favorite(true).peekable();
        if paths.peek().is_none() {
            return Err(Msg::HistoryUnfavoriteCheckedNoFavorites);
        }
        Ok(paths)
    }

    fn unfavorite_checked(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        // Refresh relative dates before freezing the checked, starred subset.
        self.refresh_overview();
        let action = match Self::unfavorite_targets(&self.search.borrow()) {
            Ok(paths) => HistoryAction::SetFavorites { paths: paths.map(PathBuf::from).collect(), favorite: false },
            Err(reason) => HistoryAction::FavoriteHint(reason),
        };
        self.emit(action);
    }

    fn copy_favorite_list(self: &Rc<Self>) {
        self.refresh_overview();
        let list = self.search.borrow().favorite_list();
        if let Some(list) = list {
            self.emit(HistoryAction::CopyFavoriteList(list, language()));
        }
    }

    fn copy_overview(self: &Rc<Self>) {
        let overview = self.refresh_overview();
        if overview.can_copy() {
            self.emit(HistoryAction::CopyOverview(overview, language()));
        }
    }

    fn copy_filtered_ocr(self: &Rc<Self>) {
        self.refresh_overview();
        let list = self.search.borrow().filtered_ocr_list();
        self.emit(HistoryAction::CopyFilteredOcr(list, language()));
    }

    fn copy_text_action(path: PathBuf) -> HistoryAction {
        HistoryAction::CopyText(path, lumora_capture::clipboard::change_count())
    }

    fn copy_visible_text(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopyVisibleText(search.filtered_ocr_list(), clipboard)
        });
    }

    fn copy_selected_ocr(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopySelectedOcr(search.selected_ocr_list(), language(), clipboard)
        });
    }

    fn copy_selected_json(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopySelectedJson(search.selected_ocr_list(), clipboard)
        });
    }

    fn copy_selected_tsv(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopySelectedTsv(search.selected_ocr_list(), clipboard)
        });
    }

    fn copy_selected_csv(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopySelectedCsv(search.selected_ocr_list(), clipboard)
        });
    }

    fn copy_selected_paths(self: &Rc<Self>) {
        self.snapshot_copy_action(|search, clipboard| {
            HistoryAction::CopySelectedPaths(search.selected_path_list(), clipboard)
        });
    }

    fn snapshot_copy_action(self: &Rc<Self>, action: impl FnOnce(&HistorySearch, isize) -> HistoryAction) {
        if self.loading.get() {
            return;
        }
        // Snapshot before both the selection walk and the queued UI event.
        let clipboard = lumora_capture::clipboard::change_count();
        self.refresh_overview();
        let event = action(&self.search.borrow(), clipboard);
        self.emit(event);
    }

    fn copy_ocr_markdown(self: &Rc<Self>) {
        let clipboard = lumora_capture::clipboard::change_count();
        self.ocr_selection_action(|rows| HistoryAction::CopyOcrMarkdown(rows, clipboard));
    }

    fn export_selected_csv(self: &Rc<Self>) {
        self.export_selected_list(HistoryAction::ExportSelectedCsv);
    }

    fn export_selected_json(self: &Rc<Self>) {
        self.export_selected_list(HistoryAction::ExportSelectedJson);
    }

    fn export_selected_markdown(self: &Rc<Self>) {
        let lang = language();
        self.export_selected_list(|list| HistoryAction::ExportSelectedMarkdown(list, lang));
    }

    fn export_selected_tsv(self: &Rc<Self>) {
        self.export_selected_list(HistoryAction::ExportSelectedTsv);
    }

    fn export_selected_list(
        self: &Rc<Self>,
        action: impl FnOnce(lumora_core::history::SelectedOcrList) -> HistoryAction,
    ) {
        if self.loading.get() || self.ocr_export_busy.get() {
            return;
        }
        self.refresh_overview();
        let list = self.search.borrow().selected_ocr_list();
        self.emit(action(list));
    }

    fn export_ocr_selection(self: &Rc<Self>) {
        if !self.ocr_export_busy.get() {
            self.ocr_selection_action(HistoryAction::ExportOcrMarkdown);
        }
    }

    fn ocr_selection_action(self: &Rc<Self>, action: impl FnOnce(lumora_core::history::CheckedOcr) -> HistoryAction) {
        self.refresh_overview();
        let rows = self.search.borrow().checked_ocr();
        if let Some(rows) = rows {
            self.emit(action(rows));
        }
    }

    fn update_banner(&self) {
        let (n, days) = self.expired.get();
        let show = n > 0;
        if show {
            self.banner_label.setStringValue(&NSString::from_str(&trf(Msg::HistoryRetentionBanner, &[&n, &days])));
        }
    }

    fn grid_width(&self) -> f64 {
        self.scroll.contentSize().width.max(MIN_W - 40.0)
    }

    fn fit_grid(&self) {
        let content = self.grid_content.get();
        let height = content.height.max(self.scroll.contentSize().height);
        self.grid.setFrame(CGRect::new(CGPoint::ZERO, CGSize::new(content.width, height)));
    }

    fn relayout_if_needed(self: &Rc<Self>) {
        self.update_layout();
        if (self.grid_width() - self.grid_content.get().width).abs() >= 1.0 {
            self.rebuild();
        } else {
            // Height-only resizes can reuse every cell and the previous search.
            self.fit_grid();
        }
    }

    /// Lay the cells out again from the items, filter and search.
    fn rebuild(self: &Rc<Self>) {
        self.rebuild_at(self.focused_index());
    }

    fn rebuild_at(self: &Rc<Self>, focus: Option<usize>) {
        self.refresh_grid(focus, true);
    }

    // The caller has already refreshed the overview and its time bounds.
    fn rebuild_grid(self: &Rc<Self>, focus: Option<usize>) {
        let revision = self.grid_revision.get().wrapping_add(1);
        self.grid_revision.set(revision);
        let visible = self.search.borrow();
        self.update_selection_controls(&visible);
        let mtm = self.mtm;
        for v in self.grid.subviews().iter() {
            v.removeFromSuperview();
        }
        self.thumb_buttons.borrow_mut().clear();
        let mut targets = Vec::new();
        let width = self.grid_width();
        let grid = Grid::new(width);
        let total = visible.len();
        let shown = total.min(self.limit.get());
        let more = shown < total;
        let mut tiles = Vec::with_capacity(shown);
        let keyboard_help = NSString::from_str(tr(Msg::HistoryKeyboardHelp));
        let height = grid.content_height(shown, if more { 48.0 } else { 0.0 });
        self.grid_content.set(CGSize::new(width, height));
        self.fit_grid();

        self.update_result_status(&visible);

        let previous = self.displayed.take();
        let mut displayed = HashMap::with_capacity(shown);
        let mut wanted = Vec::new();
        let thumb_h = grid.thumb_height();
        let lang = language();
        let mut labels = HistoryLabels::new(lang);
        let mut tips = HistoryTips::new(lang);
        let select_tip = NSString::from_str(tips.select.text);
        for (i, (item, key)) in visible.thumbnail_rows(shown).enumerate() {
            let (x, y) = grid.origin(i);
            let cw = grid.cell_width;
            let cell = FlippedView::new(mtm, cg_rect(Rect::new(x, y, cw, grid.cell_height)));

            // Selection is independent from the thumbnail action, so the
            // checkbox sits above the image and never opens the item.
            let selected = visible.selected().contains(&item.path);
            let file_name = item.display_title();
            let weak = Rc::downgrade(self);
            let selection_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
                let Some(button) = sender.downcast_ref::<NSButton>() else { return };
                if let Some(s) = weak.upgrade() {
                    s.toggle_cell(revision, i, button.state() == NSControlStateValueOn);
                }
            });
            // SAFETY: the target is kept alive by `cell_targets`.
            let checkbox = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    &NSString::new(),
                    Some(&selection_target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            labels.set_action(&checkbox, &mut tips.select, &file_name);
            checkbox.setToolTip(Some(&select_tip));
            checkbox.setFrame(cg_rect(Rect::new(cw - 30.0, 6.0, 26.0, 22.0)));
            targets.push(selection_target);

            // Thumbnail: a borderless image button (click = reopen / play).
            let path = item.path.clone();
            let weak = Rc::downgrade(self);
            let open = ActionTarget::new(mtm, move |_| {
                if let Some(s) = weak.upgrade() {
                    s.emit(HistoryAction::Reopen(path.clone()));
                }
            });
            let open_action = if item.is_editable() { &mut tips.reopen } else { &mut tips.play };
            let open_tip = open_action.text;
            let cached =
                self.cache.0.borrow_mut().get(key.as_ref()).cloned().or_else(|| previous.get(key.as_ref()).cloned());
            let (image, missing) = if let Some(image) = cached {
                displayed.insert(key, image.clone());
                (Some(image), None)
            } else {
                (crate::util::symbol(kind_symbol(item.kind), open_tip), Some(key))
            };
            let thumb = self.thumbnail(i, &open);
            thumb.setImage(image.as_deref());
            thumb.setAccessibilityHelp(Some(&keyboard_help));
            let snippet = NSTextField::labelWithString(&NSString::new(), mtm);
            snippet.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            snippet.setFrame(cg_rect(Rect::new(0.0, thumb_h - 19.0, cw, 19.0)));
            cell.addSubview(&snippet);
            let tile = Tile {
                snippet,
                thumb: thumb.clone(),
                check: checkbox.clone(),
                labels: ThumbnailLabels::new(lang, NSString::from_str(labels.plain(open_action, &file_name))),
            };
            tile.sync_selection(lang, selected, || NSString::from_str(labels.action(open_tip, &file_name, selected)));
            thumb.setBordered(false);
            thumb.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            thumb.setToolTip(Some(&NSString::from_str(&format!("{open_tip}\n{keyboard_help}"))));
            thumb.setContentTintColor(Some(&NSColor::tertiaryLabelColor()));
            tile.sync_snippet(visible.snippet(item));
            thumb.setWantsLayer(true);
            if let Some(l) = thumb.layer() {
                l.setCornerRadius(8.0);
                l.setMasksToBounds(true);
                l.setBorderWidth(1.0);
                l.setBorderColor(Some(&NSColor::separatorColor().CGColor()));
                l.setBackgroundColor(Some(&NSColor::quaternaryLabelColor().CGColor()));
            }
            cell.addSubview(&thumb);
            // Add after the thumbnail so the checkbox receives clicks in the
            // corner instead of the thumbnail's open action.
            cell.addSubview(&checkbox);
            targets.push(open);
            if let Some(key) = missing {
                if self.requested.borrow_mut().insert(key.clone()) {
                    wanted.push(ThumbRequest { key: key.to_string(), path: item.path.clone(), kind: item.kind });
                }
                self.thumb_buttons.borrow_mut().entry(key).or_default().push(thumb.clone());
            }

            // Kind badge (top-left of the thumbnail) for recordings and
            // documents.
            if item.kind != ItemKind::Screenshot || item.document.is_some() {
                let symbol = if item.kind == ItemKind::Recording { "video.fill" } else { "pencil.and.outline" };
                if let Some(img) = crate::util::symbol(symbol, "") {
                    let badge = NSImageView::imageViewWithImage(&img, mtm);
                    badge.setAccessibilityElement(false);
                    badge.setFrame(cg_rect(Rect::new(6.0, 6.0, 22.0, 18.0)));
                    badge.setContentTintColor(Some(&NSColor::whiteColor()));
                    badge.setWantsLayer(true);
                    if let Some(l) = badge.layer() {
                        l.setCornerRadius(4.0);
                        l.setBackgroundColor(Some(&NSColor::colorWithWhite_alpha(0.0, 0.55).CGColor()));
                    }
                    cell.addSubview(&badge);
                }
            }

            // Keep the star off the image and clear of the selection checkbox.
            let (symbol, tip) =
                if item.favorite { ("star.fill", &mut tips.remove_favorite) } else { ("star", &mut tips.add_favorite) };
            let weak = Rc::downgrade(self);
            let path = item.path.clone();
            let favorite = !item.favorite;
            let star_target = ActionTarget::new(mtm, move |_| {
                if let Some(s) = weak.upgrade() {
                    s.emit(HistoryAction::SetFavorite { path: path.clone(), favorite });
                }
            });
            let star = symbol_button(mtm, symbol, tip.text, &star_target);
            labels.set_action(&star, tip, &file_name);
            if item.favorite {
                star.setContentTintColor(Some(&NSColor::controlAccentColor()));
            }
            star.setFrame(cg_rect(Rect::new(cw - BUTTON, thumb_h + 3.0, BUTTON, BUTTON)));
            cell.addSubview(&star);
            targets.push(star_target);

            let name = NSTextField::labelWithString(&NSString::from_str(&file_name), mtm);
            name.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
            name.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
            name.setToolTip(Some(&NSString::from_str(&item.path.display().to_string())));
            name.setFrame(cg_rect(Rect::new(0.0, thumb_h + 6.0, cw - BUTTON - 4.0, 18.0)));
            cell.addSubview(&name);

            let date = NSDate::dateWithTimeIntervalSince1970(item.created_at as f64);
            let line = NSString::from_str(&metadata(item, self.dates.stringFromDate(&date).to_string()));
            let meta = NSTextField::labelWithString(&line, mtm);
            meta.setToolTip(Some(&line));
            meta.setFont(Some(&NSFont::systemFontOfSize_weight(typography::CAPTION, weight::REGULAR)));
            meta.setTextColor(Some(&NSColor::secondaryLabelColor()));
            meta.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            meta.setFrame(cg_rect(Rect::new(0.0, thumb_h + 25.0, cw, 16.0)));
            cell.addSubview(&meta);

            // Image and recording rows have at most six actions.
            let reopen_symbol = if item.is_editable() { "square.and.pencil" } else { "play.circle" };
            type Make = fn(PathBuf) -> HistoryAction;
            // None reuses the open action and its cached plain label, regardless of button order.
            let mut buttons: Vec<(&str, Option<&mut HistoryTip>, Make)> = vec![
                (reopen_symbol, None, HistoryAction::Reopen),
                ("doc.on.doc", Some(&mut tips.copy), HistoryAction::Copy),
                ("folder", Some(&mut tips.show), HistoryAction::Reveal),
                ("trash", Some(&mut tips.trash), HistoryAction::Delete),
            ];
            if item.kind == ItemKind::Recording {
                buttons.insert(3, ("scissors", Some(&mut tips.trim), HistoryAction::Trim));
            }
            if item.kind != ItemKind::Document {
                buttons.insert(2, ("link", Some(&mut tips.share), HistoryAction::Share));
            }
            if item.kind != ItemKind::Recording {
                buttons.insert(2, ("text.viewfinder", Some(&mut tips.copy_text), Self::copy_text_action));
            }
            // Six actions must fit even at the minimum cell width.
            let step = ((cw - BUTTON - 4.0) / (buttons.len() - 1) as f64).min(BUTTON + 10.0);
            let mut bx = 0.0;
            for (symbol, tip, make) in buttons {
                let path = item.path.clone();
                let weak = Rc::downgrade(self);
                let t = ActionTarget::new(mtm, move |_| {
                    if let Some(s) = weak.upgrade() {
                        s.emit(make(path.clone()));
                    }
                });
                let title = tip.as_ref().map_or(open_tip, |tip| tip.text);
                let b = symbol_button(mtm, symbol, title, &t);
                if let Some(tip) = tip {
                    labels.set_action(&b, tip, &file_name);
                } else {
                    b.setAccessibilityLabel(Some(&tile.labels.plain));
                }
                b.setFrame(cg_rect(Rect::new(bx, thumb_h + 44.0, BUTTON + 4.0, BUTTON)));
                cell.addSubview(&b);
                targets.push(t);
                bx += step;
            }
            tiles.push(tile);
            self.grid.addSubview(&cell);
        }

        if more {
            let weak = Rc::downgrade(self);
            let t = ActionTarget::new(mtm, move |_| {
                // The button disappears during rebuild. Ignore repeated clicks
                // and timers from a grid that has since been sorted or replaced.
                let weak = weak.clone();
                crate::util::schedule_timer(0.0, false, move || {
                    if let Some(s) = weak.upgrade() {
                        s.show_more(revision);
                    }
                    false
                });
            });
            // SAFETY: target kept alive in `cell_targets`.
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(tr(Msg::HistoryShowMore)),
                    Some(&t),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            b.setBezelStyle(NSBezelStyle::Push);
            b.sizeToFit();
            let bw = b.frame().size.width.max(120.0);
            let top = grid.content_height(shown, 0.0) - grid.margin + 8.0;
            b.setFrame(cg_rect(Rect::new((width - bw) / 2.0, top, bw, 32.0)));
            self.grid.addSubview(&b);
            targets.push(t);
        }
        *self.tiles.borrow_mut() = tiles;
        *self.displayed.borrow_mut() = displayed;
        *self.cell_targets.borrow_mut() = targets;
        drop(visible);
        if let Some(index) = focus {
            self.restore_focus(index);
        }
        if !wanted.is_empty() {
            self.emit(HistoryAction::NeedThumbnails(wanted));
        }
    }
}

impl HistoryWindow {
    /// Open the window (empty, "Loading…" until [`Self::set_items`]).
    pub fn show(mtm: MainThreadMarker, sink: EventSink) -> Self {
        Self::show_with_cache(mtm, sink, HistoryThumbnails::default())
    }

    /// Open using the same decoded-image cache as previous windows.
    pub fn show_with_cache(mtm: MainThreadMarker, sink: EventSink, cache: HistoryThumbnails) -> Self {
        // Top bar: type · time range · count … favorites only · text only · search.
        let filter_target_slot: Rc<RefCell<Weak<State>>> = Rc::new(RefCell::new(Weak::new()));
        let slot = filter_target_slot.clone();
        let filter_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            if let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() {
                let i = seg.selectedSegment().max(0) as usize;
                s.search.borrow_mut().set_filter(Filter::ALL[i.min(Filter::ALL.len() - 1)]);
                s.limit.set(PAGE);
                s.rebuild();
            }
        });
        let labels: Vec<Retained<NSString>> = Filter::ALL.iter().map(|f| NSString::from_str(tr(f.msg()))).collect();
        // SAFETY: the target is kept alive by the window state.
        let seg = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(&filter_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        seg.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistoryFilterLabel))));
        seg.setSelectedSegment(0);
        seg.sizeToFit();
        let seg_w = seg.frame().size.width;
        let slot = filter_target_slot.clone();
        let time_range_target = ActionTarget::new(mtm, move |_| {
            let Some(s) = slot.borrow().upgrade() else { return };
            s.time_menu_action();
        });
        let time_range = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(0.0, 0.0, 120.0, 30.0)),
            false,
        );
        State::configure_time_range(&time_range, HistoryTimeRange::All);
        // SAFETY: the controller is retained in _bar_targets for the window lifetime.
        unsafe {
            time_range.setTarget(Some(&time_range_target));
            time_range.setAction(Some(ActionTarget::action()));
        }
        time_range.sizeToFit();
        let slot = filter_target_slot.clone();
        let favorites_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            let Some(button) = sender.downcast_ref::<NSButton>() else { return };
            s.search.borrow_mut().set_favorites_only(button.state() == NSControlStateValueOn);
            s.limit.set(PAGE);
            s.rebuild();
        });
        // SAFETY: the target is retained in _bar_targets.
        let favorites_only = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryFavoritesOnly)),
                Some(&favorites_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        let favorites_w = localized_button_width(&favorites_only, Msg::HistoryFavoritesOnly);
        let text_checkbox = |title: Msg, set: fn(&mut HistorySearch, bool)| {
            let slot = filter_target_slot.clone();
            let target = ActionTarget::new(mtm, move |sender: &AnyObject| {
                let Some(s) = slot.borrow().upgrade() else { return };
                let Some(button) = sender.downcast_ref::<NSButton>() else { return };
                s.update_text_filter(set, button.state() == NSControlStateValueOn);
            });
            // SAFETY: both targets are retained in _bar_targets.
            let button = unsafe {
                NSButton::checkboxWithTitle_target_action(
                    &NSString::from_str(tr(title)),
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            let width = localized_button_width(&button, title);
            (button, target, width)
        };
        let (text_only, text_target, text_w) = text_checkbox(Msg::HistoryTextOnly, HistorySearch::set_text_only);
        let (no_text, no_text_target, no_text_w) = text_checkbox(Msg::HistoryNoText, HistorySearch::set_no_text);

        let slot = filter_target_slot.clone();
        let duplicates_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                s.emit(HistoryAction::FindDuplicates);
            }
        });
        // SAFETY: the window retains this target in _bar_targets.
        let duplicates = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryDuplicates)),
                Some(&duplicates_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        duplicates.setBezelStyle(NSBezelStyle::Push);
        duplicates.sizeToFit();
        duplicates.setEnabled(false);
        let duplicates_w = duplicates.frame().size.width.ceil();
        let help = NSString::from_str(tr(Msg::HistoryDuplicatesHelp));
        duplicates.setToolTip(Some(&help));
        duplicates.setAccessibilityHelp(Some(&help));

        // Measure translated controls before creating or restoring the window.
        // Reserve at least 60 points for the result count.
        let range_w = time_range.frame().size.width.max(120.0);
        let range_x = PAD + seg_w + 12.0;
        let count_x = range_x + range_w + 12.0;
        let controls_w = duplicates_w + 10.0 + favorites_w + 10.0 + text_w + 10.0 + no_text_w + 10.0 + PAD;
        let search_w = SEARCH_W.min((WIDTH - count_x - 70.0 - controls_w).max(160.0));
        let right_width = controls_w + search_w;
        let min_w = MIN_W.max(count_x + 60.0 + 10.0 + right_width);
        let visible = screen_under_mouse(mtm).map(|s| s.visibleFrame()).map(crate::util::rect);
        let (w, h) = match visible {
            Some(v) => (WIDTH.min(v.width() * 0.9), HEIGHT.min(v.height() * 0.9)),
            None => (WIDTH, HEIGHT),
        };
        let (w, h) = (w.max(min_w), h.max(MIN_H));
        let origin =
            visible.map_or(CGPoint::new(200.0, 200.0), |v| CGPoint::new(v.mid().x - w / 2.0, v.mid().y - h / 2.0));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        // Esc closes (after ending a search edit); ⌘W via the main menu.
        let window = crate::esc_window::create(mtm, CGRect::new(origin, CGSize::new(w, h)), style);
        // SAFETY: we own the window through `Retained`.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str(tr(Msg::CaptureHistory)));

        let content = keyboard::Content::new(mtm, CGRect::new(CGPoint::ZERO, CGSize::new(w, h)));
        let top_pin = NSAutoresizingMaskOptions::ViewMinYMargin;

        seg.setFrame(cg_rect(Rect::new(PAD, h - BAR + 13.0, seg_w, 26.0)));
        seg.setAutoresizingMask(top_pin);
        content.addSubview(&seg);

        time_range.setFrame(cg_rect(Rect::new(range_x, h - BAR + 11.0, range_w, 30.0)));
        time_range.setAutoresizingMask(top_pin);
        content.addSubview(&time_range);

        let duplicates_x = w - right_width;
        duplicates.setFrame(cg_rect(Rect::new(duplicates_x, h - BAR + 11.0, duplicates_w, 30.0)));
        duplicates.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&duplicates);

        let favorites_x = duplicates_x + duplicates_w + 10.0;
        favorites_only.setFrame(cg_rect(Rect::new(favorites_x, h - BAR + 13.0, favorites_w, 26.0)));
        favorites_only.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&favorites_only);

        let text_x = favorites_x + favorites_w + 10.0;
        text_only.setFrame(cg_rect(Rect::new(text_x, h - BAR + 13.0, text_w, 26.0)));
        text_only.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&text_only);

        let no_text_x = text_x + text_w + 10.0;
        no_text.setFrame(cg_rect(Rect::new(no_text_x, h - BAR + 13.0, no_text_w, 26.0)));
        no_text.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&no_text);

        let count = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        count.setFont(Some(&NSFont::systemFontOfSize_weight(typography::CAPTION, weight::MEDIUM)));
        count.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let count_w = duplicates_x - count_x - 10.0;
        count.setFrame(cg_rect(Rect::new(count_x, h - BAR + 17.0, count_w, 18.0)));
        count.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        content.addSubview(&count);

        let search = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            cg_rect(Rect::new(w - PAD - search_w, h - BAR + 13.0, search_w, 26.0)),
        );
        search.setPlaceholderString(Some(&NSString::from_str(tr(Msg::HistorySearchPlaceholder))));
        // Search all indexed fields as the user types.
        search.setAccessibilityLabel(Some(&NSString::from_str(tr(Msg::HistorySearchPlaceholder))));
        let search_help = NSString::from_str(tr(Msg::HistorySearchHelp));
        search.setAccessibilityHelp(Some(&search_help));
        search.setToolTip(Some(&search_help));
        search.setSendsSearchStringImmediately(true);
        search.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        let slot = filter_target_slot.clone();
        let search_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            if let Some(f) = sender.downcast_ref::<NSSearchField>() {
                s.update_query(&f.stringValue().to_string());
            }
        });
        // SAFETY: the target is kept alive by the window state.
        unsafe {
            search.setTarget(Some(&search_target));
            search.setAction(Some(ActionTarget::action()));
        }
        content.addSubview(&search);

        // The three-segment tag row leaves space for sorting without
        // widening the top toolbar or reducing the height of the grid.
        let add_status_row =
            |y: f64, title: Msg, labels: &[Retained<NSString>], target: &ActionTarget, trailing: f64| {
                let label = NSTextField::labelWithString(&NSString::from_str(tr(title)), mtm);
                label.setFrame(cg_rect(Rect::new(PAD, y + 9.0, 90.0, 18.0)));
                label.setAutoresizingMask(top_pin);
                content.addSubview(&label);
                // SAFETY: the window retains the action targets in _bar_targets.
                let control = unsafe {
                    NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                        &NSArray::from_retained_slice(labels),
                        NSSegmentSwitchTracking::SelectOne,
                        Some(target),
                        Some(ActionTarget::action()),
                        mtm,
                    )
                };
                let x = PAD + 100.0;
                control.setSegmentDistribution(NSSegmentDistribution::FillEqually);
                control.setFrame(cg_rect(Rect::new(x, y + 5.0, w - x - PAD - trailing, 26.0)));
                control.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewWidthSizable);
                content.addSubview(&control);
                (label, control)
            };
        let slot = filter_target_slot.clone();
        let status_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() else { return };
            if let Some(&status) = HistoryStatus::ALL.get(seg.selectedSegment() as usize) {
                s.update_status(status);
            }
        });
        let status_y = h - BAR - OVERVIEW_H - STATUS_H;
        let labels = HistoryStatus::ALL.map(|status| NSString::from_str(&trf(status.msg(), &[&0])));
        let preset_w = 174.0;
        let (status_label, status_filter) =
            add_status_row(status_y, Msg::HistoryStatusLabel, &labels, &status_target, preset_w + 12.0);
        let command_menu = |y: f64, trailing: f64, action: fn(&Rc<State>)| {
            let slot = filter_target_slot.clone();
            let target = ActionTarget::new(mtm, move |_| {
                if let Some(s) = slot.borrow().upgrade() {
                    action(&s);
                }
            });
            let menu = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                cg_rect(Rect::new(w - PAD - preset_w - trailing, y + 3.0, preset_w, 30.0)),
                false,
            );
            // SAFETY: the window retains both targets in _bar_targets.
            unsafe {
                menu.setTarget(Some(&target));
                menu.setAction(Some(ActionTarget::action()));
            }
            menu.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
            content.addSubview(&menu);
            (menu, target)
        };
        let (preset_menu, preset_target) = command_menu(status_y, 0.0, State::annotate_with_preset);

        let slot = filter_target_slot.clone();
        let tag_status_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() else { return };
            if let Some(&status) = HistoryTagStatus::ALL.get(seg.selectedSegment() as usize) {
                s.update_tag_status(status);
            }
        });
        let labels = HistoryTagStatus::ALL.map(|status| NSString::from_str(&trf(status.msg(), &[&0])));
        let tag_y = status_y - STATUS_H;
        let sort_w = 152.0;
        let label_w = 68.0;
        let sort_space = 12.0 + label_w + sort_w;
        let (album_menu, album_target) = command_menu(tag_y, sort_space, State::album_action);
        let (tag_status_label, tag_status_filter) = add_status_row(
            tag_y,
            Msg::HistoryTagStatusLabel,
            &labels,
            &tag_status_target,
            12.0 + preset_w + sort_space,
        );

        let slot = filter_target_slot.clone();
        let sort_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                s.update_sort();
            }
        });
        let sort_x = w - PAD - sort_w;
        let sort_label = NSTextField::labelWithString(&NSString::from_str(tr(Msg::HistorySortLabel)), mtm);
        sort_label.setFrame(cg_rect(Rect::new(sort_x - label_w, tag_y + 9.0, label_w, 18.0)));
        sort_label.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&sort_label);
        let sort_menu = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            cg_rect(Rect::new(sort_x, tag_y + 3.0, sort_w, 30.0)),
            false,
        );
        // SAFETY: the window retains this target in _bar_targets.
        unsafe {
            sort_menu.setTarget(Some(&sort_target));
            sort_menu.setAction(Some(ActionTarget::action()));
        }
        sort_menu.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewMinXMargin);
        content.addSubview(&sort_menu);

        let slot = filter_target_slot.clone();
        let ocr_length_target = ActionTarget::new(mtm, move |sender: &AnyObject| {
            let Some(s) = slot.borrow().upgrade() else { return };
            let Some(seg) = sender.downcast_ref::<NSSegmentedControl>() else { return };
            if let Some(&length) = HistoryOcrLength::ALL.get(seg.selectedSegment() as usize) {
                s.update_ocr_length(length);
            }
        });
        let labels = HistoryOcrLength::ALL.map(|length| NSString::from_str(&trf(length.msg(), &[&0])));
        let length_y = status_y - 2.0 * STATUS_H;
        let (ocr_length_label, ocr_length_filter) =
            add_status_row(length_y, Msg::HistoryOcrLengthLabel, &labels, &ocr_length_target, preset_w + 12.0);
        let (organize_menu, organize_target) = command_menu(length_y, 0.0, State::organize);

        // The tag filter stays reachable even if a search returns no rows.
        let saved_filters = saved_filters::SavedFilterControls::new(mtm, &filter_target_slot, &content, h - TOOLBAR);
        let tag_x = PAD + saved_filters::MENU_WIDTH + 10.0;
        let (tags, tag_min_w) = tags::TagControls::new(mtm, &filter_target_slot, &content, tag_x, w, h - TOOLBAR);

        // Both overview lines use the same snapshot and local clock.
        let overview_bar =
            NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, h - BAR - OVERVIEW_H, w, OVERVIEW_H)));
        overview_bar.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        overview_bar.setWantsLayer(true);
        if let Some(layer) = overview_bar.layer() {
            layer.setBackgroundColor(Some(&NSColor::controlAccentColor().colorWithAlphaComponent(0.04).CGColor()));
        }
        let list_button = |title, action: fn(&Rc<State>)| {
            let slot = filter_target_slot.clone();
            let target = ActionTarget::new(mtm, move |_| {
                if let Some(s) = slot.borrow().upgrade() {
                    action(&s);
                }
            });
            // SAFETY: the window retains each target in _bar_targets.
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(tr(title)),
                    Some(&target),
                    Some(ActionTarget::action()),
                    mtm,
                )
            };
            button.setBezelStyle(NSBezelStyle::Push);
            button.setEnabled(false);
            (button, target)
        };
        let (overview_copy, overview_copy_target) = list_button(Msg::HistoryOverviewCopy, State::copy_overview);
        let overview_copy_w = localized_button_width(&overview_copy, Msg::HistoryOverviewCopy).max(112.0);
        let (filtered_ocr_copy, filtered_ocr_target) =
            list_button(Msg::HistoryCopyFilteredOcr, State::copy_filtered_ocr);
        let filtered_ocr_w = localized_button_width(&filtered_ocr_copy, Msg::HistoryCopyFilteredOcr);
        let (visible_text_copy, visible_text_target) =
            list_button(Msg::HistoryCopyVisibleText, State::copy_visible_text);
        let visible_text_w = localized_button_width(&visible_text_copy, Msg::HistoryCopyVisibleText);
        // Keep these commands reachable when zero matches hide the selection bar.
        let (selected_paths_copy, selected_paths_target) =
            list_button(Msg::HistoryCopySelectedPaths, State::copy_selected_paths);
        let paths_w = localized_button_width(&selected_paths_copy, Msg::HistoryCopySelectedPaths);
        let (selected_markdown_export, markdown_export_target) =
            list_button(Msg::HistoryExportSelectedMarkdown, State::export_selected_markdown);
        let markdown_export_w = localized_button_width(&selected_markdown_export, Msg::HistoryExportSelectedMarkdown);
        let (selected_tsv_export, tsv_export_target) =
            list_button(Msg::HistoryExportSelectedTsv, State::export_selected_tsv);
        let tsv_export_w = localized_button_width(&selected_tsv_export, Msg::HistoryExportSelectedTsv);
        let (selected_csv_export, csv_export_target) =
            list_button(Msg::HistoryExportSelectedCsv, State::export_selected_csv);
        let csv_export_w = localized_button_width(&selected_csv_export, Msg::HistoryExportSelectedCsv);
        let (selected_json_export, json_export_target) =
            list_button(Msg::HistoryExportSelectedJson, State::export_selected_json);
        let json_export_w = localized_button_width(&selected_json_export, Msg::HistoryExportSelectedJson);
        // Measure counted actions in every language, including a multi-page count.
        let favorite_width = |button: &NSButton, titles: &[Msg]| {
            let mut width: f64 = 0.0;
            for lang in Language::ALL {
                for &msg in titles {
                    let sample = lumora_core::i18n::format_args_into(msg.text(lang), &[&999_999]);
                    button.setTitle(&NSString::from_str(&sample));
                    button.sizeToFit();
                    width = width.max(button.frame().size.width.ceil());
                }
            }
            button.setTitle(&NSString::from_str(&trf(titles[0], &[&0])));
            width
        };
        // Keep the explicit removal action reachable even with no matches.
        let (unfavorite_checked, unfavorite_target) =
            list_button(Msg::HistoryUnfavoriteChecked, State::unfavorite_checked);
        let unfavorite_w = favorite_width(&unfavorite_checked, &[Msg::HistoryUnfavoriteChecked]);
        let slot = filter_target_slot.clone();
        let reset_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                s.show_all_captures();
            }
        });
        // Both reset buttons share the same command. With hits it lives
        // beside the counts, and without hits it stays in the empty state.
        // SAFETY: the window retains reset_target in _bar_targets.
        let clear_filters = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryClearFilters)),
                Some(&reset_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        clear_filters.setBezelStyle(NSBezelStyle::Push);
        let clear_w = localized_button_width(&clear_filters, Msg::HistoryClearFilters);
        clear_filters.setHidden(true);
        let overview_row = |buttons: &[(&NSButton, f64)], y: f64| {
            let mut right = w - PAD;
            for &(button, width) in buttons.iter().rev() {
                button.setFrame(cg_rect(Rect::new(right - width, y, width, 30.0)));
                button.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
                overview_bar.addSubview(button);
                right -= width + 8.0;
            }
            right
        };
        let top_right = overview_row(
            &[
                (&clear_filters, clear_w),
                (&unfavorite_checked, unfavorite_w),
                (&visible_text_copy, visible_text_w),
                (&filtered_ocr_copy, filtered_ocr_w),
                (&overview_copy, overview_copy_w),
            ],
            38.0,
        );
        let bottom_right = overview_row(
            &[
                (&selected_paths_copy, paths_w),
                (&selected_markdown_export, markdown_export_w),
                (&selected_tsv_export, tsv_export_w),
                (&selected_csv_export, csv_export_w),
                (&selected_json_export, json_export_w),
            ],
            4.0,
        );
        // Leave room for both counts in every supported language.
        let label_right = top_right.min(bottom_right);
        let min_w = min_w.max(w - label_right + PAD + 240.0);
        let overview_label = |y: f64| {
            let label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
            label.setFont(Some(&NSFont::systemFontOfSize_weight(typography::CAPTION, weight::REGULAR)));
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            label.setFrame(cg_rect(Rect::new(PAD, y, label_right - PAD, 17.0)));
            label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
            overview_bar.addSubview(&label);
            label
        };
        // NSView coordinates start at the bottom. Match the Markdown column order.
        let overview_library = overview_label(44.0);
        let overview_filtered = overview_label(10.0);
        content.addSubview(&overview_bar);

        // Batch actions live below the filters and tag editor.
        let selection_label = NSTextField::labelWithString(&NSString::from_str(tr(Msg::HistoryOcrSelectHint)), mtm);
        selection_label.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::MEDIUM)));
        selection_label.setTextColor(Some(&NSColor::labelColor()));
        selection_label.sizeToFit();
        // A multi-page count can be wider than the translated empty hint.
        let hint_w = selection_label.frame().size.width.ceil().max(112.0);
        selection_label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);

        // Reserve the wider title for buttons that change with the selection.
        let toggle_width = |button: &NSButton, title, alternate| {
            let other = localized_button_width(button, alternate);
            other.max(localized_button_width(button, title))
        };

        let slot = filter_target_slot.clone();
        let select_all_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                let all = s.search.borrow().all_selected();
                s.select_all(!all);
            }
        });
        // SAFETY: the target is kept alive by the window state.
        let select_all = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistorySelectAll)),
                Some(&select_all_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        select_all.setBezelStyle(NSBezelStyle::Push);
        let select_w = toggle_width(&select_all, Msg::HistorySelectAll, Msg::HistoryDeselectAll);

        let slot = filter_target_slot.clone();
        let export_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                s.export_selection();
            }
        });
        // SAFETY: the target is retained by the window state.
        let export_selected = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryExport)),
                Some(&export_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        export_selected.setBezelStyle(NSBezelStyle::Push);
        let export_w = localized_button_width(&export_selected, Msg::HistoryExport).max(88.0);

        let (copy_list, copy_list_target) = list_button(Msg::HistoryCopyList, State::copy_favorite_list);
        let list_w = localized_button_width(&copy_list, Msg::HistoryCopyList);
        let (ocr_copy_selected, ocr_copy_target) = list_button(Msg::HistoryCopyOcr, State::copy_ocr_markdown);
        let ocr_copy_w = localized_button_width(&ocr_copy_selected, Msg::HistoryCopyOcr);
        let (selected_ocr_list_copy, selected_ocr_target) =
            list_button(Msg::HistoryCopySelectedOcr, State::copy_selected_ocr);
        let selected_ocr_w = localized_button_width(&selected_ocr_list_copy, Msg::HistoryCopySelectedOcr);
        let (selected_json_copy, selected_json_target) =
            list_button(Msg::HistoryCopySelectedJson, State::copy_selected_json);
        let selected_json_w = localized_button_width(&selected_json_copy, Msg::HistoryCopySelectedJson);
        let (selected_tsv_copy, selected_tsv_target) =
            list_button(Msg::HistoryCopySelectedTsv, State::copy_selected_tsv);
        let selected_tsv_w = localized_button_width(&selected_tsv_copy, Msg::HistoryCopySelectedTsv);
        let (selected_csv_copy, selected_csv_target) =
            list_button(Msg::HistoryCopySelectedCsv, State::copy_selected_csv);
        let selected_csv_w = localized_button_width(&selected_csv_copy, Msg::HistoryCopySelectedCsv);
        let (ocr_export_selected, ocr_export_target) = list_button(Msg::HistoryExportOcr, State::export_ocr_selection);
        let ocr_export_w = localized_button_width(&ocr_export_selected, Msg::HistoryExportOcr).max(132.0);

        let (favorite_selected, favorite_target) = list_button(Msg::HistoryFavoriteSelected, State::set_favorites);
        let favorite_w =
            favorite_width(&favorite_selected, &[Msg::HistoryFavoriteSelected, Msg::HistoryUnfavoriteSelected]);

        let slot = filter_target_slot.clone();
        let trash_selected_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                let paths = s.selected_paths();
                if !paths.is_empty() {
                    s.emit(HistoryAction::DeleteMany(paths));
                }
            }
        });
        // SAFETY: the target is kept alive by the window state.
        let trash_selected = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryTrashSelected)),
                Some(&trash_selected_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        trash_selected.setBezelStyle(NSBezelStyle::Push);
        let trash_w = localized_button_width(&trash_selected, Msg::HistoryTrashSelected).max(142.0);
        let actions = [
            (&select_all, select_w),
            (&favorite_selected, favorite_w),
            (&copy_list, list_w),
            (&ocr_copy_selected, ocr_copy_w),
            (&selected_ocr_list_copy, selected_ocr_w),
        ];
        // Keep JSON, TSV and CSV together on the second row when space is tight.
        let trailing_actions = [
            (&selected_json_copy, selected_json_w),
            (&selected_tsv_copy, selected_tsv_w),
            (&selected_csv_copy, selected_csv_w),
            (&ocr_export_selected, ocr_export_w),
            (&export_selected, export_w),
            (&trash_selected, trash_w),
        ];
        let actions_w: f64 = actions.iter().map(|(_, width)| width + 8.0).sum();
        let trailing_w: f64 = trailing_actions.iter().map(|(_, width)| width + 8.0).sum();
        let single_w = 2.0 * PAD + hint_w + actions_w + trailing_w;
        let wrap = visible.is_some_and(|screen| single_w > screen.width() * 0.9);
        let copy_y = if wrap { SELECT_BAR } else { 0.0 };
        let bar_h = SELECT_BAR + copy_y;
        let first_w = actions_w + if wrap { 0.0 } else { trailing_w };
        let min_w = min_w.max(tag_min_w).max(2.0 * PAD + (hint_w + first_w).max(trailing_w));
        let bar_w = w.max(min_w);
        window.setContentMinSize(CGSize::new(min_w, MIN_H));
        window.setFrameAutosaveName(&NSString::from_str("LumoraHistoryWindow"));
        let selection_bar =
            NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, h - TOOLBAR - bar_h, bar_w, bar_h)));
        selection_bar.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        selection_bar.setWantsLayer(true);
        if let Some(l) = selection_bar.layer() {
            l.setBackgroundColor(Some(&NSColor::controlAccentColor().colorWithAlphaComponent(0.08).CGColor()));
        }
        let label_w = bar_w - 2.0 * PAD - first_w;
        selection_label.setFrame(cg_rect(Rect::new(PAD, copy_y + 11.0, label_w, 18.0)));
        selection_bar.addSubview(&selection_label);
        for (buttons, mut x, y) in
            [(actions.as_slice(), PAD + label_w, copy_y), (trailing_actions.as_slice(), bar_w - PAD - trailing_w, 0.0)]
        {
            for &(button, width) in buttons {
                x += 8.0;
                button.setFrame(cg_rect(Rect::new(x, y + 5.0, width, 30.0)));
                button.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
                selection_bar.addSubview(button);
                x += width;
            }
        }
        export_selected.setEnabled(false);
        trash_selected.setEnabled(false);
        selection_bar.setHidden(true);
        content.addSubview(&selection_bar);

        // Retention banner under the bar (hidden unless something is old).
        let banner =
            NSView::initWithFrame(NSView::alloc(mtm), cg_rect(Rect::new(0.0, h - TOOLBAR - BANNER, w, BANNER)));
        banner.setAutoresizingMask(top_pin | NSAutoresizingMaskOptions::ViewWidthSizable);
        banner.setWantsLayer(true);
        if let Some(l) = banner.layer() {
            l.setBackgroundColor(Some(&NSColor::systemYellowColor().colorWithAlphaComponent(0.14).CGColor()));
        }
        let slot = filter_target_slot.clone();
        let trash_target = ActionTarget::new(mtm, move |_| {
            if let Some(s) = slot.borrow().upgrade() {
                s.emit(HistoryAction::TrashExpired);
            }
        });
        // SAFETY: the target is kept alive by the window state.
        let trash = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryRetentionButton)),
                Some(&trash_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        trash.setBezelStyle(NSBezelStyle::Push);
        trash.sizeToFit();
        let tw = trash.frame().size.width;
        trash.setFrame(cg_rect(Rect::new(w - PAD - tw, 5.0, tw, 30.0)));
        trash.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        banner.addSubview(&trash);
        let banner_label = NSTextField::labelWithString(&NSString::from_str(""), mtm);
        banner_label.setFont(Some(&NSFont::systemFontOfSize_weight(typography::BODY, weight::REGULAR)));
        banner_label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        banner_label.setFrame(cg_rect(Rect::new(PAD, 11.0, (w - 3.0 * PAD - tw).max(80.0), 18.0)));
        banner_label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        banner.addSubview(&banner_label);
        banner.setHidden(true);
        content.addSubview(&banner);

        // The grid.
        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), cg_rect(Rect::new(0.0, 0.0, w, h - TOOLBAR)));
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setBorderType(NSBorderType::NoBorder);
        scroll.setDrawsBackground(false);
        scroll.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let grid = FlippedView::new(mtm, CGRect::new(CGPoint::ZERO, CGSize::new(w, h - TOOLBAR)));
        grid.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        scroll.setDocumentView(Some(&grid));
        content.addSubview(&scroll);

        // Empty state, centred over the grid.
        let centred = |text: &str, size: f64, wt: f64, y: f64| {
            let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
            l.setFont(Some(&NSFont::systemFontOfSize_weight(size, wt)));
            l.setAlignment(NSTextAlignment::Center);
            l.setTextColor(Some(&NSColor::secondaryLabelColor()));
            l.setFrame(cg_rect(Rect::new(PAD, y, w - 2.0 * PAD, size + 8.0)));
            l.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewMinYMargin
                    | NSAutoresizingMaskOptions::ViewMaxYMargin,
            );
            content.addSubview(&l);
            l
        };
        let mid = (h - TOOLBAR) / 2.0;
        let empty_title = centred(tr(Msg::HistoryLoading), typography::BODY + 5.0, weight::SEMIBOLD, mid + 4.0);
        let empty_detail = centred("", typography::BODY, weight::REGULAR, mid - 22.0);
        empty_detail.setHidden(true);
        // SAFETY: the window retains the action target in _bar_targets.
        let empty_reset = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(tr(Msg::HistoryShowAllCaptures)),
                Some(&reset_target),
                Some(ActionTarget::action()),
                mtm,
            )
        };
        empty_reset.setBezelStyle(NSBezelStyle::Push);
        empty_reset.sizeToFit();
        empty_reset.setHidden(true);
        content.addSubview(&empty_reset);

        let dates = NSDateFormatter::new();
        dates.setDateStyle(NSDateFormatterStyle::MediumStyle);
        dates.setTimeStyle(NSDateFormatterStyle::ShortStyle);

        let delegate = WindowDelegate::new(mtm);
        let state = Rc::new(State {
            mtm,
            sink,
            window: window.clone(),
            scroll: scroll.clone(),
            grid,
            count,
            type_filter: seg,
            time_range,
            sort_label,
            sort_menu,
            preset_menu,
            organize_menu,
            album_menu,
            album_path: RefCell::default(),
            album_unavailable: Cell::new(false),
            album_preview: RefCell::default(),
            status_label,
            status_filter,
            tag_status_label,
            tag_status_filter,
            ocr_length_label,
            ocr_length_filter,
            favorites_only,
            text_only,
            no_text,
            duplicates,
            selection_bar,
            selection_label,
            overview_bar,
            overview_library,
            overview_filtered,
            overview_copy,
            filtered_ocr_copy,
            visible_text_copy,
            clear_filters,
            select_all,
            favorite_selected,
            unfavorite_checked,
            copy_list,
            ocr_copy_selected,
            selected_ocr_list_copy,
            selected_json_copy,
            selected_tsv_copy,
            selected_csv_copy,
            selected_paths_copy,
            selected_markdown_export,
            selected_tsv_export,
            selected_csv_export,
            selected_json_export,
            ocr_export_selected,
            ocr_export_busy: Cell::new(false),
            export_selected,
            trash_selected,
            empty_title,
            empty_detail,
            empty_reset,
            banner,
            banner_label,
            search: RefCell::new(HistorySearch::default()),
            search_field: search,
            tags,
            saved_filters,
            tiles: RefCell::new(Vec::new()),
            limit: Cell::new(PAGE),
            grid_revision: Cell::new(0),
            loading: Cell::new(true),
            expired: Cell::new((0, 0)),
            grid_content: Cell::new(CGSize::new(0.0, 0.0)),
            cache,
            displayed: RefCell::new(HashMap::new()),
            requested: RefCell::new(HashSet::new()),
            thumb_buttons: RefCell::new(HashMap::new()),
            cell_targets: RefCell::new(Vec::new()),
            _bar_targets: RefCell::new(vec![
                filter_target,
                time_range_target,
                sort_target,
                preset_target,
                organize_target,
                album_target,
                status_target,
                tag_status_target,
                ocr_length_target,
                favorites_target,
                text_target,
                no_text_target,
                duplicates_target,
                search_target,
                overview_copy_target,
                filtered_ocr_target,
                visible_text_target,
                selected_paths_target,
                markdown_export_target,
                tsv_export_target,
                csv_export_target,
                json_export_target,
                unfavorite_target,
                select_all_target,
                favorite_target,
                copy_list_target,
                ocr_copy_target,
                selected_ocr_target,
                selected_json_target,
                selected_tsv_target,
                selected_csv_target,
                ocr_export_target,
                export_target,
                trash_selected_target,
                trash_target,
                reset_target,
            ]),
            _delegate: RefCell::new(None),
            dates,
        });
        state.sync_filter_checkboxes();
        state.configure_sort();
        state.configure_presets();
        state.configure_organize();
        state.configure_albums(&state.search.borrow());
        *content.ivars().borrow_mut() = Rc::downgrade(&state);
        *filter_target_slot.borrow_mut() = Rc::downgrade(&state);
        *delegate.ivars().state.borrow_mut() = Rc::downgrade(&state);
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        *state._delegate.borrow_mut() = Some(delegate);
        window.setContentView(Some(&content));
        let size = content.frame().size;
        if size.width < min_w {
            window.setContentSize(CGSize::new(min_w, size.height));
        }
        state.update_banner();
        state.rebuild();
        state.watch_clock();

        NSApplication::sharedApplication(mtm).activate();
        window.makeKeyAndOrderFront(None);
        // Leave the field editor inactive. The initial snapshot can then
        // focus its first thumbnail unless the user has started searching.
        window.makeFirstResponder(None);
        HistoryWindow { state }
    }

    /// Refresh the overview and Markdown actions immediately, even if a
    /// background scan started before the language changed.
    pub fn relabel(&self) {
        self.state.saved_filters.relabel();
        self.state.configure_albums(&self.state.search.borrow());
        self.state.tags.relabel(&self.state.search.borrow());
        self.state.sync_filter_checkboxes();
        self.state.configure_sort();
        self.state.configure_presets();
        self.state.configure_organize();
        State::configure_time_range(&self.state.time_range, self.state.search.borrow().time_range());
        self.state.empty_reset.setTitle(&NSString::from_str(tr(Msg::HistoryShowAllCaptures)));
        self.state.empty_reset.sizeToFit();
        // Tile copy actions also have localized tooltips and accessibility labels.
        self.state.rebuild();
    }

    pub fn focus(&self) {
        self.state.refresh_overview();
        NSApplication::sharedApplication(self.state.mtm).activate();
        self.state.window.makeKeyAndOrderFront(None);
    }

    /// Disable reentry while scanning or applying a confirmed review.
    pub fn set_duplicate_busy(&self, busy: bool) {
        self.state.duplicates.setEnabled(!busy && !self.state.loading.get());
    }

    /// The selection can change while a file save is pending.
    pub fn set_ocr_export_busy(&self, busy: bool) {
        self.state.ocr_export_busy.set(busy);
        let selected = self.state.search.borrow().ocr_selection().is_some();
        self.state.update_export_controls(selected);
    }

    /// Show `items` (newest first). `expired` counts eligible captures older
    /// than `days` after applying protections (0 hides the banner).
    pub fn set_items(&self, items: Vec<HistoryItem>, expired: usize, days: u64) {
        self.set_snapshot(Rc::new(items), expired, days);
    }

    pub fn can_patch_ocr(&self, snapshot: &Rc<Vec<HistoryItem>>) -> bool {
        self.state.search.borrow().can_patch_ocr(snapshot)
    }

    /// Update shared text without calling AppKit while the app state is
    /// borrowed. The subsequent set_snapshot still refreshes the banner.
    pub fn try_patch_ocr(&self, snapshot: &mut Rc<Vec<HistoryItem>>, patch: OcrPatch) -> bool {
        self.state.search.borrow_mut().try_patch_ocr(snapshot, patch)
    }

    /// Share the main thread's snapshot, including its OCR strings.
    pub fn set_snapshot(&self, items: Rc<Vec<HistoryItem>>, expired: usize, days: u64) {
        self.set_snapshot_with_tag_change(items, expired, days, None);
    }

    /// Apply filter and draft changes only after the index write commits.
    pub fn set_snapshot_with_tag_change(
        &self,
        items: Rc<Vec<HistoryItem>>,
        expired: usize,
        days: u64,
        change: Option<&TagChange>,
    ) {
        let s = &self.state;
        let initial = s.loading.replace(false);
        if initial {
            s.duplicates.setEnabled(true);
        }
        let previous = s.item_at(s.focused_index());
        let (now, local_day) = local_clock();
        let (overview, changed) = s.search.borrow_mut().publish_snapshot(items, s.limit.get(), now, local_day, change);
        if let Some(edit) = change {
            s.tags.follow_change(edit);
        }
        s.show_overview(overview);
        // Tags can change outside the visible page even when it is reusable.
        s.tags.sync(&s.search.borrow());
        s.configure_albums(&s.search.borrow());
        if let Some(refresh) = s.album_preview.borrow().as_ref() {
            refresh();
        }
        s.expired.set((expired, days));
        s.update_banner();
        if changed {
            let focus = if let Some((index, path)) = previous {
                Some(s.restored_index(index, &path))
            } else if initial
                && !s.search.borrow().is_empty()
                && s.window.firstResponder().is_some_and(|r| r.downcast_ref::<NSWindow>().is_some())
            {
                // Don't steal focus from someone already typing during the initial scan.
                Some(0)
            } else {
                None
            };
            s.rebuild_grid(focus);
        } else {
            s.update_selection_controls(&s.search.borrow());
            if s.search.borrow().has_query() {
                s.sync_snippets(&s.search.borrow());
            }
            s.relayout_if_needed();
        }
    }

    /// A thumbnail arrived: show it on every cell using `key`.
    pub fn set_thumbnail(&self, key: &str, image: &CFRetained<CGImage>) {
        let s = &self.state;
        let (pw, ph) = lumora_capture::image::pixel_size(image);
        let ns = NSImage::initWithCGImage_size(NSImage::alloc(), image, CGSize::new(pw as f64, ph as f64));
        s.requested.borrow_mut().remove(key);
        if let Some((display_key, buttons)) = s.thumb_buttons.borrow_mut().remove_entry(key) {
            s.displayed.borrow_mut().insert(display_key, ns.clone());
            for b in buttons {
                b.setImage(Some(&ns));
            }
        }
        s.cache.0.borrow_mut().insert_borrowed(key, ns);
    }

    /// A thumbnail couldn't be made: keep the placeholder, don't ask again.
    pub fn thumbnail_failed(&self, key: &str) {
        self.state.thumb_buttons.borrow_mut().remove(key);
    }
}

impl Drop for HistoryWindow {
    fn drop(&mut self) {
        self.state.window.setDelegate(None);
        self.state.window.orderOut(None);
    }
}
