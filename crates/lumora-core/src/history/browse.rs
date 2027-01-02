//! Main-thread history state. The window and the app share one snapshot.
//! Search results store positions, never copies of OCR text.
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::i18n::Msg;

use super::albums::{AlbumDraft, AlbumError, AlbumView, SmartAlbums};
use super::query::{matches_group, Query, SearchSnippet};
use super::{Filter, HistoryDate, HistoryFilters, HistoryItem, HistoryMonth, ItemKind, OcrPatch};

/// A committed library edit. A deletion has no replacement name.
pub struct TagChange {
    pub from: String,
    pub to: Option<String>,
}

/// Window-local display order. The shared snapshot stays in index order
/// for retention, background OCR and other consumers of snapshot positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistorySort {
    #[default]
    NewestFirst,
    OldestFirst,
    FileName,
}

impl HistorySort {
    pub const ALL: [Self; 3] = [Self::NewestFirst, Self::OldestFirst, Self::FileName];

    pub fn msg(self) -> Msg {
        match self {
            Self::NewestFirst => Msg::HistorySortNewest,
            Self::OldestFirst => Msg::HistorySortOldest,
            Self::FileName => Msg::HistorySortFileName,
        }
    }

    // Snapshot position breaks ties independently of the previous display
    // order. Only the displayed basename participates in the name comparison.
    fn name_key(items: &[HistoryItem], i: usize) -> (String, usize) {
        (items[i].file_name_lossy().to_lowercase(), i)
    }

    fn order(self, hits: &mut [usize], items: &[HistoryItem]) {
        match self {
            Self::NewestFirst => hits.sort_unstable(),
            Self::OldestFirst => hits.sort_unstable_by_key(|&i| (items[i].created_at, i)),
            Self::FileName => hits.sort_by_cached_key(|&i| Self::name_key(items, i)),
        }
    }

    // OCR changes membership, never the sort key. Insert/remove in the
    // active order so focus can be mapped back through the batch's edits.
    fn locate(self, hits: &[usize], items: &[HistoryItem], position: usize) -> Result<usize, usize> {
        match self {
            Self::NewestFirst => hits.binary_search(&position),
            Self::OldestFirst => {
                hits.binary_search_by_key(&(items[position].created_at, position), |&i| (items[i].created_at, i))
            }
            Self::FileName => {
                hits.binary_search_by_key(&Self::name_key(items, position), |&i| Self::name_key(items, i))
            }
        }
    }
}

/// A single additional restriction. Unlike Text only, With OCR keeps
/// filename matches in the search results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryStatus {
    #[default]
    All,
    Favorites,
    WithOcr,
    WithoutOcr,
}

impl HistoryStatus {
    pub const ALL: [Self; 4] = [Self::All, Self::Favorites, Self::WithOcr, Self::WithoutOcr];

    pub fn msg(self) -> Msg {
        match self {
            Self::All => Msg::HistoryStatusAll,
            Self::Favorites => Msg::HistoryListFavorites,
            Self::WithOcr => Msg::HistoryStatusWithOcr,
            Self::WithoutOcr => Msg::HistoryStatusWithoutOcr,
        }
    }

    pub(super) fn is_all(&self) -> bool {
        *self == Self::All
    }

    fn accepts(self, item: &HistoryItem) -> bool {
        match self {
            Self::All => true,
            Self::Favorites => item.favorite,
            Self::WithOcr => indexed_text(item).is_some(),
            Self::WithoutOcr => item.kind != ItemKind::Recording && indexed_text(item).is_none(),
        }
    }
}

/// Tag presence is independent of both a named tag and the Untagged checkbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryTagStatus {
    #[default]
    All,
    Tagged,
    Untagged,
}

impl HistoryTagStatus {
    pub const ALL: [Self; 3] = [Self::All, Self::Tagged, Self::Untagged];

    pub fn msg(self) -> Msg {
        match self {
            Self::All => Msg::HistoryStatusAll,
            Self::Tagged => Msg::HistoryTagStatusTagged,
            Self::Untagged => Msg::HistoryTagStatusUntagged,
        }
    }

    pub(super) fn is_all(&self) -> bool {
        *self == Self::All
    }

    pub(super) fn accepts(self, item: &HistoryItem) -> bool {
        match self {
            Self::All => true,
            Self::Tagged => !item.tags.is_empty(),
            Self::Untagged => item.tags.is_empty(),
        }
    }
}

/// Length of indexed OCR text after trimming whitespace. Recordings have no OCR text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryOcrLength {
    #[default]
    All,
    NoText,
    Short,
    Long,
}

impl HistoryOcrLength {
    pub const ALL: [Self; 4] = [Self::All, Self::NoText, Self::Short, Self::Long];
    pub const SHORT_MAX_CHARS: usize = 100;

    pub fn msg(self) -> Msg {
        match self {
            Self::All => Msg::HistoryStatusAll,
            Self::NoText => Msg::HistoryOcrLengthNoText,
            Self::Short => Msg::HistoryOcrLengthShort,
            Self::Long => Msg::HistoryOcrLengthLong,
        }
    }

    pub(super) fn is_all(&self) -> bool {
        *self == Self::All
    }

    fn classify(item: &HistoryItem) -> Self {
        let Some(text) = indexed_text(item) else { return Self::NoText };
        // Count Unicode scalar values, stopping as soon as the text is long.
        if text.trim().chars().nth(Self::SHORT_MAX_CHARS).is_some() {
            Self::Long
        } else {
            Self::Short
        }
    }

    fn includes(self, length: Self) -> bool {
        self.is_all() || self == length
    }
}

/// Each row counts all pages with just that row's restriction removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryFilterCounts {
    pub status: [(HistoryStatus, usize); 4],
    pub tag_status: [(HistoryTagStatus, usize); 3],
    pub ocr_length: [(HistoryOcrLength, usize); 4],
}

/// Capture History ranges count local calendar dates, including today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryTimeRange {
    #[default]
    All,
    Today,
    ThisWeek,
    ThisMonth,
    Last7Days,
    Last30Days,
    Day(HistoryDate),
}

/// A date from the same local calendar as the capture cards. Midnight alone
/// cannot identify a date (UTC+14 and UTC-10 can have identical midnights).
#[derive(Clone, Copy, Debug)]
pub struct HistoryDay {
    /// First representable Unix second of this local day.
    pub start: u64,
    /// Sunday = 1 through Saturday = 7, as in NSCalendar.
    pub weekday: u8,
    /// One-based day in the current month.
    pub day_of_month: u8,
}

impl HistoryDay {
    fn days_since_monday(self) -> u8 {
        (self.weekday + 5) % 7
    }

    #[cfg(test)]
    pub(super) fn fixed_offset(t: u64, offset: i32) -> Self {
        let local = t.saturating_add_signed(offset.into());
        Self {
            start: t.saturating_sub(local % 86_400),
            weekday: ((local / 86_400 + 4) % 7 + 1) as u8,
            day_of_month: crate::format::civil_from_days((local / 86_400) as i64).2 as u8,
        }
    }
}

/// Counts for one history scope. OCR means non-blank indexed OCR text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryStats {
    pub total: usize,
    pub favorites: usize,
    pub ocr_text: usize,
    pub tag_kinds: usize,
    pub last_7_days: usize,
}

impl HistoryStats {
    fn from_items<'a>(items: impl IntoIterator<Item = &'a HistoryItem>, recent_start: u64, now: u64) -> Self {
        let mut stats = Self::default();
        let mut tags = HashSet::new();
        for item in items {
            stats.total += 1;
            stats.favorites += usize::from(item.favorite);
            stats.ocr_text += usize::from(indexed_text(item).is_some());
            stats.last_7_days += usize::from(item.created_at >= recent_start && item.created_at <= now);
            tags.extend(item.tags.iter().map(String::as_str));
        }
        stats.tag_kinds = tags.len();
        stats
    }
}

/// The library-wide counts and the same counts after the active filters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryOverview {
    pub library: HistoryStats,
    pub filtered: HistoryStats,
}

impl HistoryOverview {
    pub fn can_copy(self) -> bool {
        self.library.total > 0 && self.filtered.total > 0
    }
}

impl HistoryTimeRange {
    pub const ALL: [Self; 6] =
        [Self::All, Self::Today, Self::ThisWeek, Self::ThisMonth, Self::Last7Days, Self::Last30Days];

    pub fn msg(self) -> Msg {
        match self {
            Self::All => Msg::HistoryTimeRangeAll,
            Self::Today => Msg::HistoryTimeRangeToday,
            Self::ThisWeek => Msg::HistoryTimeRangeThisWeek,
            Self::ThisMonth => Msg::HistoryTimeRangeThisMonth,
            Self::Last7Days => Msg::HistoryTimeRange7Days,
            Self::Last30Days => Msg::HistoryTimeRange30Days,
            Self::Day(_) => Msg::HistoryCalendar,
        }
    }

    /// Inclusive Unix seconds. Ask the local calendar about the second
    /// before each day starts, since a day need not contain 24 hours.
    pub fn bounds(self, now: u64, local_day: impl Fn(u64) -> HistoryDay) -> Option<(u64, u64)> {
        match self {
            Self::All => return None,
            // A skipped date in a restored preset must never turn into All time.
            Self::Day(date) => return Some(date.bounds(&local_day).unwrap_or((1, 0))),
            _ => {}
        }
        let mut day = local_day(now);
        let previous_days = match self {
            Self::All | Self::Day(_) | Self::Today => 0,
            Self::ThisWeek => day.days_since_monday(),
            Self::ThisMonth => day.day_of_month.saturating_sub(1),
            Self::Last7Days => 6,
            Self::Last30Days => 29,
        };
        for _ in 0..previous_days {
            if day.start == 0 {
                break;
            }
            let previous = local_day(day.start - 1);
            // A time-zone change can skip an entire civil date. Never
            // compensate by including a day from the prior week or month.
            if (self == Self::ThisWeek && previous.days_since_monday() >= day.days_since_monday())
                || (self == Self::ThisMonth && previous.day_of_month >= day.day_of_month)
            {
                break;
            }
            day = previous;
        }
        Some((day.start, now))
    }
}

// The index invalidates OCR on file identity changes. Never stat files while
// filtering the shared snapshot on the main thread.
pub(super) fn indexed_text(item: &HistoryItem) -> Option<&str> {
    if item.kind == ItemKind::Recording {
        return None;
    }
    item.ocr_text.as_deref().filter(|text| !text.trim().is_empty())
}

fn matches_result(
    item: &HistoryItem,
    filters: &HistoryFilters,
    time_bounds: Option<(u64, u64)>,
    terms: &Query,
) -> bool {
    filters.tag_status.accepts(item)
        && filters.status.accepts(item)
        && (filters.ocr_length.is_all() || filters.ocr_length == HistoryOcrLength::classify(item))
        && matches_candidate(item, filters, time_bounds, terms)
}

// Everything except the quick filter rows. Counts and results use the same
// search scope, including any explicit Favorites only or text checkboxes.
fn matches_candidate(
    item: &HistoryItem,
    filters: &HistoryFilters,
    time_bounds: Option<(u64, u64)>,
    terms: &Query,
) -> bool {
    let in_time = time_bounds.map_or(true, |(start, end)| item.created_at >= start && item.created_at <= end);
    in_time
        && (!filters.favorites_only || item.favorite)
        && filters.filter.accepts(item)
        && (!filters.no_text || HistoryStatus::WithoutOcr.accepts(item))
        && (!filters.untagged_only || item.tags.is_empty())
        && filters.tag_filter.as_deref().map_or(true, |name| item.tags.contains(name))
        && terms.matches(item, filters.text_only)
}

type ThumbnailSlot = Option<(usize, Rc<str>)>;

// Slots refer to the result order at each step of the batch. Keep the
// snapshot position of a removed tile so its old focus can still be resolved.
enum OcrChange {
    Insert(usize),
    Remove { slot: usize, position: usize },
}

#[derive(Default)]
pub struct HistorySearch {
    items: Rc<Vec<HistoryItem>>,
    albums: AlbumView,
    filters: HistoryFilters,
    time_bounds: Option<(u64, u64)>,
    terms: Query,
    archive: bool,
    sort: HistorySort,
    hits: Vec<usize>,
    ocr_changes: Vec<OcrChange>,
    // A primary path identifies one capture in HistoryIndex. Only hits can
    // enter this set, including hits beyond the last materialised page.
    selected: HashSet<PathBuf>,
    // Each shared key is tagged with its item index in this snapshot.
    // The slot count is bounded by the largest displayed prefix across searches.
    thumbnail_keys: RefCell<Vec<ThumbnailSlot>>,
}

impl HistorySearch {
    pub fn new(items: Rc<Vec<HistoryItem>>, filter: Filter, query: &str) -> Self {
        let filters = HistoryFilters { filter, query: query.to_owned(), ..HistoryFilters::default() };
        let mut search = Self { items, filters, terms: Query::parse(query), ..Self::default() };
        search.rescan();
        search
    }

    pub fn sort(&self) -> HistorySort {
        self.sort
    }

    pub fn albums(&self) -> &SmartAlbums {
        &self.albums.book
    }

    pub fn active_album(&self) -> Option<usize> {
        self.albums.active
    }

    pub fn album_counts(&self) -> &[usize] {
        &self.albums.counts
    }

    pub fn preview_album(&self, draft: AlbumDraft) -> Result<usize, AlbumError> {
        AlbumView::preview(draft, &self.items, self.archive)
    }

    /// Publish only a successfully loaded or saved book. Never reuse an
    /// old numeric selection after a deletion or external reorder.
    pub fn set_albums(&mut self, book: SmartAlbums, active: Option<usize>) {
        self.albums.book = book;
        self.albums.recount(&self.items, self.archive);
        self.open_album(active.filter(|&i| i < self.albums.counts.len()));
    }

    pub fn open_album(&mut self, index: Option<usize>) {
        if index.is_some_and(|i| i >= self.albums.counts.len()) {
            return;
        }
        self.albums.active = index;
        self.filters = HistoryFilters::default();
        self.time_bounds = None;
        self.terms = Query::default();
        self.selected.clear();
        self.rescan();
    }

    /// Reorder all pages without changing filters or checked paths.
    pub fn set_sort(&mut self, sort: HistorySort) -> bool {
        if self.sort == sort {
            return false;
        }
        self.sort = sort;
        self.ocr_changes.clear();
        sort.order(&mut self.hits, &self.items);
        true
    }

    fn rescan(&mut self) {
        self.ocr_changes.clear();
        self.hits.clear();
        if self.active_album().is_none()
            && self.filters.filter == Filter::All
            && !self.filters.has_status_filter()
            && !self.filters.favorites_only
            && !self.filters.no_text
            && !self.filters.untagged_only
            && self.filters.tag_filter.is_none()
            && self.filters.time_range == HistoryTimeRange::All
            && !self.has_query()
        {
            self.hits.extend(
                self.items.iter().enumerate().filter_map(|(i, row)| (row.archived == self.archive).then_some(i)),
            );
        } else {
            self.hits.extend(self.items.iter().enumerate().filter_map(|(i, item)| {
                (item.archived == self.archive
                    && self.albums.accepts(item)
                    && matches_result(item, &self.filters, self.time_bounds, &self.terms))
                .then_some(i)
            }));
        }
        if self.sort != HistorySort::NewestFirst {
            self.sort.order(&mut self.hits, &self.items);
        }
    }

    /// Count every page before applying the selected segment. Favorites can
    /// overlap either OCR group. Recordings belong to neither OCR group.
    pub fn status_counts(&self) -> [(HistoryStatus, usize); 4] {
        self.quick_filter_counts().status
    }

    /// Apply the shared conditions once. Each row keeps the other two selections.
    pub fn quick_filter_counts(&self) -> HistoryFilterCounts {
        let mut counts = HistoryFilterCounts {
            status: HistoryStatus::ALL.map(|status| (status, 0)),
            tag_status: HistoryTagStatus::ALL.map(|status| (status, 0)),
            ocr_length: HistoryOcrLength::ALL.map(|length| (length, 0)),
        };
        let mut count = |item: &HistoryItem| {
            let tags_match = self.filters.tag_status.accepts(item);
            let status_matches = self.filters.status.accepts(item);
            let length = HistoryOcrLength::classify(item);
            let length_matches = self.filters.ocr_length.includes(length);
            if tags_match && length_matches {
                for (status, total) in &mut counts.status {
                    *total += usize::from(status.accepts(item));
                }
            }
            if status_matches && length_matches {
                for (tag_status, total) in &mut counts.tag_status {
                    *total += usize::from(tag_status.accepts(item));
                }
            }
            if status_matches && tags_match {
                for (bucket, total) in &mut counts.ocr_length {
                    *total += usize::from(bucket.includes(length));
                }
            }
        };
        if !self.filters.has_status_filter() {
            self.iter().for_each(count);
        } else {
            for item in self.items.iter().filter(|item| item.archived == self.archive) {
                if self.albums.accepts(item) && matches_candidate(item, &self.filters, self.time_bounds, &self.terms) {
                    count(item);
                }
            }
        }
        counts
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    /// Advance the active range and count both scopes at the same instant.
    /// The flag indicates that the window must reconcile its grid and selection.
    pub fn refresh_overview(&mut self, now: u64, local_day: impl Fn(u64) -> HistoryDay) -> (HistoryOverview, bool) {
        let bounds = self.time_range().bounds(now, &local_day);
        let changed = self.rescan_time_bounds(bounds);
        (self.overview(now, local_day), changed)
    }

    /// Publish a snapshot with the current time bounds in one pass. Reconciling
    /// selections under the old upper bound first could drop a still-visible path
    /// when its timestamp was updated between snapshots.
    pub fn replace_and_refresh_overview(
        &mut self,
        items: Rc<Vec<HistoryItem>>,
        limit: usize,
        now: u64,
        local_day: impl Fn(u64) -> HistoryDay,
    ) -> (HistoryOverview, bool) {
        self.publish_snapshot(items, limit, now, local_day, None)
    }

    /// Follow a committed tag edit only if the user is still filtering by its
    /// source. Reconcile the selection once against the final set of hits.
    pub fn publish_snapshot(
        &mut self,
        items: Rc<Vec<HistoryItem>>,
        limit: usize,
        now: u64,
        local_day: impl Fn(u64) -> HistoryDay,
        change: Option<&TagChange>,
    ) -> (HistoryOverview, bool) {
        let bounds = self.time_range().bounds(now, &local_day);
        let changed = self.replace_items_with_bounds(items, limit, bounds, change);
        (self.overview(now, local_day), changed)
    }

    /// Count the complete snapshot separately from the current filtered hits.
    /// Live windows use `refresh_overview` to advance relative filters first.
    /// The seven-day window includes today and the previous six local dates.
    pub fn overview(&self, now: u64, local_day: impl Fn(u64) -> HistoryDay) -> HistoryOverview {
        let recent_start = HistoryTimeRange::Last7Days.bounds(now, local_day).map_or(0, |(start, _)| start);
        HistoryOverview {
            library: HistoryStats::from_items(
                self.items.iter().filter(|item| item.archived == self.archive),
                recent_start,
                now,
            ),
            filtered: HistoryStats::from_items(self.hits.iter().map(|&i| &self.items[i]), recent_start, now),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &HistoryItem> {
        self.hits.iter().map(|&i| &self.items[i])
    }

    /// Resolve a grid position in result order, independent of the current page.
    pub fn get(&self, index: usize) -> Option<&HistoryItem> {
        self.hits.get(index).map(|&i| &self.items[i])
    }

    /// Resolve the tile that had focus before the latest OCR batch.
    pub fn get_before_ocr(&self, mut index: usize) -> Option<&HistoryItem> {
        for change in &self.ocr_changes {
            match *change {
                OcrChange::Insert(slot) if slot <= index => index = index.checked_add(1)?,
                OcrChange::Remove { slot, position } if slot == index => return self.items.get(position),
                OcrChange::Remove { slot, .. } if slot < index => index -= 1,
                _ => {}
            }
        }
        self.get(index)
    }

    pub fn selected(&self) -> &HashSet<PathBuf> {
        &self.selected
    }

    /// Checked captures missing this tag across all filtered pages.
    pub fn selected_paths_missing_tag(&self, name: &str) -> Vec<PathBuf> {
        self.selected_paths_by_tag(name, false)
    }

    /// Checked captures eligible for removing or replacing this exact tag.
    pub fn selected_paths_with_tag(&self, name: &str) -> Vec<PathBuf> {
        self.selected_paths_by_tag(name, true)
    }

    fn selected_paths_by_tag(&self, name: &str, present: bool) -> Vec<PathBuf> {
        // Walk in display order and check membership before deduplicating:
        // rows for one path can disagree.
        let mut seen = HashSet::new();
        self.iter()
            .filter(|row| self.selected.contains(&row.path) && row.tags.contains(name) == present)
            .map(|row| row.path.as_path())
            .filter(|&path| seen.insert(path))
            .take(self.selected.len())
            .map(Path::to_path_buf)
            .collect()
    }

    /// The same nonempty selection gates the OCR button and its action.
    pub fn ocr_selection(&self) -> Option<&HashSet<PathBuf>> {
        (!self.selected.is_empty()).then_some(&self.selected)
    }

    /// A path can occur in more than one result. Check from the end so
    /// selecting a prefix doesn't require walking it again on every Space.
    pub fn all_selected(&self) -> bool {
        !self.selected.is_empty()
            && (self.selected.len() == self.len()
                || self.hits.iter().rev().all(|&i| self.selected.contains(&self.items[i].path)))
    }

    /// Whether every currently selected row is already a favorite. The
    /// selection bar uses this to make one batch button toggle both states.
    pub fn selected_are_favorite(&self) -> bool {
        !self.selected_favorite_change().0
    }

    /// Checked captures in display order across all filtered pages. A
    /// repeated path can have both starred and unstarred rows. Keep the
    /// first row in the requested state, once per capture.
    pub fn selected_paths_with_favorite(&self, favorite: bool) -> impl Iterator<Item = &Path> {
        let mut seen = HashSet::new();
        self.iter()
            .filter(move |row| row.favorite == favorite && self.selected.contains(&row.path))
            .map(|row| row.path.as_path())
            .filter(move |&path| seen.insert(path))
            .take(self.selected.len())
    }

    /// Target state and preview count across all checked pages. Mixed
    /// selections add missing stars. Only an entirely starred set removes them.
    pub fn selected_favorite_change(&self) -> (bool, usize) {
        let missing = self.selected_paths_with_favorite(false).count();
        if !self.selected.is_empty() && missing == 0 {
            (false, self.selected.len())
        } else {
            (true, missing)
        }
    }

    pub fn set_selected(&mut self, index: usize, selected: bool) {
        let Some(&i) = self.hits.get(index) else { return };
        let path = &self.items[i].path;
        if selected {
            self.selected.insert(path.clone());
        } else {
            self.selected.remove(path);
        }
    }

    pub fn set_all_selected(&mut self, selected: bool) {
        if !selected {
            self.selected.clear();
        } else if !self.all_selected() {
            self.selected.extend(self.hits.iter().map(|&i| self.items[i].path.clone()));
        }
    }

    /// Invert once per distinct path across all pages of the current view.
    pub fn invert_selection(&mut self) {
        self.selected =
            self.iter().filter(|item| !self.selected.contains(&item.path)).map(|i| i.path.clone()).collect();
    }

    /// A miss leaves the old selection intact, including offscreen checks.
    pub fn select_untagged(&mut self) -> bool {
        let paths: HashSet<_> = self.iter().filter(|item| item.tags.is_empty()).map(|i| i.path.clone()).collect();
        if paths.is_empty() {
            return false;
        }
        self.selected = paths;
        true
    }

    /// Resolve keys lazily for the displayed prefix, avoiding repeated
    /// hashing of paths and hex formatting on every grid rebuild.
    pub fn thumbnail_rows(&self, limit: usize) -> impl ExactSizeIterator<Item = (&HistoryItem, Rc<str>)> {
        let rows = &self.hits[..self.hits.len().min(limit)];
        let mut keys = self.thumbnail_keys.borrow_mut();
        let previous_len = keys.len();
        if previous_len < rows.len() {
            keys.resize_with(rows.len(), || None);
        }
        // Use snapshot slots when a sparse selection fits in the cache.
        // For dense hits (0..rows.len()), row and snapshot slots coincide.
        // The packed-key optimizations below require increasing snapshot
        // indices. Other orders cache by display slot and verify its tag.
        let in_index_order = self.sort == HistorySort::NewestFirst;
        let by_item = in_index_order && rows.last().is_some_and(|&i| i >= rows.len() && i < keys.len());
        drop(keys);

        let mut common_prefix = None;
        let mut next_packed = 0;
        let mut can_spread = in_index_order && !by_item && previous_len > 0;
        rows.iter().enumerate().map(move |(row, &i)| {
            let item = &self.items[i];
            let mut keys = self.thumbnail_keys.borrow_mut();
            let slot = if by_item { i } else { row };
            let cached = |pos: usize| {
                let (index, key) = keys.get(pos)?.as_ref()?;
                (*index == i).then(|| key.clone())
            };
            if let Some(key) = cached(slot) {
                return (item, key);
            }
            // Sparse results can extend past the cache. Pack them in
            // grid order, reclaiming any original key before hashing.
            if in_index_order && slot < i {
                if let Some(key) = cached(i) {
                    keys.swap(slot, i);
                    return (item, key);
                }
                if next_packed < previous_len {
                    let old = &keys[..previous_len];
                    if let Some((source, key)) = packed_key(old, &mut next_packed, slot, i) {
                        keys.swap(slot, source);
                        return (item, key);
                    }
                }
            }
            // Backspacing can push an old hit to a later row. Rescue it
            // before the first new key overwrites its slot.
            if can_spread && matches!(keys[slot], Some((old, _)) if old > i) {
                can_spread = false;
                spread_packed_keys(&mut keys, rows, slot, previous_len);
            }
            let prefix = common_prefix.get_or_insert_with(|| ThumbPrefix::new(&item.path));
            let key = prefix.key(item);
            keys[slot] = Some((i, key.clone()));
            (item, key)
        })
    }

    pub fn has_archived_items(&self) -> bool {
        self.items.iter().any(|row| row.archived)
    }

    pub fn in_archive(&self) -> bool {
        self.archive
    }

    /// Switching sections clears filters and checks. Keep the original snapshot
    /// positions so OCR batches can still patch either section in place.
    pub fn set_archive(&mut self, archive: bool) {
        if self.archive == archive {
            return;
        }
        self.archive = archive;
        self.albums.recount(&self.items, archive);
        self.selected.clear();
        if !self.reset_filters() {
            self.rescan();
        }
    }

    pub fn has_items(&self) -> bool {
        self.items.iter().any(|item| item.archived == self.archive)
    }

    /// Produce just the matching context for a displayed item.
    pub fn snippet(&self, item: &HistoryItem) -> Option<SearchSnippet> {
        self.terms.snippet(item, self.filters.text_only)
    }

    /// Resolve the live query at activation, including when a changed query
    /// kept exactly the same grid tiles. Never stat or decode on this path.
    pub fn ocr_request(&self, path: &std::path::Path) -> Option<super::ocr_hits::Request> {
        if self.terms.is_empty() {
            return None;
        }
        let item = self.iter().find(|row| row.path == path && row.kind == ItemKind::Screenshot)?;
        let text = indexed_text(item)?;
        let terms = self.terms.matched_terms(item, self.filters.text_only);
        super::ocr_hits::Request::new(item, text, terms)
    }

    pub fn has_query(&self) -> bool {
        self.filters.text_only || !self.terms.is_empty()
    }

    /// Only the app and window may own the snapshot. A modal dialog can pin it.
    pub fn can_patch_ocr(&self, snapshot: &Rc<Vec<HistoryItem>>) -> bool {
        Rc::ptr_eq(&self.items, snapshot) && Rc::strong_count(snapshot) == 2 && Rc::weak_count(snapshot) == 0
    }

    /// Called only for a matching index revision. On failure the caller
    /// must fetch a full snapshot off the main thread.
    pub fn try_patch_ocr(&mut self, snapshot: &mut Rc<Vec<HistoryItem>>, patch: OcrPatch) -> bool {
        if !self.can_patch_ocr(snapshot)
            || patch.0.iter().any(|(position, source, _)| snapshot.get(*position) != Some(source))
        {
            return false;
        }
        // Drop the app's reference for the duration of this synchronous
        // update. Never clone the history on the main thread.
        *snapshot = Rc::default();
        let items = Rc::get_mut(&mut self.items).unwrap();
        for (position, source, text) in patch.0 {
            let item = &mut items[position];
            item.ocr_text = Some(text);
            if item.archived == self.archive {
                self.albums.patch_text(&source, item);
            }
            // Re-evaluate the current combination at delivery time. Backfill
            // can add a text hit or remove a previously checked blank row.
            let matches = item.archived == self.archive
                && self.albums.accepts(item)
                && matches_result(item, &self.filters, self.time_bounds, &self.terms);
            match (matches, self.sort.locate(&self.hits, items, position)) {
                (false, Ok(slot)) => {
                    self.hits.remove(slot);
                    self.selected.remove(&items[position].path);
                    self.ocr_changes.push(OcrChange::Remove { slot, position });
                }
                (true, Err(slot)) => {
                    self.hits.insert(slot, position);
                    self.ocr_changes.push(OcrChange::Insert(slot));
                }
                _ => {}
            }
        }
        *snapshot = self.items.clone();
        true
    }

    /// The UI needs the original query, including spelling and spacing.
    pub fn filters(&self) -> &HistoryFilters {
        &self.filters
    }

    /// Apply all controls together. Changes to only time, quick filters, Untagged and No text keep
    /// matching selections, just like the manual controls.
    pub fn apply_filters(&mut self, filters: &HistoryFilters, now: u64, local_day: impl Fn(u64) -> HistoryDay) {
        let filters = filters.clone().normalized();
        let terms = Query::parse(&filters.query);
        let keep_selection = self.albums.active.take().is_none()
            && self.filters.filter == filters.filter
            && self.filters.favorites_only == filters.favorites_only
            && self.filters.tag_filter == filters.tag_filter
            && self.filters.text_only == filters.text_only
            && self.terms == terms;
        if keep_selection
            && self.filters.status == filters.status
            && self.filters.tag_status == filters.tag_status
            && self.filters.ocr_length == filters.ocr_length
            && self.filters.untagged_only == filters.untagged_only
            && self.filters.no_text == filters.no_text
        {
            self.filters.query = filters.query;
            self.set_time_range(filters.time_range, now, local_day);
            return;
        }
        self.time_bounds = filters.time_range.bounds(now, local_day);
        self.filters = filters;
        self.terms = terms;
        if keep_selection {
            self.rescan_with_selection();
        } else {
            self.selected.clear();
            self.rescan();
        }
    }

    pub fn set_filter(&mut self, filter: Filter) {
        if self.filters.filter != filter {
            self.selected.clear();
            self.filters.filter = filter;
            self.rescan();
        }
    }

    pub fn time_range(&self) -> HistoryTimeRange {
        self.filters.time_range
    }

    /// Preview a replacement for the time range, keeping every other filter
    /// and the current library section. Count all pages, without touching hits.
    pub fn calendar(&self, date: HistoryDate, local_day: impl Fn(u64) -> HistoryDay) -> Option<HistoryMonth> {
        let mut month = HistoryMonth::new(date, &local_day)?;
        for item in self.items.iter().filter(|row| row.archived == self.archive) {
            if let Some(cell) = month.at_mut(item.created_at) {
                if self.albums.accepts(item) && matches_result(item, &self.filters, None, &self.terms) {
                    cell.count += 1;
                }
            }
        }
        Some(month)
    }

    /// Change only the time range. Rows filtered out by the new range are
    /// removed from the selection. Rows that remain visible stay selected,
    /// and switching back never silently re-selects rows removed earlier.
    pub fn set_time_range(&mut self, range: HistoryTimeRange, now: u64, local_day: impl Fn(u64) -> HistoryDay) -> bool {
        let bounds = range.bounds(now, local_day);
        if self.filters.time_range == range && self.time_bounds == bounds {
            return false;
        }
        self.filters.time_range = range;
        self.rescan_time_bounds(bounds);
        true
    }

    fn rescan_time_bounds(&mut self, bounds: Option<(u64, u64)>) -> bool {
        if self.time_bounds == bounds {
            return false;
        }
        self.time_bounds = bounds;
        self.rescan_with_selection()
    }

    fn rescan_with_selection(&mut self) -> bool {
        // A later upper bound alone needn't disturb the focused grid. Compare
        // identities within this snapshot, since equal counts can hide a swap.
        let previous = std::mem::take(&mut self.hits);
        self.rescan();
        if previous == self.hits {
            return false;
        }
        let checked = std::mem::take(&mut self.selected);
        self.restore_selection(checked);
        true
    }

    /// Reconcile checked paths against all pages of the final results.
    fn restore_selection(&mut self, mut previous: HashSet<PathBuf>) {
        if previous.is_empty() {
            return;
        }
        self.selected.reserve(previous.len().min(self.len()));
        for &i in &self.hits {
            if let Some(path) = previous.take(&self.items[i].path) {
                self.selected.insert(path);
                if previous.is_empty() {
                    break;
                }
            }
        }
    }

    /// Clear every history filter while keeping the loaded snapshot intact.
    pub fn reset_filters(&mut self) -> bool {
        let changed = self.active_album().is_some() || self.filters != HistoryFilters::default();
        if changed {
            self.open_album(None);
        }
        changed
    }

    /// Changing segments preserves checks only on paths that still match.
    pub fn set_status(&mut self, status: HistoryStatus) {
        if self.filters.status != status {
            self.filters.status = status;
            self.rescan_with_selection();
        }
    }

    /// Keep other tag conditions, even when the resulting intersection is empty.
    pub fn set_tag_status(&mut self, status: HistoryTagStatus) {
        if self.filters.tag_status != status {
            self.filters.tag_status = status;
            self.rescan_with_selection();
        }
    }

    pub fn set_ocr_length(&mut self, length: HistoryOcrLength) {
        if self.filters.ocr_length != length {
            self.filters.ocr_length = length;
            self.rescan_with_selection();
        }
    }

    /// Narrow the current type and search without changing either one.
    pub fn set_favorites_only(&mut self, enabled: bool) {
        if self.filters.favorites_only != enabled {
            self.filters.favorites_only = enabled;
            self.selected.clear();
            self.rescan();
        }
    }

    pub fn tag_filter(&self) -> Option<&str> {
        self.filters.tag_filter.as_deref()
    }

    fn tag_set(&self) -> BTreeSet<&str> {
        self.items
            .iter()
            .filter(|item| item.archived == self.archive)
            .flat_map(|item| item.tags.iter().map(String::as_str))
            .collect()
    }

    /// Only names that can actually be edited, excluding stale saved filters.
    pub fn library_tags(&self) -> Vec<String> {
        self.tag_set().into_iter().map(str::to_owned).collect()
    }

    /// Offer tags from every page, independent of other filters. Keep an
    /// active tag visible even after its last match is removed so the view
    /// stays empty until the user explicitly switches filters.
    pub fn tag_options(&self) -> Vec<String> {
        self.tag_menu().0
    }

    /// A stale active filter stays selectable but cannot enable library edits.
    pub fn tag_menu(&self) -> (Vec<String>, bool) {
        let mut names = self.tag_set();
        let can_manage = !names.is_empty();
        names.extend(self.tag_filter());
        (names.into_iter().map(str::to_owned).collect(), can_manage)
    }

    pub fn set_tag_filter(&mut self, tag: Option<&str>) {
        self.select_tag_filter(tag.map(str::trim).filter(|name| !name.is_empty()));
    }

    /// Menu entries are literal index keys, even in a hand-edited library.
    pub fn select_tag_filter(&mut self, tag: Option<&str>) {
        if self.tag_filter() != tag {
            self.filters.untagged_only = false;
            self.filters.tag_filter = tag.map(str::to_owned);
            self.selected.clear();
            self.rescan();
        } else if tag.is_none() {
            // Choosing All Tags also clears the shortcut.
            self.set_untagged_only(false);
        }
    }

    /// Enabling the shortcut replaces a specific tag. Turning it off never
    /// restores a previous tag or rechecks paths that left the results.
    pub fn set_untagged_only(&mut self, enabled: bool) {
        if self.filters.untagged_only != enabled {
            self.filters.tag_filter = None;
            self.filters.untagged_only = enabled;
            self.rescan_with_selection();
        }
    }

    /// Limit all terms to recognised text. With no terms, show every
    /// capture with non-blank text, including newly backfilled rows.
    pub fn set_text_only(&mut self, enabled: bool) {
        if self.filters.text_only != enabled {
            self.filters.no_text = false;
            self.filters.text_only = enabled;
            self.selected.clear();
            self.rescan();
        }
    }

    /// Keep checked paths that still match on any page. Leaving this
    /// shortcut never restores a previous text scope or hidden selections.
    pub fn set_no_text(&mut self, enabled: bool) {
        if self.filters.no_text != enabled {
            self.filters.text_only = false;
            self.filters.no_text = enabled;
            self.rescan_with_selection();
        }
    }

    /// Return false if the same cells and empty-state message still apply.
    pub fn set_query(&mut self, query: &str) -> bool {
        query.clone_into(&mut self.filters.query);
        let next = Query::parse(query);
        if self.terms == next {
            return false;
        }
        self.ocr_changes.clear();
        self.selected.clear();
        let empty_message_changed = self.is_empty() && self.terms.is_empty() != next.is_empty();

        let old = std::mem::replace(&mut self.terms, next);
        let Some(remaining) = self.terms.narrowing(&old) else {
            self.rescan();
            return true;
        };
        let count = self.len();
        self.hits.retain(|&i| matches_group(&self.items[i], remaining, self.filters.text_only));
        // Retain preserves order. An unchanged count proves no row moved.
        empty_message_changed || self.len() != count
    }

    /// Replace the snapshot even when the displayed cells can be reused.
    /// Return true when their content, order, count or empty state may differ.
    pub fn replace_items(&mut self, items: Rc<Vec<HistoryItem>>, limit: usize) -> bool {
        self.replace_items_with_bounds(items, limit, self.time_bounds, None)
    }

    fn replace_items_with_bounds(
        &mut self,
        items: Rc<Vec<HistoryItem>>,
        limit: usize,
        time_bounds: Option<(u64, u64)>,
        change: Option<&TagChange>,
    ) -> bool {
        let follow = change.filter(|edit| self.tag_filter() == Some(edit.from.as_str()));
        if let Some(edit) = follow {
            // set_tag_filter would clear the selection before we can reconcile it.
            self.filters.tag_filter.clone_from(&edit.to);
        }
        let ocr_changed = !self.ocr_changes.is_empty();
        self.ocr_changes.clear();
        if follow.is_none() && Rc::ptr_eq(&self.items, &items) {
            // Even an unchanged empty grid may need to leave the loading state.
            let hits_changed = self.rescan_time_bounds(time_bounds);
            return ocr_changed || hits_changed || self.is_empty();
        }
        let mut next = Self {
            items,
            albums: std::mem::take(&mut self.albums),
            sort: self.sort,
            archive: self.archive,
            filters: std::mem::take(&mut self.filters),
            time_bounds,
            terms: std::mem::take(&mut self.terms),
            ..Self::default()
        };
        next.albums.recount(&next.items, next.archive);
        next.rescan();
        let changed = ocr_changed
            || self.hits.is_empty()
            || self.hits.len() != next.hits.len()
            || !self.same_visible_cells(&next, limit);
        // Preserve selection by identity, even if an OCR refresh moves an
        // item to another page. Don't copy paths for unselected captures.
        next.restore_selection(std::mem::take(&mut self.selected));
        next.reuse_thumbnail_keys(self, limit, !changed);
        *self = next;
        changed
    }

    fn same_visible_cells(&self, next: &Self, limit: usize) -> bool {
        // When both result sets include every item, compare the snapshots
        // directly instead of resolving two indices per cell.
        if self.sort == HistorySort::NewestFirst && self.len() == self.items.len() && next.len() == next.items.len() {
            self.items.iter().zip(next.items.iter()).take(limit).all(|(a, b)| same_cell(a, b))
        } else {
            self.iter().zip(next.iter()).take(limit).all(|(a, b)| same_cell(a, b))
        }
    }

    // Filtering preserves HistoryIndex order. An unsorted snapshot can miss
    // the overlap, but a position alone never authorizes reusing a key.
    fn find_in_prefix(&self, item: &HistoryItem, limit: usize) -> Option<usize> {
        let hits = &self.hits[..limit.min(self.len())];
        // Skip the search entirely when the two windows are disjoint.
        if self.items[*hits.last()?].cmp_newest_first(item).is_lt() {
            return None;
        }
        hits.binary_search_by(|&i| self.items[i].cmp_newest_first(item)).ok()
    }

    // Use the hit count only to guess the alignment, never to identify a key.
    fn reuse_thumbnail_keys(&mut self, previous: &mut Self, limit: usize, same_cells: bool) {
        // Prefix alignment and binary search assume newest-first snapshots.
        if self.sort != HistorySort::NewestFirst {
            return;
        }
        let mut keys = std::mem::take(previous.thumbnail_keys.get_mut());
        let count = keys.len().min(limit).min(self.len());
        if count == 0 {
            return;
        }
        // A filter applied after loading several pages can leave keys at
        // snapshot indices. Gather them before row alignment trims the cache.
        // Hits increase, so moving a key left cannot overwrite a later source.
        if keys.len() > count && previous.len() < previous.items.len() {
            for (row, &index) in previous.hits.iter().enumerate() {
                if index >= keys.len() {
                    break;
                }
                if index != row && matches!(keys[index], Some((tag, _)) if tag == index) {
                    keys[row] = keys[index].take();
                }
            }
        }
        if same_cells {
            // same_cell already checked the visible rows. A slot can still
            // belong to an earlier search or a partially consumed page.
            keys.truncate(count);
            for ((slot, &old), &index) in keys.iter_mut().zip(&previous.hits).zip(&self.hits) {
                if let Some((tag, _)) = slot {
                    if *tag == old {
                        *tag = index;
                    } else {
                        *slot = None;
                    }
                }
            }
        } else {
            let aligned = |old, new| {
                previous.get(old).zip(self.get(new)).is_some_and(|(a, b)| a.path.as_os_str() == b.path.as_os_str())
            };
            let added = self.len().saturating_sub(previous.len());
            let removed = previous.len().saturating_sub(self.len());
            if added > 0 && added < count {
                keys.truncate(count);
                if aligned(0, added) {
                    keys.rotate_right(added);
                } else if !aligned(count - 1, count - 1) {
                    // New captures can sort between old ones. Walk backwards
                    // so shifting a survivor right never overwrites an unread
                    // slot. Each skipped insertion reduces the remaining shift.
                    let mut shift = added;
                    for old in (0..count.min(previous.len())).rev() {
                        while shift > 0 && !aligned(old, old + shift) {
                            shift -= 1;
                        }
                        if shift == 0 {
                            break;
                        }
                        let key = keys[old].take();
                        if old + shift < count {
                            keys[old + shift] = key;
                        }
                    }
                }
            } else if removed > 0 && removed < keys.len() && aligned(removed, 0) {
                keys.truncate(count + removed);
                keys.drain(..removed);
            } else if aligned(count - 1, count - 1) || (removed == 0 && aligned(0, 0)) {
                // A matching first row alone can't rule out a deletion mid-page.
                keys.truncate(count);
                // A front insertion can cancel a mid-page removal, or vice
                // versa. Shift only up to the first row back in alignment.
                if self.len() == previous.len() && !aligned(0, 0) {
                    let right = aligned(0, 1);
                    if right || aligned(1, 0) {
                        let end = (1..count).find(|&row| aligned(row, row)).unwrap_or(count);
                        if right {
                            keys[..end].rotate_right(1);
                        } else {
                            keys[..end].rotate_left(1);
                        }
                    }
                }
            } else if removed > 0 {
                // Deleting selected rows preserves the order of the survivors.
                // Compact their slots in place, skipping at most the net loss.
                // Mixed changes may break this alignment. Recheck every tag below.
                keys.truncate(count + removed);
                let mut old = 0;
                let mut new = 0;
                keys.retain(|_| {
                    let keep = new < count && (old - new == removed || aligned(old, new));
                    old += 1;
                    new += usize::from(keep);
                    keep
                });
            } else if added == 0 {
                // Equal counts can hide arrivals at one end and removals at
                // the other. Locate the later of the two heads just once.
                let old = &previous.items[previous.hits[0]];
                let new = &self.items[self.hits[0]];
                if new.cmp_newest_first(old).is_lt() {
                    let Some(shift) = self.find_in_prefix(old, count) else { return };
                    keys.truncate(count);
                    keys.rotate_right(shift);
                } else {
                    let Some(shift) = previous.find_in_prefix(new, keys.len()) else { return };
                    keys.truncate(count + shift);
                    keys.drain(..shift);
                }
            } else {
                // Neither end lines up. Let the cold path handle a new page.
                return;
            }
            for (slot, &index) in keys.iter_mut().zip(&self.hits) {
                let Some((tag, _)) = slot else { continue };
                let a = &previous.items[*tag];
                let b = &self.items[index];
                if a.size_bytes == b.size_bytes
                    && a.modified_at == b.modified_at
                    && a.path.as_os_str() == b.path.as_os_str()
                {
                    *tag = index;
                } else {
                    *slot = None;
                }
            }
        }
        if keys.iter().any(Option::is_some) {
            *self.thumbnail_keys.get_mut() = keys;
        }
    }
}

// Merge backwards so moving a key right never destroys an unread source.
// Restrict both cursors to the displayed prefix. Holes or interleaved
// traversals can cost a hit, but only equal snapshot indices may match.
#[inline(never)]
fn spread_packed_keys(keys: &mut [ThumbnailSlot], rows: &[usize], first: usize, previous_len: usize) {
    let mut dest = rows.len() - 1;
    for source in (first..previous_len.min(dest)).rev() {
        let Some((index, _)) = keys[source] else { continue };
        while dest > source && rows[dest] > index {
            dest -= 1;
        }
        if dest > source && rows[dest] == index {
            keys.swap(source, dest);
            dest -= 1;
        }
    }
}

// Narrowing a sparse page moves survivors to the left. Walk nearby
// slots in order, then binary search longer gaps so a single result
// doesn't have to scan every previously displayed page.
fn packed_key(keys: &[ThumbnailSlot], next: &mut usize, row: usize, index: usize) -> Option<(usize, Rc<str>)> {
    *next = (*next).max(row + 1);
    let keys = &keys[..keys.len().min(index)];
    let nearby = *next + 8;
    while *next < keys.len() {
        if *next == nearby {
            *next += keys[*next..].partition_point(|slot| matches!(slot, Some((i, _)) if *i < index));
        }
        // Holes and interleaved traversals can break the old ordering.
        // Always check the tag before sharing a key.
        let source = *next;
        let (i, key) = keys.get(source)?.as_ref()?;
        if *i > index {
            return None;
        }
        *next += 1;
        if *i == index {
            return Some((source, key.clone()));
        }
    }
    None
}

// The OCR backfill changes searchable text, but no label or button shows it.
fn same_cell(a: &HistoryItem, b: &HistoryItem) -> bool {
    a.path.as_os_str() == b.path.as_os_str()
        && a.kind == b.kind
        && a.favorite == b.favorite
        && a.tags == b.tags
        && a.details == b.details
        && a.annotation_template == b.annotation_template
        && a.document == b.document
        && a.created_at == b.created_at
        && a.modified_at == b.modified_at
        && a.size_bytes == b.size_bytes
        && a.dimensions() == b.dimensions()
}

// Adjacent captures often share both a directory and a filename prefix.
// Keep the common literal bytes for this traversal only. Path normalization
// would change disk keys, and a partial UTF-8 character cannot start a suffix.
struct ThumbPrefix<'a> {
    text: &'a str,
    hash: u64,
}

impl<'a> ThumbPrefix<'a> {
    fn new(path: &'a std::path::Path) -> Self {
        let text = path.to_str().unwrap_or_default();
        Self { text, hash: super::thumb_hash(super::THUMB_SEED, text.as_bytes()) }
    }

    fn key(&mut self, item: &HistoryItem) -> Rc<str> {
        let path = item.path.as_os_str().as_encoded_bytes();
        if !path.starts_with(self.text.as_bytes()) {
            let mut end = self.text.as_bytes().iter().zip(path).take_while(|(a, b)| a == b).count();
            while !self.text.is_char_boundary(end) {
                end -= 1;
            }
            self.text = &self.text[..end];
            self.hash = super::thumb_hash(super::THUMB_SEED, self.text.as_bytes());
        }
        let suffix = &path[self.text.len()..];
        if !suffix.is_ascii() && std::str::from_utf8(suffix).is_err() {
            return item.thumb_key().into();
        }
        let hash = super::thumb_hash(self.hash, suffix);
        super::finish_thumb_key(hash, item.size_bytes, item.modified_at)
    }
}

/// Decoded thumbnails shared across window opens. A miss at capacity
/// evicts one least-recently-used image, preserving the rest of the page.
pub struct ThumbnailCache<T> {
    // Bucket heads and collision links refer to slots, so each key is stored once.
    buckets: Vec<usize>,
    // A circular list in LRU order. Indices stay valid when the Vec grows.
    slots: Vec<Slot<T>>,
    oldest: usize,
}

struct Slot<T> {
    key: SlotKey,
    next_in_bucket: usize,
    image: T,
    prev: usize,
    next: usize,
}

// Generated stems fit inline. Other callers can still supply arbitrary strings.
enum SlotKey {
    Inline([u8; 16]),
    Other(Box<str>),
}

impl SlotKey {
    fn new(key: impl AsRef<str> + Into<Box<str>>) -> Self {
        match key.as_ref().as_bytes().try_into() {
            Ok(bytes) => Self::Inline(bytes),
            Err(_) => Self::Other(key.into()),
        }
    }

    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Inline(bytes) => bytes,
            Self::Other(key) => key.as_bytes(),
        }
    }
}

impl<T> Default for ThumbnailCache<T> {
    fn default() -> Self {
        Self { buckets: Vec::new(), slots: Vec::new(), oldest: 0 }
    }
}

impl<T> ThumbnailCache<T> {
    pub const CAPACITY: usize = 600;

    // With at most 600 images a fixed bucket table is enough. Allocate
    // it only on the first insertion, then never rehash as pages grow.
    const BUCKET_BITS: u32 = 9;
    const BUCKETS: usize = 1 << Self::BUCKET_BITS;
    const END: usize = usize::MAX;

    fn bucket(key: &[u8]) -> usize {
        // Each 16-byte stem already encodes a path hash. Fold its halves
        // and take the high bits of a multiplicative hash (golden ratio).
        // A bucket only narrows the search; find compares every byte.
        if key.len() == 16 {
            let hi = u64::from_be_bytes(key[..8].try_into().unwrap());
            let lo = u64::from_be_bytes(key[8..].try_into().unwrap());
            let folded = hi.rotate_left(32) ^ lo;
            (folded.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (u64::BITS - Self::BUCKET_BITS)) as usize
        } else {
            super::thumb_hash(super::THUMB_SEED, key) as usize % Self::BUCKETS
        }
    }

    // Return the slot on a hit, or the bucket for a new entry on a miss.
    #[inline]
    fn find(&self, key: &[u8]) -> Result<usize, usize> {
        // An ordered replay or replacement keeps hitting the head.
        if self.slots.get(self.oldest).is_some_and(|s| s.key.as_bytes() == key) {
            return Ok(self.oldest);
        }
        let bucket = Self::bucket(key);
        let mut i = self.buckets.get(bucket).copied().unwrap_or(Self::END);
        while i != Self::END {
            let slot = &self.slots[i];
            if slot.key.as_bytes() == key {
                return Ok(i);
            }
            i = slot.next_in_bucket;
        }
        Err(bucket)
    }

    pub fn get(&mut self, key: &str) -> Option<&T> {
        if self.slots.is_empty() {
            return None;
        }
        let i = self.find(key.as_bytes()).ok()?;
        self.touch(i);
        Some(&self.slots[i].image)
    }

    // Move a hit to the back, immediately before the oldest entry.
    fn touch(&mut self, i: usize) {
        let next = self.slots[i].next;
        if i == self.oldest {
            self.oldest = next;
        } else if next != self.oldest {
            let prev = self.slots[i].prev;
            self.slots[prev].next = next;
            self.slots[next].prev = prev;
            self.append(i);
        }
    }

    fn append(&mut self, i: usize) {
        let last = self.slots[self.oldest].prev;
        self.slots[last].next = i;
        self.slots[i].prev = last;
        self.slots[i].next = self.oldest;
        self.slots[self.oldest].prev = i;
    }

    // Splice out one slot without disturbing the separate recency list.
    fn unlink_from_bucket(&mut self, i: usize) {
        let next = self.slots[i].next_in_bucket;
        let mut link = &mut self.buckets[Self::bucket(self.slots[i].key.as_bytes())];
        while *link != i {
            let prev = *link;
            link = &mut self.slots[prev].next_in_bucket;
        }
        *link = next;
    }

    pub fn insert(&mut self, key: String, image: T) {
        self.insert_key(key, image);
    }

    /// Accept a completed request's key without allocating a String for a 16-byte stem.
    pub fn insert_borrowed(&mut self, key: &str, image: T) {
        self.insert_key(key, image);
    }

    fn insert_key(&mut self, key: impl AsRef<str> + Into<Box<str>>, image: T) {
        let bucket = match self.find(key.as_ref().as_bytes()) {
            Ok(i) => {
                self.slots[i].image = image;
                self.touch(i);
                return;
            }
            Err(bucket) => bucket,
        };

        let key = SlotKey::new(key);
        let len = self.slots.len();
        if len == Self::CAPACITY {
            // Unlink before inserting: both keys can share the same bucket.
            let i = self.oldest;
            self.unlink_from_bucket(i);
            let slot = &mut self.slots[i];
            slot.key = key;
            slot.next_in_bucket = std::mem::replace(&mut self.buckets[bucket], i);
            self.oldest = slot.next;
            slot.image = image;
        } else {
            if len == 0 {
                self.buckets.resize(Self::BUCKETS, Self::END);
            }
            if len == self.slots.capacity() {
                self.slots.reserve_exact(120.min(Self::CAPACITY - len));
            }
            let next_in_bucket = std::mem::replace(&mut self.buckets[bucket], len);
            self.slots.push(Slot { key, next_in_bucket, image, prev: len, next: len });
            if len != 0 {
                self.append(len);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{matching_items, FileMeta, HistoryIndex, ItemKind};

    fn sample() -> Vec<HistoryItem> {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let mut shot = HistoryItem::new("ExAmPle.png".into(), ItemKind::Screenshot, meta);
        shot.document = Some("计划.lumora".into());
        shot.ocr_text = Some("ΟΜΟΣΑ need İstanbul 截图".into());
        let mut orphan = HistoryItem::new("历史.lumora".into(), ItemKind::Document, meta);
        orphan.ocr_text = Some("needle ΟΜΟΣ example".into());
        let movie = HistoryItem::new("Needle.MOV".into(), ItemKind::Recording, meta);
        vec![shot, orphan, movie]
    }

    fn pending() -> HistoryIndex {
        let mut items = sample();
        for item in &mut items {
            item.ocr_text = None;
        }
        HistoryIndex { items, ..HistoryIndex::default() }
    }

    fn timed_item(name: &str, kind: ItemKind, created: u64) -> HistoryItem {
        HistoryItem::new(name.into(), kind, FileMeta { len: 1, created, modified: created })
    }

    fn results(index: &HistoryIndex) -> Vec<(usize, HistoryItem, String)> {
        vec![(0, index.items[0].clone(), "  已完成 ready  ".into()), (1, index.items[1].clone(), "   ".into())]
    }

    // Synthetic UTC+05:30 dates keep local midnight distinct from UTC midnight.
    fn local_midnight(t: u64) -> HistoryDay {
        HistoryDay::fixed_offset(t, 19_800)
    }

    #[test]
    fn sort_keeps_snapshot_ties_and_thumbnail_identities_across_filter_changes() {
        let items = Rc::new(vec![
            timed_item("z/alpha.png", ItemKind::Screenshot, 40),
            timed_item("a/Zebra.png", ItemKind::Screenshot, 30),
            timed_item("y/Alpha.png", ItemKind::Screenshot, 30),
            timed_item("x/alpha.png", ItemKind::Screenshot, 20),
            timed_item("b/Beta.png", ItemKind::Screenshot, 10),
        ]);
        let original = items.as_ref().clone();
        let mut search = HistorySearch::new(items.clone(), Filter::All, "");
        search.set_selected(3, true);
        let checked = search.selected().clone();
        assert_eq!(search.sort(), HistorySort::NewestFirst);
        for (sort, expected) in [
            (HistorySort::OldestFirst, [4, 3, 1, 2, 0]),
            (HistorySort::FileName, [0, 2, 3, 4, 1]),
            (HistorySort::NewestFirst, [0, 1, 2, 3, 4]),
        ] {
            assert!(search.set_sort(sort));
            assert!(!search.set_sort(sort));
            assert_eq!(search.selected(), &checked);
            assert_eq!(items.as_ref(), &original);
            assert!(search.can_patch_ocr(&items));
            assert_eq!(search.hits, expected);
            for limit in [2, 5, 1, 4] {
                for (row, (item, key)) in search.thumbnail_rows(limit).enumerate() {
                    assert_eq!(item, &items[expected[row]]);
                    assert_eq!(key.as_ref(), item.thumb_key());
                    assert_eq!(search.get(row), Some(item));
                }
            }
            search.set_query("alpha");
            assert_eq!(search.hits, expected.into_iter().filter(|&i| [0, 2, 3].contains(&i)).collect::<Vec<_>>());
            assert!(search.thumbnail_rows(3).all(|(row, key)| key.as_ref() == row.thumb_key()));
            search.set_query("a");
            assert_eq!(search.hits, expected);
            search.reset_filters();
            assert_eq!(search.hits, expected);
            assert_eq!(search.sort(), sort);
            search.set_selected(expected.iter().position(|&i| i == 3).unwrap(), true);
        }
    }

    #[test]
    fn sorted_refresh_compares_the_displayed_page_even_when_all_items_match() {
        let mut data = vec![
            timed_item("z.png", ItemKind::Screenshot, 30),
            timed_item("q.png", ItemKind::Screenshot, 20),
            timed_item("a.png", ItemKind::Screenshot, 10),
        ];
        for sort in [HistorySort::FileName, HistorySort::OldestFirst] {
            let mut search = HistorySearch::new(Rc::new(data.clone()), Filter::All, "");
            search.set_sort(sort);
            search.set_selected(0, true);
            search.set_selected(2, true);
            assert_eq!(search.thumbnail_rows(1).next().unwrap().0, &data[2]);
            data[2].favorite = !data[2].favorite;
            assert!(search.replace_items(Rc::new(data.clone()), 1));
            assert_eq!(search.get(0), Some(&data[2]));
            data[0].favorite = !data[0].favorite;
            assert!(!search.replace_items(Rc::new(data.clone()), 1));
            assert_eq!(search.get(2), Some(&data[0]));
            assert_eq!(search.selected().len(), 2);
            assert_eq!(search.sort(), sort);
            assert!(search.thumbnail_rows(3).all(|(row, key)| key.as_ref() == row.thumb_key()));
        }
    }

    #[test]
    fn sorted_ocr_patches_match_fresh_results_and_restore_pre_batch_focus() {
        for sort in HistorySort::ALL {
            for status in [HistoryStatus::WithOcr, HistoryStatus::WithoutOcr] {
                let mut index = HistoryIndex::default();
                for (i, name) in ["z.png", "a.png", "mid.png", "b.png", "y.png"].iter().enumerate() {
                    let mut row = timed_item(name, ItemKind::Screenshot, 100 - i as u64);
                    if i == 2 {
                        row.ocr_text = Some("existing".into());
                    }
                    index.items.push(row);
                }
                let mut snapshot = Rc::new(index.items.clone());
                let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
                search.set_status(status);
                search.set_all_selected(true);
                let updates = [4, 0, 1].map(|i| (i, index.items[i].clone(), "new".to_owned())).to_vec();
                let (_, patch) = index.backfill_ocr_batch(updates, search.can_patch_ocr(&snapshot));
                // The worker started before the user changed the order.
                search.set_sort(sort);
                let before: Vec<_> = search.iter().map(|row| row.path.clone()).collect();
                assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
                for (i, path) in before.iter().enumerate() {
                    assert_eq!(&search.get_before_ocr(i).unwrap().path, path);
                }
                let mut fresh = HistorySearch::new(snapshot.clone(), Filter::All, "");
                fresh.set_sort(sort);
                fresh.set_status(status);
                assert!(search.iter().eq(fresh.iter()));
                assert_eq!(search.quick_filter_counts(), fresh.quick_filter_counts());
                let survivor = if status == HistoryStatus::WithOcr { "mid.png" } else { "b.png" };
                assert_eq!(search.selected(), &HashSet::from([PathBuf::from(survivor)]));
                assert!(search.replace_items(snapshot.clone(), 2));
                assert_eq!(search.sort(), sort);
                assert_eq!(search.get_before_ocr(0), search.get(0));
            }
        }
    }

    #[test]
    fn time_ranges_include_local_midnight_and_now_and_report_their_hit_count() {
        let now = 1_800_000_000;
        let today = local_midnight(now).start;
        let seven = today - 6 * 86_400;
        let thirty = today - 29 * 86_400;
        let times = [now + 1, now, today, today - 1, seven, seven - 1, thirty, thirty - 1];
        let rows = times.iter().map(|&t| timed_item(&format!("{t}.png"), ItemKind::Screenshot, t)).collect();
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
        assert_eq!(search.time_range(), HistoryTimeRange::All);
        assert_eq!(search.len(), times.len());

        for (range, expected) in [
            (HistoryTimeRange::Today, &times[1..3]),
            (HistoryTimeRange::Last7Days, &times[1..5]),
            (HistoryTimeRange::Last30Days, &times[1..7]),
            (HistoryTimeRange::All, &times[..]),
        ] {
            assert!(search.set_time_range(range, now, local_midnight));
            assert_eq!(search.len(), expected.len());
            assert_eq!(search.iter().map(|item| item.created_at).collect::<Vec<_>>(), expected);
            assert!(!search.set_time_range(range, now, local_midnight));
        }
    }

    #[test]
    fn calendar_ranges_follow_local_mondays_and_month_starts_through_leap_day() {
        const DAY: u64 = 86_400;
        // 2024-02-01, 2024-02-26 and 2024-03-01 at local midnight in UTC+05:30.
        let feb = 1_706_745_600 - 19_800;
        let monday = feb + 25 * DAY;
        let march = feb + 29 * DAY;
        for (now, week, month) in [
            (march - DAY, monday, feb), // Thursday, Feb 29
            (march - 1, monday, feb),
            (march, monday, march),               // Friday, Mar 1
            (march + 3 * DAY - 1, monday, march), // Sunday, Mar 3
            (march + 3 * DAY, march + 3 * DAY, march),
        ] {
            for (range, start) in [(HistoryTimeRange::ThisWeek, week), (HistoryTimeRange::ThisMonth, month)] {
                let times = [now + 1, now, start, start - 1];
                let rows = times
                    .iter()
                    .enumerate()
                    .map(|(i, &t)| timed_item(&format!("capture-{i}.png"), ItemKind::Screenshot, t))
                    .collect();
                let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
                assert_eq!(range.bounds(now, local_midnight), Some((start, now)));
                search.set_time_range(range, now, local_midnight);
                assert_eq!(search.iter().map(|row| row.created_at).collect::<Vec<_>>(), [now, start]);
                assert_eq!(search.overview(now, local_midnight).filtered.total, 2);
            }
        }
    }

    #[test]
    fn identical_midnight_instants_can_belong_to_different_weeks_and_months() {
        // At the same instant it is Monday, Jan 1, 2024 in UTC+14, and Sunday,
        // Dec 31, 2023 in UTC-10. The latter's week and month began last year.
        let start = 1_704_067_200 - 14 * 3600;
        let now = start + 1;
        let east = |t| HistoryDay::fixed_offset(t, 14 * 3600);
        let west = |t| HistoryDay::fixed_offset(t, -10 * 3600);
        assert_eq!(east(now).start, west(now).start);
        for (range, days) in [(HistoryTimeRange::ThisWeek, 6), (HistoryTimeRange::ThisMonth, 30)] {
            assert_eq!(range.bounds(now, east), Some((start, now)));
            assert_eq!(range.bounds(now, west), Some((start - days * 86_400, now)));
            assert_eq!(range.bounds(0, local_midnight), Some((0, 0)));
        }
    }

    #[test]
    fn a_skipped_calendar_date_does_not_pull_in_the_previous_sunday_or_month() {
        // Synthetic jump from UTC-10 to UTC+14 skipping Wednesday, Feb 28.
        let jump = 1_709_164_800 - 14 * 3600;
        let day = |t| HistoryDay::fixed_offset(t, if t < jump { -10 * 3600 } else { 14 * 3600 });
        assert_eq!(day(jump - 1).day_of_month, 27);
        assert_eq!(day(jump).day_of_month, 29);
        assert_eq!(HistoryTimeRange::ThisWeek.bounds(jump, day), Some((jump - 2 * 86_400, jump)));
        assert_eq!(HistoryTimeRange::ThisMonth.bounds(jump, day), Some((jump - 27 * 86_400, jump)));
    }

    #[test]
    fn time_ranges_follow_short_and_long_local_days_and_stop_at_the_epoch() {
        for hours in [23, 25] {
            // Yesterday spans a clock change. Every other date lasts 24 hours.
            let yesterday = 50 * 86_400;
            let today = yesterday + hours * 3600;
            let now = today + 3600;
            let midnight = |t| {
                if t >= today {
                    HistoryDay { start: today, ..HistoryDay::fixed_offset(yesterday + 86_400, 0) }
                } else if t >= yesterday {
                    HistoryDay::fixed_offset(yesterday, 0)
                } else {
                    HistoryDay::fixed_offset(t, 0)
                }
            };
            // Saturday, February 21, 1970, after a 23- or 25-hour Friday.
            assert_eq!(HistoryTimeRange::ThisWeek.bounds(now, midnight), Some((yesterday - 4 * 86_400, now)));
            assert_eq!(HistoryTimeRange::ThisMonth.bounds(now, midnight), Some((yesterday - 19 * 86_400, now)));
            assert_eq!(HistoryTimeRange::Today.bounds(now, midnight), Some((today, now)));
            assert_eq!(HistoryTimeRange::Last7Days.bounds(now, midnight), Some((yesterday - 5 * 86_400, now)));
            assert_eq!(HistoryTimeRange::Last30Days.bounds(now, midnight), Some((yesterday - 28 * 86_400, now)));
        }
        assert_eq!(HistoryTimeRange::Last30Days.bounds(1, local_midnight), Some((0, 1)));
        assert_eq!(HistoryTimeRange::All.bounds(0, |_| unreachable!()), None);
    }

    #[test]
    fn overview_counts_full_library_and_all_filtered_pages() {
        let now = 1_800_000_000;
        let mut rows = Vec::with_capacity(300);
        for i in 0..300 {
            let mut row = timed_item(
                &format!("{}-{i}.png", if i % 2 == 0 { "match" } else { "hidden" }),
                ItemKind::Screenshot,
                now,
            );
            row.favorite = i % 4 == 0;
            if i % 6 == 0 {
                row.ocr_text = Some("indexed text".into());
            } else if i % 5 == 0 {
                row.ocr_text = Some(" \t\n\u{3000}".into());
            }
            row.tags.insert(format!("group-{}", i % 4));
            rows.push(row);
        }
        let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "match");
        assert_eq!(search.thumbnail_rows(120).count(), 120);
        search.set_selected(0, true);
        let overview = search.overview(now, local_midnight);
        assert_eq!(
            overview.library,
            HistoryStats { total: 300, favorites: 75, ocr_text: 50, tag_kinds: 4, last_7_days: 300 }
        );
        assert_eq!(
            overview.filtered,
            HistoryStats { total: 150, favorites: 75, ocr_text: 50, tag_kinds: 2, last_7_days: 150 }
        );
        assert!(overview.can_copy());
        assert_eq!(search.selected().len(), 1);
        search.set_all_selected(true);
        assert_eq!(search.overview(now, local_midnight), overview);
        search.set_query("missing");
        let empty = search.overview(now, local_midnight);
        assert_eq!(empty.library, overview.library);
        assert_eq!(empty.filtered, HistoryStats::default());
        assert!(!empty.can_copy());
        search.reset_filters();
        assert_eq!(search.overview(now, local_midnight).filtered, overview.library);
    }

    #[test]
    fn overview_advances_relative_filters_and_selection_across_local_midnight() {
        let yesterday = local_midnight(1_800_000_000).start;
        for hours in [23, 24, 25] {
            let today = yesterday + hours * 3600;
            let midnight = |t| {
                if t >= today {
                    HistoryDay { start: today, ..HistoryDay::fixed_offset(yesterday + 86_400, 19_800) }
                } else if t >= yesterday {
                    HistoryDay::fixed_offset(yesterday, 19_800)
                } else {
                    HistoryDay::fixed_offset(t, 19_800)
                }
            };
            for (range, previous) in
                [(HistoryTimeRange::Today, 0), (HistoryTimeRange::Last7Days, 6), (HistoryTimeRange::Last30Days, 29)]
            {
                let first = yesterday - previous * super::super::DAY;
                let mut new = timed_item("match-new.png", ItemKind::Screenshot, today);
                new.favorite = true;
                let rows = vec![
                    timed_item("match-future.png", ItemKind::Screenshot, today + 1),
                    timed_item("other.png", ItemKind::Screenshot, today),
                    new,
                    timed_item("match-old.png", ItemKind::Screenshot, first),
                ];
                let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "match");
                search.set_time_range(range, today - 1, midnight);
                search.set_all_selected(true);
                assert_eq!(search.selected().len(), 1);
                let (overview, changed) = search.refresh_overview(today, midnight);
                assert!(changed);
                assert_eq!(overview.library.total, 4);
                assert_eq!(
                    overview.filtered,
                    HistoryStats { total: 1, favorites: 1, last_7_days: 1, ..HistoryStats::default() }
                );
                assert_eq!(search.get(0).unwrap().file_name(), "match-new.png");
                assert!(search.selected().is_empty());
                assert_eq!(search.refresh_overview(today, midnight), (overview, false));
                search.set_all_selected(true);
                let (later, changed) = search.refresh_overview(today + 1, midnight);
                assert!(changed);
                assert_eq!(later.filtered.total, 2);
                assert_eq!(search.refresh_overview(today + 2, midnight), (later, false));
                assert!(search.selected().contains(&search.get(1).unwrap().path));
            }
        }
    }

    #[test]
    fn overview_today_can_become_empty_without_a_new_snapshot() {
        let today = local_midnight(1_800_000_000).start;
        let rows = vec![timed_item("yesterday.png", ItemKind::Screenshot, today - 1)];
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
        search.set_time_range(HistoryTimeRange::Today, today - 1, local_midnight);
        search.set_all_selected(true);
        let (overview, changed) = search.refresh_overview(today, local_midnight);
        assert!(changed && search.is_empty() && search.selected().is_empty());
        assert_eq!(overview.library.last_7_days, 1);
        assert_eq!(overview.filtered, HistoryStats::default());
        assert!(!overview.can_copy());
        search.set_time_range(HistoryTimeRange::All, today, local_midnight);
        assert!(search.selected().is_empty());
        let (all, changed) = search.refresh_overview(today + 7 * super::super::DAY, local_midnight);
        assert!(!changed);
        assert_eq!(all.filtered, all.library);
        assert_eq!(all.filtered.total, 1);
        assert_eq!(all.filtered.last_7_days, 0);
    }

    #[test]
    fn overview_refreshes_offscreen_counts_even_when_the_first_page_is_reused() {
        let now = 1_800_000_000;
        let mut rows: Vec<_> =
            (0..245).map(|i| timed_item(&format!("shot-{i}.png"), ItemKind::Screenshot, now)).collect();
        rows.push(timed_item("movie.mov", ItemKind::Recording, 0));
        let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::Screenshots, "");
        assert_eq!(search.overview(now, local_midnight).library.favorites, 0);
        rows[244].favorite = true;
        rows[244].tags.insert("shared".into());
        rows[244].ocr_text = Some(" indexed ".into());
        rows[245].favorite = true;
        rows[245].tags.extend(["shared".into(), "movie".into()]);
        let (overview, changed) = search.replace_and_refresh_overview(Rc::new(rows), 120, now, local_midnight);
        assert!(!changed);
        assert_eq!(
            overview.library,
            HistoryStats { total: 246, favorites: 2, ocr_text: 1, tag_kinds: 2, last_7_days: 245 }
        );
        assert_eq!(
            overview.filtered,
            HistoryStats { total: 245, favorites: 1, ocr_text: 1, tag_kinds: 1, last_7_days: 245 }
        );
    }

    #[test]
    fn overview_recounts_shared_ocr_patches_even_if_the_grid_is_unchanged() {
        let now = 1_800_000_000;
        for query in ["", "ready"] {
            let mut snapshot = Rc::new(vec![
                timed_item("a.png", ItemKind::Screenshot, now),
                timed_item("b.png", ItemKind::Screenshot, now),
            ]);
            let mut search = HistorySearch::new(snapshot.clone(), Filter::All, query);
            search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
            assert_eq!(search.overview(now, local_midnight).library.ocr_text, 0);
            let patch = OcrPatch(vec![(0, snapshot[0].clone(), "ready".into()), (1, snapshot[1].clone(), "  ".into())]);
            assert!(search.try_patch_ocr(&mut snapshot, patch));
            let (overview, changed) = search.replace_and_refresh_overview(snapshot, 120, now, local_midnight);
            assert_eq!(changed, !query.is_empty());
            assert_eq!(overview.library.ocr_text, 1);
            assert_eq!(overview.filtered.ocr_text, 1);
            assert_eq!(overview.filtered.total, if query.is_empty() { 2 } else { 1 });
        }
    }

    #[test]
    fn overview_publishing_the_same_snapshot_still_advances_the_range() {
        let today = local_midnight(1_800_000_000).start;
        let mut new = timed_item("new.png", ItemKind::Screenshot, today);
        new.favorite = true;
        let snapshot = Rc::new(vec![new, timed_item("old.png", ItemKind::Screenshot, today - 1)]);
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
        search.set_time_range(HistoryTimeRange::Today, today - 1, local_midnight);
        search.set_all_selected(true);
        let (overview, changed) = search.replace_and_refresh_overview(snapshot.clone(), 120, today, local_midnight);
        assert!(changed);
        assert_eq!(overview.filtered.total, 1);
        assert_eq!(overview.filtered.favorites, 1);
        assert!(search.selected().is_empty());
        assert_eq!(search.get(0), Some(&snapshot[0]));
        assert_eq!(search.replace_and_refresh_overview(snapshot, 120, today + 1, local_midnight), (overview, false));
    }

    #[test]
    fn overview_recent_seven_days_uses_local_date_boundaries() {
        let yesterday = local_midnight(1_800_000_000).start;
        let first = yesterday - 5 * super::super::DAY;
        for hours in [23, 24, 25] {
            let today = yesterday + hours * 3600;
            let now = today + 3600;
            let midnight = |t| {
                if t >= today {
                    HistoryDay { start: today, ..HistoryDay::fixed_offset(yesterday + 86_400, 19_800) }
                } else if t >= yesterday {
                    HistoryDay::fixed_offset(yesterday, 19_800)
                } else {
                    HistoryDay::fixed_offset(t, 19_800)
                }
            };
            let rows = vec![
                timed_item("included-start.png", ItemKind::Screenshot, first),
                timed_item("before-boundary.png", ItemKind::Screenshot, first - 1),
                timed_item("included-now.png", ItemKind::Screenshot, now),
                timed_item("future.png", ItemKind::Screenshot, now + 1),
            ];
            let search = HistorySearch::new(Rc::new(rows), Filter::All, "included");
            let overview = search.overview(now, midnight);
            assert_eq!(overview.library.last_7_days, 2);
            assert_eq!(overview.filtered.last_7_days, 2);
            assert_eq!(overview.filtered.total, 2);
        }
    }

    #[test]
    fn empty_overview_has_zero_scopes_and_cannot_copy() {
        let overview = HistorySearch::default().overview(1_800_000_000, local_midnight);
        assert_eq!(overview, HistoryOverview::default());
        assert!(!overview.can_copy());
    }

    #[test]
    fn time_range_combines_with_type_favorites_tag_and_name_or_ocr_search() {
        let now = 1_800_000_000;
        let mut hit = timed_item("match.png", ItemKind::Screenshot, now);
        hit.favorite = true;
        hit.tags.insert("review".into());
        hit.ocr_text = Some("needle in text".into());
        let mut rows = vec![hit.clone()];
        for name in ["outside.png", "other.lumora", "unstarred.png", "untagged.png", "blank.png", "needle.png"] {
            let mut row = hit.clone();
            row.path = name.into();
            match name {
                "outside.png" => row.created_at = local_midnight(now).start - 6 * 86_400 - 1,
                "other.lumora" => row.kind = ItemKind::Document,
                "unstarred.png" => row.favorite = false,
                "untagged.png" => row.tags.clear(),
                _ => row.ocr_text = None,
            }
            rows.push(row);
        }

        let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "needle");
        search.set_favorites_only(true);
        search.set_tag_filter(Some("review"));
        assert_eq!(search.len(), 3);
        search.set_time_range(HistoryTimeRange::Last7Days, now, local_midnight);
        assert_eq!(search.len(), 2);
        assert_eq!(search.get(1).unwrap().path, PathBuf::from("needle.png"));
        search.set_text_only(true);
        assert_eq!(search.len(), 1);
        assert_eq!(search.get(0).unwrap().path, hit.path);
        search.set_time_range(HistoryTimeRange::All, now, local_midnight);
        assert_eq!(search.len(), 2);
        assert_eq!(search.get(1).unwrap().path, PathBuf::from("outside.png"));
    }

    #[test]
    fn time_range_retains_selected_paths_and_never_reselects_hidden_rows() {
        let now = 1_800_000_000;
        let old = timed_item("old.png", ItemKind::Screenshot, local_midnight(now).start - 1);
        let kept = timed_item("kept.png", ItemKind::Screenshot, now);
        let other = timed_item("other.png", ItemKind::Screenshot, now);
        let rows = vec![old.clone(), kept.clone(), other.clone()];
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
        search.set_selected(0, true);
        search.set_selected(1, true);
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        assert_eq!(search.len(), 2);
        assert_eq!(search.selected(), &HashSet::from([kept.path.clone()]));
        assert!(search.replace_items(Rc::new(vec![other, kept.clone(), old]), 1));
        assert_eq!(search.len(), 2);
        search.set_time_range(HistoryTimeRange::All, now, local_midnight);
        assert_eq!(search.len(), 3);
        assert_eq!(search.selected(), &HashSet::from([kept.path]));
    }

    #[test]
    fn time_range_applies_to_live_ocr_and_advances_at_local_midnight() {
        let now = local_midnight(1_800_000_000).start - 1;
        let mut snapshot = Rc::new(vec![
            timed_item("before.png", ItemKind::Screenshot, now),
            timed_item("after.png", ItemKind::Screenshot, now + 1),
        ]);
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "ready");
        search.set_text_only(true);
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        let patch = OcrPatch(vec![(0, snapshot[0].clone(), "ready".into()), (1, snapshot[1].clone(), "ready".into())]);
        assert!(search.try_patch_ocr(&mut snapshot, patch));
        assert_eq!(search.len(), 1);
        assert_eq!(search.get(0).unwrap().path, snapshot[0].path);
        search.set_all_selected(true);
        assert!(search.set_time_range(HistoryTimeRange::Today, now + 1, local_midnight));
        assert_eq!(search.len(), 1);
        assert_eq!(search.get(0).unwrap().path, snapshot[1].path);
        assert!(search.selected().is_empty());
    }

    #[test]
    fn empty_time_range_can_reset_all_filters_without_reloading_the_snapshot() {
        let now = 1_800_000_000;
        let mut old = timed_item("old.png", ItemKind::Screenshot, local_midnight(now).start - 1);
        old.favorite = true;
        old.tags.insert("review".into());
        old.ocr_text = Some("ready".into());
        let rows = vec![old, timed_item("clip.mov", ItemKind::Recording, now)];
        let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "ready");
        search.set_favorites_only(true);
        search.set_tag_filter(Some("review"));
        search.set_text_only(true);
        assert_eq!(search.len(), 1);
        search.set_all_selected(true);
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        assert!(search.is_empty());
        assert!(search.has_items());
        assert_eq!(search.len(), 0);
        assert!(search.selected().is_empty());
        assert!(search.reset_filters());
        assert_eq!(search.time_range(), HistoryTimeRange::All);
        assert_eq!(search.tag_filter(), None);
        assert!(!search.has_query());
        assert_eq!(search.len(), 2);
        assert!(search.selected().is_empty());
        assert!(!search.reset_filters());

        let mut empty = HistorySearch::default();
        empty.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        assert!(!empty.has_items());
        assert!(empty.reset_filters());
        assert!(empty.is_empty());
    }

    #[test]
    fn ocr_length_counts_trimmed_unicode_scalars_and_recordings_as_no_text() {
        use HistoryOcrLength::*;
        let texts = [
            None,
            Some(String::new()),
            Some("\u{3000} \t\n".into()),
            Some("ignored".repeat(20)),
            Some(" 界\n".into()),
            Some(format!("\t{}\u{3000}", "📷".repeat(100))),
            Some(format!("{} 字", "a".repeat(99))),
            Some(format!("\n{}\t", "图".repeat(101))),
            Some(format!("{}e\u{301}", "a".repeat(99))),
        ];
        let rows: Vec<_> = texts
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                let kind = match i {
                    3 => ItemKind::Recording,
                    5 => ItemKind::Document,
                    _ => ItemKind::Screenshot,
                };
                let mut row = timed_item(&format!("item-{i}"), kind, 100);
                row.ocr_text = text;
                row
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "");
        for (length, range) in [(All, 0..9), (NoText, 0..4), (Short, 4..6), (Long, 6..9)] {
            search.set_ocr_length(length);
            assert!(search.iter().map(|row| row.path.clone()).eq(range.map(|i| PathBuf::from(format!("item-{i}")))));
            let counts = search.quick_filter_counts();
            assert_eq!(counts.ocr_length, [(All, 9), (NoText, 4), (Short, 2), (Long, 3)]);
            assert_eq!(counts.status[0].1, search.len());
            assert_eq!(counts.tag_status[0].1, search.len());
        }
        search.set_ocr_length(NoText);
        assert_eq!(search.status_counts().map(|(_, n)| n), [4, 0, 0, 3]);
        search.set_filter(Filter::Recordings);
        assert_eq!(search.len(), 1);
        assert_eq!(search.quick_filter_counts().ocr_length.map(|(_, n)| n), [1, 1, 0, 0]);
        search.set_no_text(true);
        assert!(search.is_empty());
        assert_eq!(search.quick_filter_counts().ocr_length.map(|(_, n)| n), [0; 4]);
        assert!(search.reset_filters());
        assert_eq!(search.len(), 9);
    }

    #[test]
    fn ocr_length_keeps_the_search_scope_but_counts_recordings_as_no_text() {
        let mut movie = timed_item("clip.mov", ItemKind::Recording, 100);
        movie.ocr_text = Some("review 旧内容".into());
        let mut shot = timed_item("clip.png", ItemKind::Screenshot, 100);
        shot.ocr_text = movie.ocr_text.clone();
        let rows = Rc::new(vec![movie, shot]);
        let mut search = HistorySearch::new(rows.clone(), Filter::All, "");
        search.set_ocr_length(HistoryOcrLength::NoText);

        // Check both a fresh multi-term query and narrowing an existing name match.
        for query in ["review", "clip 旧内容", "clip", "clip review", "旧内容", "CLIP MOV", "missing"] {
            search.set_query(query);
            let movie_matches = query != "missing";
            let movie_count = usize::from(movie_matches);
            let shot_count = usize::from(movie_matches && query != "CLIP MOV");
            let counts = search.quick_filter_counts();
            assert_eq!(counts.ocr_length.map(|(_, n)| n), [movie_count + shot_count, movie_count, shot_count, 0]);
            assert_eq!(search.len(), movie_count, "{query}");
            let stats = search.overview(100, local_midnight).filtered;
            assert_eq!((stats.total, stats.ocr_text), (movie_count, 0));
            assert_eq!(counts.status.map(|(_, n)| n), [movie_count, 0, 0, 0]);
            let matches = matching_items(&rows, Filter::All, query);
            assert!(search.iter().eq(matches.filter(|item| item.kind == ItemKind::Recording)));
        }
    }

    #[test]
    fn ocr_length_counts_keep_the_other_rows_search_date_type_tag_and_checkboxes() {
        let now = 1_800_000_000;
        let mut rows: Vec<_> = (0..10)
            .map(|i| {
                let mut row = timed_item(&format!("plan-{i}.png"), ItemKind::Screenshot, now);
                row.favorite = i != 3;
                if !matches!(i, 4 | 9) {
                    row.tags.insert(if i == 5 { "other" } else { "work" }.into());
                }
                row.ocr_text = match i {
                    1 => Some("界".repeat(101)),
                    2 | 9 => None,
                    4 => Some("PLAN".into()),
                    _ => Some("short".into()),
                };
                row
            })
            .collect();
        rows[0].tags.insert("second".into());
        rows[6].path = "unrelated.png".into();
        rows[7].created_at = local_midnight(now).start - 1;
        rows[8].kind = ItemKind::Document;
        let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "plan");
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        search.set_status(HistoryStatus::Favorites);
        search.set_tag_status(HistoryTagStatus::Tagged);
        search.set_all_selected(true);
        search.set_ocr_length(HistoryOcrLength::Short);
        let check = |s: &HistorySearch, lengths: [usize; 4], status: [usize; 4], tags: [usize; 3]| {
            let counts = s.quick_filter_counts();
            assert_eq!(counts.ocr_length.map(|(_, n)| n), lengths);
            assert_eq!(counts.status.map(|(_, n)| n), status);
            assert_eq!(counts.tag_status.map(|(_, n)| n), tags);
            assert_eq!(s.len(), lengths[2]);
        };
        check(&search, [4, 1, 2, 1], [3, 2, 3, 0], [3, 2, 1]);
        assert!(search.all_selected());
        search.set_tag_filter(Some("work"));
        check(&search, [3, 1, 1, 1], [2, 1, 2, 0], [1, 1, 0]);
        search.set_favorites_only(true);
        check(&search, [3, 1, 1, 1], [1, 1, 1, 0], [1, 1, 0]);
        search.set_untagged_only(true);
        check(&search, [0; 4], [0; 4], [1, 0, 1]);
        search.set_tag_status(HistoryTagStatus::Untagged);
        check(&search, [2, 1, 1, 0], [1, 1, 1, 0], [1, 0, 1]);
        search.set_text_only(true);
        check(&search, [1, 0, 1, 0], [1, 1, 1, 0], [1, 0, 1]);
        search.set_no_text(true);
        check(&search, [1, 1, 0, 0], [0; 4], [0; 3]);
    }

    #[test]
    fn ocr_length_reconciles_backfill_with_a_fresh_search_in_every_segment() {
        for n in [100, 101] {
            for length in HistoryOcrLength::ALL {
                let mut index = pending();
                let mut snapshot = Rc::new(index.items.clone());
                let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
                search.set_ocr_length(length);
                search.set_all_selected(true);
                let mut updates = results(&index);
                updates[0].2 = "字".repeat(n);
                let (_, patch) = index.backfill_ocr_batch(updates, search.can_patch_ocr(&snapshot));
                assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
                let counts = search.quick_filter_counts();
                assert_eq!(
                    counts.ocr_length.map(|(_, total)| total),
                    [3, 2, usize::from(n == 100), usize::from(n == 101)]
                );
                let mut fresh = HistorySearch::new(snapshot.clone(), Filter::All, "");
                fresh.apply_filters(search.filters(), 200, local_midnight);
                assert!(search.iter().eq(fresh.iter()));
                assert_eq!(counts, fresh.quick_filter_counts());
                assert_eq!(
                    search.selected().len(),
                    match length {
                        HistoryOcrLength::All => 3,
                        HistoryOcrLength::NoText => 2,
                        _ => 0,
                    }
                );
            }
        }
    }

    #[test]
    fn tag_status_counts_apply_every_other_condition_and_count_each_capture_once() {
        use HistoryTagStatus::*;
        let now = 1_800_000_000;
        let mut rows: Vec<_> =
            ["plan-a.png", "b.png", "plan-c.png", "plan-d.mov", "plan-e.png", "other.png", "plan-old.png"]
                .into_iter()
                .map(|name| timed_item(name, ItemKind::Screenshot, now))
                .collect();
        rows[0].tags.extend(["work".into(), "Untagged".into()]);
        rows[0].ocr_text = Some("other".into());
        rows[1].ocr_text = Some("PLAN".into());
        rows[2].tags.insert("work".into());
        rows[3].kind = ItemKind::Recording;
        rows[4].ocr_text = Some("  ".into());
        rows[6].created_at = local_midnight(now).start - 1;
        for i in [0, 1, 3, 4, 5, 6] {
            rows[i].favorite = true;
        }
        let mut search = HistorySearch::new(Rc::new(rows), Filter::All, "plan");
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        search.set_status(HistoryStatus::Favorites);
        search.set_all_selected(true);
        for (tag_status, counts, retained) in
            [(All, [5, 4, 2, 2], 4), (Tagged, [2, 1, 1, 1], 1), (Untagged, [3, 3, 1, 1], 0)]
        {
            search.set_tag_status(tag_status);
            let totals = search.quick_filter_counts();
            assert_eq!(totals.tag_status, [(All, 4), (Tagged, 1), (Untagged, 3)]);
            assert_eq!(totals.status.map(|(_, n)| n), counts);
            assert_eq!(search.len(), counts[1]);
            assert_eq!(search.selected().len(), retained);
        }
        search.set_filter(Filter::Screenshots);
        search.set_status(HistoryStatus::WithOcr);
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [2, 1, 1]);
        search.set_text_only(true);
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [1, 0, 1]);
        search.set_text_only(false);
        search.set_status(HistoryStatus::WithoutOcr);
        search.set_favorites_only(true);
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [1, 0, 1]);
        search.set_status(HistoryStatus::All);
        search.set_tag_filter(Some("Untagged"));
        assert!(search.is_empty());
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [1, 1, 0]);
        search.set_tag_status(All);
        assert_eq!(search.len(), 1);
        assert_eq!(search.tag_filter(), Some("Untagged"));
        assert!(search.reset_filters());
        assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), [7, 2, 5]);
    }

    #[test]
    fn ocr_delivery_respects_current_tag_status_and_counts_hidden_candidates() {
        for tag_status in HistoryTagStatus::ALL {
            for status in [HistoryStatus::WithOcr, HistoryStatus::WithoutOcr] {
                let mut index = pending();
                index.items[0].tags.insert("work".into());
                let mut snapshot = Rc::new(index.items.clone());
                let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
                let (_, patch) = index.backfill_ocr_batch(results(&index), search.can_patch_ocr(&snapshot));
                search.set_status(status);
                search.set_tag_status(tag_status);
                search.set_all_selected(true);
                let with_text = status == HistoryStatus::WithOcr;
                let before = if with_text { [0; 3] } else { [2, 1, 1] };
                assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), before);
                assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
                let counts = if with_text { [1, 1, 0] } else { [1, 0, 1] };
                assert_eq!(search.quick_filter_counts().tag_status.map(|(_, n)| n), counts);
                let mut fresh = HistorySearch::new(snapshot.clone(), Filter::All, "");
                fresh.apply_filters(search.filters(), 200, local_midnight);
                assert!(search.iter().eq(fresh.iter()));
                assert_eq!(search.quick_filter_counts(), fresh.quick_filter_counts());
                assert!(!search.selected().contains(&snapshot[0].path));
                assert_eq!(search.selected().len(), if with_text { 0 } else { fresh.len() });
            }
        }
    }

    #[test]
    fn status_counts_use_other_filters_and_keep_filename_and_ocr_matches() {
        use HistoryStatus::*;
        use ItemKind::*;
        let now = 1_800_000_000;
        let mut rows: Vec<_> = [
            ("plan-a.png", Screenshot, true, Some("different text")),
            ("other.lumora", Document, false, Some("my PLAN")),
            ("plan-b.png", Screenshot, true, None),
            ("plan-c.lumora", Document, false, Some(" \n　")),
            ("plan-d.mov", Recording, true, Some("not indexed OCR")),
            ("plan-e.png", Screenshot, false, Some("")),
            ("linked.png", Screenshot, false, None),
            ("unrelated.png", Screenshot, true, Some("unrelated")),
            ("plan-old.png", Screenshot, true, None),
            ("plan-future.png", Screenshot, true, None),
            ("plan-untagged.png", Screenshot, false, Some("other text")),
        ]
        .into_iter()
        .map(|(name, kind, favorite, text)| {
            let mut row = timed_item(name, kind, now);
            row.favorite = favorite;
            row.ocr_text = text.map(str::to_owned);
            row.tags.insert("work".into());
            row
        })
        .collect();
        rows[6].document = Some("plan-linked.lumora".into());
        rows[8].created_at = local_midnight(now).start - 1;
        rows[9].created_at = now + 1;
        rows[10].tags.clear();
        let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::All, "plan");
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        search.set_tag_filter(Some("work"));
        search.set_all_selected(true);
        for (status, positions, checked) in [
            (All, vec![0, 1, 2, 3, 4, 5, 6], 7),
            (Favorites, vec![0, 2, 4], 3),
            (WithOcr, vec![0, 1], 1),
            (WithoutOcr, vec![2, 3, 5, 6], 0),
        ] {
            search.set_status(status);
            assert_eq!(search.status_counts(), [(All, 7), (Favorites, 3), (WithOcr, 2), (WithoutOcr, 4)]);
            assert!(search.iter().eq(positions.iter().map(|&i| &rows[i])));
            let stats = search.overview(now, local_midnight);
            assert_eq!((stats.library.total, stats.filtered.total), (rows.len(), positions.len()));
            assert_eq!(search.selected().len(), checked);
        }
        search.set_status(All);
        assert!(search.selected().is_empty());
        search.set_filter(Filter::Screenshots);
        assert_eq!(search.status_counts().map(|(_, n)| n), [4, 2, 1, 3]);
        search.set_favorites_only(true);
        search.set_status(WithOcr);
        assert_eq!(search.status_counts().map(|(_, n)| n), [2, 2, 1, 1]);
        assert!(search.iter().eq([&rows[0]]));
        search.set_no_text(true);
        assert_eq!(search.status_counts().map(|(_, n)| n), [1, 1, 0, 1]);
        assert!(search.is_empty());
        search.set_status(WithoutOcr);
        assert!(search.iter().eq([&rows[2]]));
        search.set_favorites_only(false);
        search.set_filter(Filter::All);
        search.set_text_only(true);
        assert!(search.is_empty());
        assert_eq!(search.status_counts().map(|(_, n)| n), [1, 0, 1, 0]);
        search.set_text_only(false);
        search.set_untagged_only(true);
        assert_eq!(search.status_counts().map(|(_, n)| n), [1, 0, 1, 0]);
        search.set_status(WithOcr);
        assert!(search.iter().eq([&rows[10]]));
        assert!(search.reset_filters());
        assert_eq!(search.filters(), &HistoryFilters::default());
        assert!(search.iter().eq(&rows));
    }

    #[test]
    fn status_uses_the_filter_at_ocr_delivery_and_recounts_hidden_rows() {
        for status in HistoryStatus::ALL {
            let mut index = pending();
            index.items[1].favorite = true;
            let mut snapshot = Rc::new(index.items.clone());
            let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
            let (_, patch) = index.backfill_ocr_batch(results(&index), search.can_patch_ocr(&snapshot));
            search.set_status(status);
            search.set_all_selected(true);
            let before: Vec<_> = search.iter().map(|row| row.path.clone()).collect();
            assert_eq!(search.status_counts().map(|(_, n)| n), [3, 1, 0, 2]);
            assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
            for (slot, path) in before.iter().enumerate() {
                assert_eq!(&search.get_before_ocr(slot).unwrap().path, path);
            }
            assert_eq!(search.status_counts().map(|(_, n)| n), [3, 1, 1, 1]);
            let mut fresh = HistorySearch::new(snapshot.clone(), Filter::All, "");
            fresh.set_status(status);
            assert!(search.iter().eq(fresh.iter()));
            let retained: HashSet<_> =
                fresh.iter().filter(|item| before.contains(&item.path)).map(|item| item.path.clone()).collect();
            assert_eq!(search.selected(), &retained);
            let (stats, _) = search.replace_and_refresh_overview(snapshot, 120, 200, local_midnight);
            assert_eq!(stats.filtered.total, fresh.len());
            assert_eq!(
                stats.filtered.ocr_text,
                usize::from(matches!(status, HistoryStatus::All | HistoryStatus::WithOcr))
            );
        }
    }

    #[test]
    fn no_text_includes_missing_empty_and_whitespace_ocr_but_never_recordings() {
        let mut rows = sample();
        rows[2].ocr_text = Some("irrelevant transcript".into());
        rows.push(timed_item("pending.png", ItemKind::Screenshot, 123));
        rows[3].document = Some("linked.lumora".into());
        let mut empty = timed_item("empty.png", ItemKind::Screenshot, 123);
        empty.ocr_text = Some(String::new());
        let mut blank = timed_item("blank.lumora", ItemKind::Document, 123);
        blank.ocr_text = Some("\t\n　 ".into());
        rows.extend([empty, blank]);
        rows.push(timed_item("pending.mov", ItemKind::Recording, 123));
        let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::All, "");
        search.set_all_selected(true);
        search.set_no_text(true);
        assert!(search.iter().eq(&rows[3..6]));
        let overview = search.overview(200, local_midnight);
        assert_eq!((overview.library.ocr_text, overview.filtered.ocr_text), (2, 0));
        assert!(search.all_selected());
        search.set_no_text(false);
        assert!(search.iter().eq(&rows));
        assert_eq!(search.selected().len(), 3);
        search.set_text_only(true);
        assert!(search.iter().eq(&rows[..2]));
        search.set_no_text(true);
        assert!(search.filters().no_text && !search.filters().text_only);
        search.set_query("PEND");
        search.set_query("pending LINKED");
        assert!(search.iter().eq([&rows[3]]));
        search.set_query("");
        search.set_filter(Filter::Documents);
        assert!(search.iter().eq([&rows[3], &rows[5]]));
        search.set_filter(Filter::Recordings);
        assert!(search.is_empty());
        search.set_filter(Filter::Screenshots);
        assert!(search.iter().eq(&rows[3..5]));
        search.set_text_only(true);
        assert!(search.filters().text_only && !search.filters().no_text);
        assert!(search.iter().eq([&rows[0]]));
        search.set_text_only(false);
        assert_eq!(search.len(), 3);
    }

    #[test]
    fn no_text_intersects_name_type_time_favorites_and_both_tag_modes() {
        let now = 1_800_000_000;
        let mut hit = timed_item("plan.png", ItemKind::Screenshot, local_midnight(now).start);
        hit.favorite = true;
        hit.tags.insert("review".into());
        let mut rows = vec![hit.clone()];
        for name in ["plan-old.png", "plan-unstarred.png", "plan.lumora", "plan-read.png", "other.png", "plan-new.png"]
        {
            let mut row = hit.clone();
            row.path = name.into();
            match name {
                "plan-old.png" => row.created_at -= 1,
                "plan-unstarred.png" => row.favorite = false,
                "plan.lumora" => row.kind = ItemKind::Document,
                "plan-read.png" => row.ocr_text = Some("plan".into()),
                "plan-new.png" => row.tags.clear(),
                _ => {}
            }
            rows.push(row);
        }
        let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::Screenshots, "PLAN");
        search.set_favorites_only(true);
        search.set_tag_filter(Some("review"));
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        search.set_no_text(true);
        assert!(search.iter().eq([&hit]));
        let stats = search.overview(now, local_midnight);
        assert_eq!((stats.library.total, stats.library.ocr_text), (7, 1));
        assert_eq!(stats.filtered, HistoryStats { total: 1, favorites: 1, tag_kinds: 1, last_7_days: 1, ocr_text: 0 });
        search.set_untagged_only(true);
        assert!(search.iter().eq([&rows[6]]));
        search.set_query("missing");
        assert!(search.is_empty());
        assert!(search.reset_filters());
        assert_eq!(search.filters(), &HistoryFilters::default());
        assert!(search.iter().eq(&rows));
    }

    #[test]
    fn no_text_live_ocr_removes_only_new_text_and_preserves_pre_patch_positions() {
        let mut idx = pending();
        idx.items.extend(["extra.png", "kept.png", "hidden.png"].map(|n| timed_item(n, ItemKind::Screenshot, 123)));
        idx.items[5].tags.insert("hidden".into());
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
        let batch = [(3, "read"), (1, "　 \n"), (5, "hidden"), (0, "also read")]
            .into_iter()
            .map(|(i, text)| (i, snapshot[i].clone(), text.into()))
            .collect();
        let (_, patch) = idx.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        // The user changed filters while recognition was running.
        search.set_untagged_only(true);
        search.set_no_text(true);
        search.set_all_selected(true);
        assert_eq!(search.len(), 4);
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        for (old, position) in [0, 1, 3, 4].into_iter().enumerate() {
            assert_eq!(search.get_before_ocr(old), Some(&snapshot[position]));
        }
        assert!(search.iter().eq([&snapshot[1], &snapshot[4]]));
        assert!(search.all_selected());
        let (stats, changed) = search.replace_and_refresh_overview(snapshot.clone(), 120, 200, local_midnight);
        assert!(changed);
        assert_eq!((stats.filtered.total, stats.filtered.ocr_text, stats.library.ocr_text), (2, 0, 3));
        assert!(!search.replace_items(snapshot.clone(), 120));
        assert_eq!(search.get_before_ocr(0), Some(&snapshot[1]));
        search.set_no_text(false);
        assert_eq!(search.selected(), &HashSet::from([snapshot[1].path.clone(), snapshot[4].path.clone()]));
    }

    #[test]
    fn untagged_means_an_empty_tag_set_even_for_legacy_rows_and_literal_tag_names() {
        let mut rows = sample();
        let mut json = serde_json::to_value(&rows[0]).unwrap();
        assert!(json.get("tags").is_none());
        rows[0] = serde_json::from_value(json.clone()).unwrap();
        json["tags"] = serde_json::json!([]);
        rows[1] = serde_json::from_value(json).unwrap();
        rows[1].path = "empty.png".into();
        rows[2].tags.extend(["Untagged".into(), "无标签".into()]);

        let mut search = HistorySearch::new(Rc::new(rows.clone()), Filter::All, "");
        search.set_all_selected(true);
        search.set_untagged_only(true);
        assert!(search.iter().eq(&rows[..2]));
        assert!(search.all_selected());
        assert_eq!(search.selected().len(), 2);
        search.set_untagged_only(false);
        assert_eq!(search.len(), 3);
        assert_eq!(search.selected().len(), 2);
        assert!(!search.selected().contains(&rows[2].path));

        search.set_untagged_only(true);
        search.set_tag_filter(Some("Untagged"));
        assert!(!search.filters().untagged_only);
        assert!(search.iter().eq([&rows[2]]));
        assert!(search.selected().is_empty());
        search.set_untagged_only(true);
        assert_eq!(search.tag_filter(), None);
        assert!(search.iter().eq(&rows[..2]));
        search.set_tag_filter(None);
        assert_eq!(search.filters(), &HistoryFilters::default());
        assert!(search.iter().eq(&rows));
    }

    #[test]
    fn untagged_combines_with_type_time_favorites_name_and_ocr_until_reset() {
        let now = 1_800_000_000;
        let mut hit = timed_item("plan.png", ItemKind::Screenshot, local_midnight(now).start);
        hit.favorite = true;
        hit.ocr_text = Some("plan ready".into());
        let mut rows = vec![hit.clone()];
        for name in ["plan-old.png", "plan-unstarred.png", "plan.mov", "plan-tagged.png", "plan-name.png", "other.png"]
        {
            let mut row = hit.clone();
            row.path = name.into();
            match name {
                "plan-old.png" => row.created_at -= 1,
                "plan-unstarred.png" => row.favorite = false,
                "plan.mov" => row.kind = ItemKind::Recording,
                "plan-tagged.png" => {
                    row.tags.insert("review".into());
                }
                "plan-name.png" => row.ocr_text = None,
                _ => row.ocr_text = Some("ready".into()),
            }
            rows.push(row);
        }
        let mut search = HistorySearch::new(Rc::new(rows), Filter::Screenshots, "");
        search.set_untagged_only(true);
        search.set_favorites_only(true);
        search.set_time_range(HistoryTimeRange::Today, now, local_midnight);
        assert_eq!(search.len(), 3);
        search.set_query("PLAN");
        assert_eq!(search.len(), 2);
        search.set_text_only(true);
        assert!(search.iter().eq([&hit]));
        let overview = search.overview(now, local_midnight);
        assert_eq!((overview.library.total, overview.library.tag_kinds), (7, 1));
        assert_eq!(
            overview.filtered,
            HistoryStats { total: 1, favorites: 1, ocr_text: 1, tag_kinds: 0, last_7_days: 1 }
        );
        search.set_query("missing");
        assert!(search.is_empty());
        assert!(search.reset_filters());
        assert_eq!(search.filters(), &HistoryFilters::default());
        assert_eq!(search.len(), 7);
    }

    #[test]
    fn untagged_live_ocr_ignores_tagged_insertions() {
        let mut idx = pending();
        idx.items[0].tags.insert("done".into());
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "ready");
        let mut batch = results(&idx);
        batch[1].2 = "ready".into();
        let (_, patch) = idx.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        search.set_text_only(true);
        search.set_untagged_only(true);
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        let (overview, changed) = search.replace_and_refresh_overview(snapshot, 120, 200, local_midnight);
        assert!(changed);
        assert_eq!((overview.library.ocr_text, overview.filtered.ocr_text), (2, 1));
        assert!(search.iter().eq([&idx.items[1]]));
    }

    #[test]
    fn tag_filter_combines_with_favorites_type_name_ocr_and_selection() {
        let mut items = sample();
        items[0].tags = BTreeSet::from(["计划".into(), "Review".into()]);
        items[1].tags.insert("review".into());
        items[2].tags.insert("Review".into());
        items[0].favorite = true;
        items[1].favorite = true;
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        search.set_all_selected(true);
        search.set_tag_filter(Some("Review"));
        assert!(search.selected().is_empty());
        assert!(search.iter().eq([&items[0], &items[2]]));
        search.set_all_selected(true);
        search.set_tag_filter(Some(" Review "));
        assert_eq!(search.selected().len(), 2);
        search.set_filter(Filter::Recordings);
        assert!(search.iter().eq([&items[2]]));
        search.set_filter(Filter::All);
        search.set_favorites_only(true);
        assert!(search.iter().eq([&items[0]]));
        search.set_filter(Filter::Screenshots);
        search.set_query("example need");
        assert!(search.iter().eq([&items[0]]));
        search.set_text_only(true);
        assert!(search.is_empty());
        assert_eq!(search.tag_options(), ["Review", "review", "计划"]);
        search.set_query("need");
        assert!(search.iter().eq([&items[0]]));
        search.set_tag_filter(Some("Rev"));
        assert!(search.is_empty());
        search.set_tag_filter(None);
        assert!(search.iter().eq([&items[0]]));
        search.set_filter(Filter::All);
        assert!(search.iter().eq(&items[..2]));
    }

    #[test]
    fn tag_refresh_updates_visible_labels_and_reconciles_paged_out_selection() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let thumbnail = search.thumbnail_rows(1).next().unwrap().1;
        search.set_all_selected(true);
        for item in &mut items {
            item.tags.insert("All Tags".into());
        }
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.all_selected());
        assert_eq!(search.thumbnail_rows(1).next().unwrap().1, thumbnail);
        search.set_tag_filter(Some("All Tags"));
        search.set_all_selected(true);
        items[1].tags.clear();
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.all_selected());
        assert_eq!(search.selected().len(), 2);
        assert!(!search.selected().contains(&items[1].path));
        items[0].tags.clear();
        items[2].tags.clear();
        assert!(search.replace_items(Rc::new(items), 1));
        assert!(search.selected().is_empty());
        assert!(search.is_empty());
        assert_eq!(search.tag_options(), ["All Tags"]);
        search.set_tag_filter(None);
        assert!(search.tag_options().is_empty());
        assert_eq!(search.len(), 3);
    }

    #[test]
    fn live_ocr_uses_the_current_tag_filter() {
        let mut idx = pending();
        idx.items[1].tags.insert("待审".into());
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "ready");
        let mut batch = results(&idx);
        batch[1].2 = "ready".into();
        let (_, patch) = idx.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        search.set_text_only(true);
        search.set_tag_filter(Some("待审"));
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        assert!(search.replace_items(snapshot.clone(), 2));
        assert!(search.iter().eq([&idx.items[1]]));
        search.set_tag_filter(None);
        assert!(search.iter().eq(&idx.items[..2]));
    }

    #[test]
    fn favorites_combine_with_type_names_ocr_and_selection() {
        let mut items = sample();
        items[0].favorite = true;
        items[2].favorite = true;
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "need");
        search.set_all_selected(true);
        search.set_favorites_only(true);
        assert!(search.selected().is_empty());
        assert!(search.iter().eq([&items[0], &items[2]]));
        search.set_filter(Filter::Recordings);
        assert!(search.iter().eq([&items[2]]));
        search.set_filter(Filter::Screenshots);
        search.set_query("need EXAM");
        assert!(search.iter().eq([&items[0]]));
        search.set_text_only(true);
        assert!(search.is_empty());
        search.set_query("need");
        assert!(search.iter().eq([&items[0]]));
        search.set_all_selected(true);
        items[0].favorite = false;
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.is_empty());
        assert!(search.selected().is_empty());
        search.set_filter(Filter::All);
        assert!(search.is_empty());
        search.set_favorites_only(false);
        assert!(search.iter().eq(&items[..2]));
        search.set_query("");
        assert_eq!(search.len(), 2);
    }

    #[test]
    fn checked_favorites_filter_before_deduplicating_across_pages() {
        let mut items = sample();
        let first = items[0].path.clone();
        items[1].favorite = true; // not checked
        items[2].path = first.clone();
        items[2].favorite = true; // later, starred row for the same capture
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
        assert!(search.selected_paths_with_favorite(true).next().is_none());
        search.set_selected(0, true);
        for favorite in [false, true] {
            assert!(search.selected_paths_with_favorite(favorite).eq([first.as_path()]));
        }
        search.set_filter(Filter::Screenshots);
        search.set_selected(0, true);
        assert!(search.selected_paths_with_favorite(false).eq([first.as_path()]));
        assert!(search.selected_paths_with_favorite(true).next().is_none());
    }

    #[test]
    fn favorite_preview_tracks_checked_paths_beyond_the_reused_page() {
        let mut items = sample();
        items[0].favorite = true;
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        assert_eq!(search.selected_favorite_change(), (true, 0));
        search.set_selected(0, true);
        search.set_selected(2, true); // recording on a later page
        assert_eq!(search.selected_favorite_change(), (true, 1));
        items[2].favorite = true;
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert_eq!(search.selected_favorite_change(), (false, 2));
        items.remove(1);
        search.replace_items(Rc::new(items), 1);
        assert_eq!(search.selected_favorite_change(), (false, 1));
        search.set_filter(Filter::Recordings);
        assert_eq!(search.selected_favorite_change(), (true, 0));
    }

    #[test]
    fn star_change_redraws_a_visible_tile_without_changing_its_thumbnail_or_selection() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let key = search.thumbnail_rows(1).next().unwrap().1;
        search.set_selected(0, true);
        assert!(!search.selected_are_favorite());
        items[0].favorite = true;
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.get(0).unwrap().favorite);
        assert!(search.selected_are_favorite());
        assert!(search.selected().contains(&items[0].path));
        assert_eq!(search.thumbnail_rows(1).next().unwrap().1, key);
        assert!(!search.replace_items(Rc::new(items), 1));
    }

    #[test]
    fn live_ocr_only_inserts_matching_favorites() {
        let mut idx = pending();
        idx.items[1].favorite = true;
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "ready");
        let mut batch = results(&idx);
        batch[1].2 = "ready".into();
        let (_, patch) = idx.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        search.set_favorites_only(true);
        search.set_text_only(true);
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        assert!(search.replace_items(snapshot.clone(), 2));
        assert!(search.iter().eq([&idx.items[1]]));
        search.set_favorites_only(false);
        assert!(search.iter().eq(&idx.items[..2]));
    }

    #[test]
    fn ocr_patch_keeps_storage_selection_and_thumbnails_across_filters() {
        for filter in Filter::ALL {
            let mut idx = pending();
            let mut snapshot = Rc::new(idx.items.clone());
            let mut search = HistorySearch::new(snapshot.clone(), filter, " ");
            search.set_all_selected(true);
            let selected = search.selected().clone();
            let keys = search.thumbnail_rows(3).map(|(_, key)| key).collect::<Vec<_>>();
            let ptr = snapshot.as_ptr();
            let (changed, patch) = idx.backfill_ocr_batch(results(&idx), search.can_patch_ocr(&snapshot));
            assert!(changed);
            assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
            assert!(!search.replace_items(snapshot.clone(), 3));
            assert_eq!(ptr, snapshot.as_ptr());
            assert!(Rc::ptr_eq(&search.items, &snapshot));
            assert_eq!(*snapshot, idx.items);
            assert_eq!(snapshot[0].ocr_text.as_deref(), Some("已完成 ready"));
            assert_eq!(snapshot[1].ocr_text.as_deref(), Some(""));
            assert_eq!(search.selected(), &selected);
            assert!(search.thumbnail_rows(3).map(|(_, key)| key).eq(keys));
            search.set_filter(Filter::All);
            search.set_query("完成 READY");
            assert!(search.iter().eq(&idx.items[..1]));
        }
    }

    #[test]
    fn ocr_patch_uses_the_persisted_unicode_excerpt() {
        let mut idx = pending();
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "");
        let mut batch = results(&idx);
        let expected = "圖".repeat(crate::history::OCR_TEXT_MAX_CHARS);
        batch[0].2 = format!("  {expected}extra");
        let (_, patch) = idx.backfill_ocr_batch(batch, true);
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        assert_eq!(snapshot[0].ocr_text.as_ref(), Some(&expected));
        assert_eq!(*snapshot, idx.items);
        let (changed, patch) = idx.backfill_ocr_batch(results(&idx), true);
        assert!(!changed && patch.is_none());
    }

    #[test]
    fn ocr_patch_rechecks_the_current_query_and_filter() {
        for filter in Filter::ALL {
            for query in ["ready", "例", "计划 完成", "已完成 READY", "example", "needle", ""] {
                let mut idx = pending();
                let mut snapshot = Rc::new(idx.items.clone());
                let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "old query");
                let (_, patch) = idx.backfill_ocr_batch(results(&idx), search.can_patch_ocr(&snapshot));
                search.set_filter(filter);
                search.set_query(query);
                let before = search.len();
                let ptr = snapshot.as_ptr();
                assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
                assert_eq!(snapshot.as_ptr(), ptr);
                assert_eq!(*snapshot, idx.items);
                assert!(search.iter().eq(matching_items(&idx.items, filter, query)));
                assert_eq!(search.replace_items(snapshot.clone(), 1), search.len() != before || search.is_empty());
                search.set_query("");
                assert!(search.iter().eq(matching_items(&idx.items, filter, "")));
            }
        }
    }

    #[test]
    fn ocr_patch_inserts_in_snapshot_order_and_preserves_grid_identity() {
        let mut idx = HistoryIndex::default();
        for name in ["a", "found-b", "c", "d", "found-e", "f"] {
            idx.items.push(HistoryItem::new(name.into(), ItemKind::Screenshot, FileMeta::default()));
        }
        let mut snapshot = Rc::new(idx.items.clone());
        let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "found");
        search.set_all_selected(true);
        let selected = search.selected().clone();
        assert_eq!(search.thumbnail_rows(6).count(), 2);
        // Mix new and existing hits, in an order different from the grid.
        let batch =
            [5, 2, 1, 0, 4, 3].map(|i| (i, snapshot[i].clone(), if i == 3 { "other" } else { "FOUND" }.into())).into();
        let (_, patch) = idx.backfill_ocr_batch(batch, search.can_patch_ocr(&snapshot));
        assert!(search.try_patch_ocr(&mut snapshot, patch.unwrap()));
        assert!(search.iter().eq(matching_items(&idx.items, Filter::All, "found")));
        assert_eq!(search.get_before_ocr(0), Some(&idx.items[1]));
        assert_eq!(search.get_before_ocr(1), Some(&idx.items[4]));
        assert_eq!(search.get_before_ocr(2), None);
        assert!(search.replace_items(snapshot.clone(), 2));
        assert!(!search.replace_items(snapshot.clone(), 2));
        assert_eq!(search.get_before_ocr(0), search.get(0));
        assert_eq!(search.selected(), &selected);
        assert!(!search.all_selected());
        for (item, key) in search.thumbnail_rows(6) {
            assert_eq!(key.as_ref(), item.thumb_key().as_str());
        }
    }

    #[test]
    fn ocr_patch_is_atomic_when_the_window_changes_during_recognition() {
        for case in ["dialog", "weak", "other", "stale", "missing"] {
            let mut idx = pending();
            let mut rows = idx.items.clone();
            if case == "stale" {
                rows[1].modified_at += 1;
            } else if case == "missing" {
                rows.truncate(1);
            }
            let mut snapshot = Rc::new(rows.clone());
            let mut search = HistorySearch::new(snapshot.clone(), Filter::All, "ready");
            let (_, patch) = idx.backfill_ocr_batch(results(&idx), true);
            let pinned = (case == "dialog").then(|| snapshot.clone());
            let weak = (case == "weak").then(|| Rc::downgrade(&snapshot));
            if case == "other" {
                search.replace_items(Rc::new(rows.clone()), 1);
            }
            assert!(!search.try_patch_ocr(&mut snapshot, patch.unwrap()), "{case}");
            assert_eq!(*snapshot, rows);
            assert_eq!(*search.items, rows);
            assert!(search.is_empty());
            search.replace_items(Rc::new(idx.items.clone()), 1);
            assert!(search.iter().eq(&idx.items[..1]));
            drop((pinned, weak));
        }
    }

    #[test]
    fn ocr_batch_falls_back_without_discarding_valid_results() {
        for case in ["revision", "reordered", "replaced", "newer", "deleted", "metadata"] {
            let mut idx = pending();
            let batch = results(&idx);
            match case {
                "reordered" => idx.items.swap(0, 1),
                "replaced" => idx.items[1].size_bytes += 1,
                "newer" => idx.items[1].ocr_text = Some("later".into()),
                "deleted" => {
                    idx.items.remove(1);
                }
                "metadata" => idx.items[0].width_px = Some(42),
                _ => {}
            }
            let mut oracle = idx.clone();
            for (position, item, text) in batch.clone() {
                oracle.backfill_ocr(position, &item, text);
            }
            let (changed, patch) = idx.backfill_ocr_batch(batch, case != "revision");
            assert!(changed && patch.is_none(), "{case}");
            assert_eq!(idx, oracle);
            assert!(!idx.backfill_ocr_batch(Vec::new(), true).0);
        }
    }

    #[test]
    fn selection_is_bounded_by_the_filtered_results() {
        let mut search = HistorySearch::default();
        search.set_all_selected(true);
        assert!(!search.all_selected());
        search.replace_items(Rc::new(sample()), 1);
        search.set_selected(usize::MAX, true);
        assert!(search.selected().is_empty());
        search.set_all_selected(true);
        assert_eq!(search.selected().len(), 3);
        assert!(search.all_selected());
        search.set_selected(2, false);
        assert!(!search.all_selected());
        search.set_selected(2, true);
        search.set_selected(2, true);
        assert!(search.all_selected());
        search.set_query("mov");
        assert!(search.selected().is_empty());
        search.set_selected(0, true);
        assert!(search.selected().contains(&sample()[2].path));
        assert!(search.all_selected());
        search.set_query("MOV ");
        assert!(search.all_selected());
        search.set_filter(Filter::ALL[1]);
        assert!(search.selected().is_empty());
        assert!(search.get(0).is_none());
    }

    #[test]
    fn snapshot_reconciles_selection_even_outside_the_displayed_prefix() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        search.set_selected(1, true);
        let mut items = sample();
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.selected().contains(&search.get(2).unwrap().path));
        items[2].path = "different.lumora".into();
        assert!(!search.replace_items(Rc::new(items), 1));
        assert!(search.selected().is_empty());
        search.set_all_selected(true);
        search.set_all_selected(false);
        assert!(search.selected().is_empty());
    }

    #[test]
    fn thumbnail_rows_preserve_literal_paths_across_directories_and_pages() {
        let paths: Vec<PathBuf> = vec![
            "截图/第一张.png".into(),
            "截图/second.png".into(),
            "截图/第三张.png".into(),
            "截图//second.png".into(),
            "截图/./second.png".into(),
            "截图/sub/second.png".into(),
            "截图2/second.png".into(),
            "second.png".into(),
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                std::ffi::OsStr::from_bytes(b"\xe6\x88\xaa\xe5\x9b\xbe/bad-\xff.png").into()
            },
        ];
        let items = paths
            .into_iter()
            .map(|path| HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: 42, created: 5, modified: 7 }))
            .collect();
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
        for (query, limit) in [("", 2), ("", usize::MAX), ("second", usize::MAX), ("", usize::MAX)] {
            search.set_query(query);
            let actual: Vec<_> = search.thumbnail_rows(limit).map(|(_, key)| key).collect();
            let expected: Vec<_> = search.iter().take(limit).map(|item| Rc::<str>::from(item.thumb_key())).collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn thumbnail_prefix_shrinks_at_character_boundaries_and_shorter_paths() {
        // The first two emoji share three bytes. The last path has no common prefix.
        let paths = ["历史/截图 📷 001.png", "历史/截图 📸 002.png", "历史/截图 ", "历史/", "a.png"];
        let items = paths
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let meta = FileMeta { len: i as u64, created: 0, modified: u64::MAX };
                HistoryItem::new(path.into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let search = HistorySearch::new(Rc::new(items), Filter::All, "");
        let rows: Vec<_> = search.thumbnail_rows(paths.len()).collect();
        assert_eq!(rows.len(), paths.len());
        for ((item, key), (_, again)) in rows.into_iter().zip(search.thumbnail_rows(paths.len())) {
            assert_eq!(key.as_ref(), item.thumb_key());
            assert!(Rc::ptr_eq(&key, &again));
        }
    }

    #[test]
    fn filtering_and_clearing_reuse_keys_including_hidden_rows() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        let original: Vec<_> = search.thumbnail_rows(usize::MAX).map(|(_, key)| key).collect();
        assert!(search.set_query("MOV"));
        let (item, key) = search.thumbnail_rows(1).next().unwrap();
        let index = search.hits[0];
        assert_ne!(index, 0);
        assert!(Rc::ptr_eq(&original[index], &key));
        assert_eq!(key.as_ref(), item.thumb_key());
        assert!(search.set_query(""));
        let restored = search.thumbnail_rows(usize::MAX);
        assert_eq!(restored.len(), original.len());
        for ((_, key), previous) in restored.zip(original) {
            assert!(Rc::ptr_eq(&previous, &key));
        }
    }

    #[test]
    fn sparse_results_reuse_the_overlap_and_stay_within_the_page() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = (0..12)
            .map(|i| {
                let name = if i % 3 == 0 { "截图" } else { "Capture" };
                HistoryItem::new(format!("{name}-{i}.png").into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "");
        let original: Vec<_> = search.thumbnail_rows(4).map(|(_, key)| key).collect();
        assert!(search.set_query("截图"));
        let filtered: Vec<_> = search.thumbnail_rows(4).map(|(_, key)| key).collect();
        assert_eq!(filtered.len(), 4);
        assert!(Rc::ptr_eq(&filtered[0], &original[0]));
        assert!(Rc::ptr_eq(&filtered[1], &original[3]));
        for ((item, key), previous) in search.thumbnail_rows(4).zip(filtered) {
            assert!(Rc::ptr_eq(&previous, &key));
            assert_eq!(key.as_ref(), item.thumb_key());
        }
        // A shorter traversal uses slot 3 for item 3 while the full
        // page needs that same slot for item 9. Recheck it on resume.
        {
            let mut page = search.thumbnail_rows(4);
            let (item, key) = search.thumbnail_rows(2).nth(1).unwrap();
            assert_eq!(key.as_ref(), item.thumb_key());
            let (item, key) = page.nth(3).unwrap();
            assert_eq!(key.as_ref(), item.thumb_key());
        }
        assert!(search.set_query(""));
        for (item, key) in search.thumbnail_rows(4) {
            assert_eq!(key.as_ref(), item.thumb_key());
        }
        assert_eq!(search.thumbnail_keys.borrow().len(), 4);
    }

    #[test]
    fn refining_sparse_results_reuses_packed_keys_across_page_boundaries() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = (0..20)
            .map(|i| {
                let name = match i {
                    1 | 5 | 12 => "截屏",
                    4 | 9 | 10 | 16 | 19 => "截图",
                    _ => "Capture",
                };
                HistoryItem::new(format!("{name}-{i}.png").into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "截");
        for limit in [5, 8] {
            let before: Vec<_> = search.thumbnail_rows(limit).map(|(_, key)| key).collect();
            assert!(search.set_query("截图"));
            let rows = search.thumbnail_rows(5);
            assert_eq!(rows.len(), 5);
            for ((item, key), source) in rows.zip([1, 3, 4, 6, 7]) {
                assert_eq!(key.as_ref(), item.thumb_key());
                if let Some(original) = before.get(source) {
                    assert!(Rc::ptr_eq(original, &key));
                }
            }
            assert_eq!(search.thumbnail_keys.borrow().len(), limit);
            assert!(search.set_query("截"));
        }
    }

    #[test]
    fn backspacing_reuses_packed_keys_even_when_the_page_grows() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = Rc::new(
            (0..24)
                .map(|i| {
                    let name = match i {
                        2 | 4 | 7 | 12 | 13 | 19 | 23 => "截图",
                        1 | 5 | 6 | 17 => "截屏",
                        _ => "Capture",
                    };
                    HistoryItem::new(format!("{name}-{i}.png").into(), ItemKind::Screenshot, meta)
                })
                .collect::<Vec<_>>(),
        );
        // Grow a short page, interrupt a longer traversal, then use a full page.
        for (limit, consumed) in [(3, 3), (7, 3), (7, 7)] {
            let mut search = HistorySearch::new(items.clone(), Filter::All, "截图");
            let before: Vec<_> = search.thumbnail_rows(limit).take(consumed).map(|(_, key)| key).collect();
            assert_eq!(before.len(), consumed);
            assert!(search.set_query("截"));
            let rows = search.thumbnail_rows(7);
            assert_eq!(rows.len(), 7);
            let mut reused = 0;
            for ((item, key), index) in rows.zip([1, 2, 4, 5, 6, 7, 12]) {
                assert!(std::ptr::eq(item, &items[index]));
                assert_eq!(key.as_ref(), item.thumb_key());
                reused += usize::from(before.iter().any(|old| Rc::ptr_eq(old, &key)));
            }
            assert_eq!(reused, consumed.min(4));
            assert_eq!(search.thumbnail_keys.borrow().len(), 7);
        }
    }

    #[test]
    fn clearing_sparse_results_moves_keys_back_to_their_snapshot_indices() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = (0..24)
            .map(|i| {
                let name = if i % 3 == 0 { "截图" } else { "Capture" };
                HistoryItem::new(format!("{name}-{i}.png").into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "截图");
        let before: Vec<_> = search.thumbnail_rows(8).map(|(_, key)| key).collect();
        assert_eq!(before.len(), 8);
        assert!(search.set_query(""));
        let rows = search.thumbnail_rows(8);
        assert_eq!(rows.len(), 8);
        for (i, (item, key)) in rows.enumerate() {
            assert_eq!(key.as_ref(), item.thumb_key());
            if i % 3 == 0 {
                assert!(Rc::ptr_eq(&before[i / 3], &key));
            }
        }
        assert_eq!(search.thumbnail_keys.borrow().len(), 8);
    }

    #[test]
    fn sparse_refinement_skips_pages_and_rechecks_interleaved_slots() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = (0..600)
            .map(|i| {
                let name = match i {
                    3 | 9 | 15 | 579 | 597 => "截图",
                    i if i % 2 == 1 => "截屏",
                    _ => "Capture",
                };
                HistoryItem::new(format!("{name}-{i}.png").into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(items), Filter::All, "截");
        let before: Vec<_> = search.thumbnail_rows(300).map(|(_, key)| key).collect();
        assert!(search.set_query("截图"));
        let mut rows = search.thumbnail_rows(5);
        let (_, first) = rows.next().unwrap();
        assert!(Rc::ptr_eq(&before[1], &first));
        // The shorter traversal writes by item index into the packed page.
        for (item, key) in search.thumbnail_rows(2) {
            assert_eq!(key.as_ref(), item.thumb_key());
        }
        for ((item, key), source) in rows.zip([4, 7, 289, 298]) {
            assert_eq!(key.as_ref(), item.thumb_key());
            if source >= 289 {
                assert!(Rc::ptr_eq(&before[source], &key));
            }
        }
        assert_eq!(search.thumbnail_keys.borrow().len(), 300);
    }

    #[test]
    fn thumbnail_keys_are_lazy_and_follow_snapshot_positions() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        assert!(search.thumbnail_rows(1).next().is_some());
        assert_eq!(search.thumbnail_keys.borrow().len(), 1);
        search.set_query("MOV");
        for (item, key) in search.thumbnail_rows(3) {
            assert_eq!(key.as_ref(), item.thumb_key().as_str());
        }
        assert_eq!(search.thumbnail_keys.borrow().len(), 1);
        let mut next = sample();
        next.reverse();
        next[0].size_bytes += 1;
        search.replace_items(Rc::new(next), 1);
        assert!(search.thumbnail_keys.borrow().is_empty());
        search.set_query("");
        for (item, key) in search.thumbnail_rows(3) {
            assert_eq!(key.as_ref(), item.thumb_key().as_str());
        }
    }

    #[test]
    fn typing_deletion_and_filters_match_a_full_scan() {
        let items = Rc::new(sample());
        let mut search = HistorySearch::default();
        assert!(search.replace_items(items.clone(), 1));
        for filter in Filter::ALL.into_iter().chain([Filter::All]) {
            search.set_filter(filter);
            for q in [
                "",
                "N",
                "need",
                "NEED  ",
                "needl",
                "needle mo",
                "needle MOV",
                "need",
                "need ex",
                "need example",
                "example need",
                "example 计划",
                "计划 i\u{307}st",
                "截图",
                "ΟΜΟΣ",
                "ΟΜΟΣΑ",
                "ομος",
                "zz",
                "zz a",
                " ",
            ] {
                search.set_query(q);
                assert!(search.iter().eq(matching_items(&items, filter, q)), "{filter:?} {q:?}");
                assert_eq!(search.has_query(), !q.trim().is_empty());
                for found in search.iter() {
                    assert!(items.iter().any(|item| std::ptr::eq(item, found)));
                }
            }
        }
        search.set_query("need");
        for filter in Filter::ALL {
            search.set_filter(filter);
            assert!(search.iter().eq(matching_items(&items, filter, "need")));
        }
    }

    #[test]
    fn unchanged_results_can_reuse_cells_but_empty_messages_must_update() {
        let mut search = HistorySearch::new(Rc::new(sample()), Filter::All, "");
        assert!(!search.set_query("need"));
        assert!(search.set_query("needl"));
        assert!(!search.set_query("needle"));
        assert!(!search.set_query("  NEEDLE "));
        assert!(search.set_query("needle missing"));
        assert!(!search.set_query("needle missing more"));
        assert!(search.set_query(""));
        let mut empty = HistorySearch::default();
        assert!(empty.set_query("abc"));
        assert!(empty.set_query(""));
    }

    #[test]
    fn refresh_keeps_only_unchanged_cells_and_replaces_offscreen_results() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        items[0].ocr_text = Some("updated".into());
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert!(search.iter().eq(items.iter()));
        search.set_query("updated");
        assert_eq!(search.iter().len(), 1);
        items[0].ocr_text = None;
        items[1].ocr_text = Some("updated".into());
        assert!(search.replace_items(Rc::new(items.clone()), 1));
        assert_eq!(search.iter().next(), Some(&items[1]));
        items[1].ocr_text = None;
        assert!(search.replace_items(Rc::new(items), 1));
        assert_eq!(search.iter().len(), 0);
        assert!(search.has_items());
        assert!(search.replace_items(Rc::default(), 1));
        assert!(!search.has_items());
    }

    #[test]
    fn refresh_reuses_the_visible_page_across_front_insertions_and_removals() {
        let items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let keys: Vec<_> = search.thumbnail_rows(3).map(|(_, k)| k).collect();
        let mut next = items.clone();
        let mut new = next[0].clone();
        new.path = "新截图.png".into();
        next.insert(0, new);
        assert!(search.replace_items(Rc::new(next), 3));
        assert_eq!(search.thumbnail_keys.borrow().len(), 3);
        let inserted: Vec<_> = search.thumbnail_rows(3).map(|(_, k)| k).collect();
        assert!(Rc::ptr_eq(&inserted[1], &keys[0]));
        assert!(Rc::ptr_eq(&inserted[2], &keys[1]));
        assert!(search.replace_items(Rc::new(items.clone()), 3));
        for (i, (item, key)) in search.thumbnail_rows(3).enumerate() {
            assert_eq!(key.as_ref(), item.thumb_key());
            assert_eq!(Rc::ptr_eq(&key, &keys[i]), i < 2);
        }
        let mut shorter = items;
        shorter.pop();
        assert!(search.replace_items(Rc::new(shorter), 2));
        for ((_, key), old) in search.thumbnail_rows(2).zip(keys) {
            assert!(Rc::ptr_eq(&key, &old));
        }
    }

    #[test]
    fn equal_length_refresh_reuses_the_cached_overlap_in_both_directions() {
        // The timestamp takes priority over the directory, then paths break ties.
        let items: Vec<_> = (0..16)
            .map(|i| {
                let meta = FileMeta { len: 32, created: 100 - i / 4, modified: 124 };
                HistoryItem::new(format!("{}/截图-{i:02}.png", meta.created).into(), ItemKind::Screenshot, meta)
            })
            .collect();
        for shift in 1..=8 {
            for (from, to) in [(0, shift), (shift, 0)] {
                let before = Rc::new(items[from..from + 8].to_vec());
                let after = Rc::new(items[to..to + 8].to_vec());
                for (cached, limit) in [(8, 8), (8, 3), (3, 8), (8, 1), (8, 0)] {
                    let mut search = HistorySearch::new(before.clone(), Filter::All, "");
                    let old: Vec<_> = search.thumbnail_rows(cached).map(|(_, k)| k).collect();
                    assert_eq!(search.replace_items(after.clone(), limit), limit > 0);
                    assert!(search.thumbnail_keys.borrow().len() <= cached.min(limit));
                    for (row, (item, key)) in search.thumbnail_rows(limit).enumerate() {
                        assert_eq!(item, &after[row]);
                        assert_eq!(key.as_ref(), item.thumb_key());
                        let expected = (to + row).checked_sub(from).filter(|&i| i < cached && row < cached);
                        assert_eq!(old.iter().position(|k| Rc::ptr_eq(k, &key)), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn equal_length_refresh_reuses_a_shifted_prefix_and_the_stationary_tail() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let capture = |i| HistoryItem::new(format!("dir/{i}.png").into(), ItemKind::Screenshot, meta);
        let without_first = Rc::new((1..=8).map(capture).collect::<Vec<_>>());
        for gap in 1..=8 {
            let without_gap = Rc::new((0..=8).filter(|&i| i != gap).map(capture).collect::<Vec<_>>());
            for (before, after) in [(&without_first, &without_gap), (&without_gap, &without_first)] {
                for (cached, limit) in [(8, 8), (8, 5), (5, 8)] {
                    let mut search = HistorySearch::new(before.clone(), Filter::All, "");
                    let old: Vec<_> = search.thumbnail_rows(cached).map(|(_, k)| k).collect();
                    assert!(search.replace_items(after.clone(), limit));
                    for (row, (item, key)) in search.thumbnail_rows(limit).enumerate() {
                        assert_eq!(item, &after[row]);
                        assert_eq!(key.as_ref(), item.thumb_key());
                        let source = before[..cached].iter().position(|a| a == item).filter(|_| row < cached);
                        assert_eq!(old.iter().position(|k| Rc::ptr_eq(k, &key)), source);
                    }
                }
            }
        }
    }

    #[test]
    fn equal_length_refresh_rechecks_filtered_partial_slots_and_literal_paths() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let capture = |i| HistoryItem::new(format!("dir/show-{i}.png").into(), ItemKind::Screenshot, meta);
        let mut before: Vec<_> = (1..=7).map(capture).collect();
        before.insert(0, HistoryItem::new("dir/hidden.png".into(), ItemKind::Screenshot, meta));
        let mut after: Vec<_> = (0..7).map(capture).collect();
        after[2].path = "dir//show-2.png".into();
        after[3].size_bytes += 1;
        after[4].modified_at += 1;
        let mut search = HistorySearch::new(Rc::new(before), Filter::All, "show");
        let old: Vec<_> = search.thumbnail_rows(7).take(5).map(|(_, k)| k).collect();
        assert!(search.replace_items(Rc::new(after), 7));
        for (row, (item, key)) in search.thumbnail_rows(7).enumerate() {
            assert_eq!(key.as_ref(), item.thumb_key());
            assert_eq!(old.iter().any(|k| Rc::ptr_eq(k, &key)), matches!(row, 1 | 5));
        }
    }

    #[test]
    fn refresh_reuses_visible_survivors_across_insertions() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let capture = |i| HistoryItem::new(format!("截图-{i:02}.png").into(), ItemKind::Screenshot, meta);
        let items = Rc::new((0..8).map(|i| capture(2 * i + 1)).collect::<Vec<_>>());
        // Insert in any combination of gaps, including both ends.
        for mask in 1..1 << (items.len() + 1) {
            let after =
                Rc::new((0..=16).filter(|i| i % 2 == 1 || mask & (1 << (i / 2)) != 0).map(capture).collect::<Vec<_>>());
            for (cached, limit) in [(8, 8), (8, 4), (4, 8)] {
                let mut search = HistorySearch::new(items.clone(), Filter::All, "");
                let old: Vec<_> = search.thumbnail_rows(cached).map(|(_, k)| k).collect();
                assert!(search.replace_items(after.clone(), limit));
                let count = cached.min(limit);
                assert!(search.thumbnail_keys.borrow().len() <= count);
                for (row, (item, key)) in search.thumbnail_rows(limit).enumerate() {
                    assert_eq!(item, &after[row]);
                    assert_eq!(key.as_ref(), item.thumb_key());
                    if row < count && after.len() - items.len() < count {
                        if let Some(i) = items.iter().position(|old| old.path == item.path) {
                            assert!(Rc::ptr_eq(&key, &old[i]), "mask={mask} cached={cached} limit={limit} row={row}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn insertion_rechecks_partial_and_filtered_slots_before_reuse() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let capture = |path: &str| HistoryItem::new(path.into(), ItemKind::Screenshot, meta);
        let items: Vec<_> = [
            "dir/show-a",
            "hidden",
            "dir/show-b",
            "dir/show-c",
            "dir/show-d",
            "dir/show-e",
            "dir/show-f",
            "dir/show-g",
        ]
        .into_iter()
        .map(capture)
        .collect();
        let mut after = items.clone();
        after.insert(2, capture("dir/show-new"));
        after[3].path = "dir//show-b".into();
        after[4].size_bytes += 1;
        after[5].modified_at += 1;
        for query in ["show", ""] {
            let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, query);
            let old: Vec<_> = search.thumbnail_rows(7).take(5).map(|(_, k)| k).collect();
            assert_eq!(old.len(), 5);
            search.set_query("show");
            assert_eq!(search.len(), 7);
            assert!(search.replace_items(Rc::new(after.clone()), 7));
            assert_eq!(search.len(), 8);
            let rows = search.thumbnail_rows(7);
            assert_eq!(rows.len(), 7);
            for (row, (item, key)) in rows.enumerate() {
                assert_eq!(key.as_ref(), item.thumb_key());
                if row == 0 {
                    assert!(Rc::ptr_eq(&old[0], &key));
                } else if row == 5 && query == "show" {
                    assert!(Rc::ptr_eq(&old[4], &key));
                } else {
                    assert!(!old.iter().any(|k| Rc::ptr_eq(k, &key)));
                }
            }
        }
    }

    #[test]
    fn refresh_reuses_every_cached_survivor_for_all_deletion_patterns() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let items = Rc::new(
            (0..8)
                .map(|i| HistoryItem::new(format!("截图-{i}.png").into(), ItemKind::Screenshot, meta))
                .collect::<Vec<_>>(),
        );
        for mask in 1..1 << items.len() {
            let survivors: Vec<_> = (0..items.len()).filter(|i| mask & (1 << i) == 0).collect();
            let after = Rc::new(survivors.iter().map(|&i| items[i].clone()).collect::<Vec<_>>());
            for (cached, limit) in [(5, 5), (8, 3), (3, 8)] {
                let mut search = HistorySearch::new(items.clone(), Filter::All, "");
                let old: Vec<_> = search.thumbnail_rows(cached).map(|(_, k)| k).collect();
                assert!(search.replace_items(after.clone(), limit));
                assert!(search.thumbnail_keys.borrow().len() <= cached.min(limit).min(after.len()));
                assert_eq!(search.thumbnail_rows(limit).len(), survivors.len().min(limit));
                for ((item, key), &i) in search.thumbnail_rows(limit).zip(&survivors) {
                    assert_eq!(item, &items[i]);
                    assert_eq!(key.as_ref(), item.thumb_key());
                    if i < cached {
                        assert!(Rc::ptr_eq(&key, &old[i]), "mask={mask} cached={cached} limit={limit} i={i}");
                    }
                }
            }
        }
    }

    #[test]
    fn deletion_rechecks_filtered_slots_and_changed_files_after_compaction() {
        let mut items = sample();
        for path in ["discard.png", "a/b.png", "changed.png", "last.png"] {
            let mut extra = items[0].clone();
            extra.path = path.into();
            items.push(extra);
        }
        let mut after = items.clone();
        after.remove(3);
        after[3].path = "a//b.png".into();
        after[4].modified_at += 1;
        for filter in [Filter::All, Filter::Screenshots] {
            let mut search = HistorySearch::new(Rc::new(items.clone()), filter, "");
            let old: Vec<_> = search.thumbnail_rows(items.len()).map(|(_, k)| k).collect();
            // Exercise both hidden snapshot slots and keys packed by result row.
            search.set_filter(Filter::Screenshots);
            assert!(search.replace_items(Rc::new(after.clone()), 4));
            assert_eq!(search.len(), 4);
            for (row, (item, key)) in search.thumbnail_rows(4).enumerate() {
                assert_eq!(key.as_ref(), item.thumb_key());
                match row {
                    0 => assert!(Rc::ptr_eq(&old[0], &key)),
                    1 | 2 => assert!(!old.iter().any(|k| Rc::ptr_eq(k, &key))),
                    _ => assert!(Rc::ptr_eq(old.last().unwrap(), &key)),
                }
            }
        }
    }

    #[test]
    fn refresh_checks_literal_paths_size_and_time_before_retagging() {
        for change in 0..3 {
            let mut items = sample();
            items[0].path = "a/b.png".into();
            let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
            let keys: Vec<_> = search.thumbnail_rows(3).map(|(_, key)| key).collect();
            match change {
                0 => items[0].path = "a//b.png".into(),
                1 => items[0].size_bytes += 1,
                _ => items[0].modified_at += 1,
            }
            items[1].created_at += 1;
            assert!(search.replace_items(Rc::new(items), 3));
            for (i, (item, key)) in search.thumbnail_rows(3).enumerate() {
                assert_eq!(key.as_ref(), item.thumb_key());
                assert_eq!(Rc::ptr_eq(&key, &keys[i]), i != 0);
            }
        }
    }

    #[test]
    fn refresh_keeps_partial_pages_lazy_and_rechecks_offscreen_items() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let first = search.thumbnail_rows(3).next().unwrap().1;
        items[2].modified_at += 1;
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        assert_eq!(search.thumbnail_keys.borrow().len(), 1);
        assert!(Rc::ptr_eq(&first, &search.thumbnail_rows(1).next().unwrap().1));
        let old: Vec<_> = search.thumbnail_rows(3).map(|(_, key)| key).collect();
        items.swap(1, 2);
        assert!(!search.replace_items(Rc::new(items), 1));
        for (i, (item, key)) in search.thumbnail_rows(3).enumerate() {
            assert_eq!(key.as_ref(), item.thumb_key());
            assert_eq!(Rc::ptr_eq(&old[i], &key), i == 0);
        }
        assert!(search.replace_items(Rc::default(), 3));
        assert!(search.thumbnail_keys.borrow().is_empty());
    }

    #[test]
    fn filtered_refresh_keeps_snapshot_keys_except_for_changed_files() {
        let meta = FileMeta { len: 32, created: 123, modified: 124 };
        let mut items: Vec<_> = (0..18)
            .map(|i| {
                let name = if i % 3 == 2 { "截图" } else { "Capture" };
                HistoryItem::new(format!("dir/{name}-{i:02}.png").into(), ItemKind::Screenshot, meta)
            })
            .collect();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let loaded: Vec<_> = search.thumbnail_rows(items.len()).map(|(_, k)| k).collect();
        assert!(search.set_query("截图"));
        let old: Vec<_> = search.thumbnail_rows(6).map(|(_, k)| k).collect();
        assert!(old.iter().enumerate().all(|(row, k)| Rc::ptr_eq(k, &loaded[row * 3 + 2])));
        items[5].modified_at += 1;
        items[8].size_bytes += 1;
        items[11].path = "dir//截图-11.png".into();
        items.remove(0); // A hidden deletion changes every snapshot index.
        assert!(search.replace_items(Rc::new(items), 6));
        assert_eq!(search.thumbnail_keys.borrow().len(), 6);
        for (row, (item, key)) in search.thumbnail_rows(6).enumerate() {
            assert_eq!(key.as_ref(), item.thumb_key());
            assert_eq!(Rc::ptr_eq(&old[row], &key), matches!(row, 0 | 4 | 5));
        }
    }

    #[test]
    fn unchanged_filtered_refresh_retags_only_matching_slots() {
        let mut items = sample();
        let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
        let keys: Vec<_> = search.thumbnail_rows(3).map(|(_, key)| key).collect();
        assert!(search.set_query("MOV"));
        // The cached row zero still belongs to an unrelated, hidden image.
        items.remove(0);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        let (_, movie) = search.thumbnail_rows(1).next().unwrap();
        assert_eq!(movie.as_ref(), items[1].thumb_key());
        assert!(Rc::ptr_eq(&movie, &keys[2]));
        items.remove(0);
        assert!(!search.replace_items(Rc::new(items.clone()), 1));
        let (_, again) = search.thumbnail_rows(1).next().unwrap();
        assert!(Rc::ptr_eq(&again, &movie));
        assert!(search.set_query(""));
        assert_eq!(search.thumbnail_rows(1).next().unwrap().1.as_ref(), items[0].thumb_key());
    }

    #[test]
    fn refresh_invalidates_changed_keys_labels_and_actions() {
        let items = sample();
        for change in 0..8 {
            let mut search = HistorySearch::new(Rc::new(items.clone()), Filter::All, "");
            let mut next = items.clone();
            let a = &mut next[0];
            match change {
                0 => a.modified_at += 1,
                1 => a.size_bytes += 1,
                2 => a.created_at += 1,
                3 => a.path = "./ExAmPle.png".into(),
                4 => a.document = None,
                5 => a.kind = ItemKind::Recording,
                6 => {
                    a.width_px = Some(20);
                    a.height_px = Some(30);
                }
                _ => {
                    next.pop();
                }
            }
            assert!(search.replace_items(Rc::new(next), 1), "{change}");
        }
    }

    // Every resident slot must be reachable exactly once in its own chain.
    fn assert_index<T>(cache: &ThumbnailCache<T>) {
        let mut seen = vec![false; cache.slots.len()];
        for (bucket, &head) in cache.buckets.iter().enumerate() {
            let mut i = head;
            while i != ThumbnailCache::<T>::END {
                assert!(!seen[i], "duplicate or cyclic link at {i}");
                seen[i] = true;
                let slot = &cache.slots[i];
                assert_eq!(ThumbnailCache::<T>::bucket(slot.key.as_bytes()), bucket);
                i = slot.next_in_bucket;
            }
        }
        assert!(seen.into_iter().all(|present| present));
    }

    #[test]
    fn colliding_stems_keep_full_key_identity_during_replacement_and_eviction() {
        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        // Repeating a four-byte word makes the two folded halves cancel.
        let keys: Vec<_> = (0..cap + 2).map(|i| format!("{i:04x}").repeat(4)).collect();
        assert!(keys.iter().all(|key| ThumbnailCache::<usize>::bucket(key.as_bytes()) == 0));
        assert_eq!(cache.get(&keys[0]), None);
        assert!(cache.buckets.is_empty());
        for (i, key) in keys[..cap].iter().enumerate() {
            cache.insert_borrowed(key, i);
        }
        assert_index(&cache);

        // Move the chain tail to most recent, then evict an interior link.
        cache.insert(keys[0].clone(), cap + 2);
        cache.insert_borrowed(&keys[cap], cap);
        assert_index(&cache);
        assert_eq!(cache.get(&keys[1]), None);
        for (i, key) in keys.iter().enumerate().take(cap).skip(2) {
            assert_eq!(cache.get(key), Some(&i));
        }
        assert_eq!(cache.get(&keys[0]), Some(&(cap + 2)));

        // The most recently inserted key is now oldest in LRU order.
        cache.insert(keys[cap + 1].clone(), cap + 1);
        assert_index(&cache);
        assert_eq!(cache.get(&keys[cap]), None);
        assert_eq!(cache.get(&keys[cap + 1]), Some(&(cap + 1)));
        assert_eq!(cache.slots.len(), cap);
    }

    #[test]
    fn recency_matches_a_queue_across_hits_misses_and_replacements() {
        use std::collections::VecDeque;

        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        let mut expected = VecDeque::new();
        let keys: Vec<_> = (0..cap * 2).map(|i| format!("{i:016x}")).collect();
        let mut state = 42_u32;
        for step in 0..cap * 12 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let i = if step < cap { step } else { (state >> 8) as usize % keys.len() };
            let old = expected.iter().position(|&(id, _)| id == i).and_then(|pos| expected.remove(pos));
            if step >= cap && step % 3 == 0 {
                assert_eq!(cache.get(&keys[i]), old.as_ref().map(|(_, image)| image));
                if let Some(hit) = old {
                    expected.push_back(hit);
                }
            } else {
                if step % 2 == 0 {
                    cache.insert_borrowed(&keys[i], step);
                } else {
                    cache.insert(keys[i].clone(), step);
                }
                expected.push_back((i, step));
                if expected.len() > cap {
                    expected.pop_front();
                }
            }
            assert_eq!(cache.slots.len(), expected.len());
            if step % 97 == 0 || step + 1 == cap * 12 {
                assert_index(&cache);
                let mut slot = cache.oldest;
                for &(id, image) in &expected {
                    let entry = &cache.slots[slot];
                    assert_eq!(entry.key.as_bytes(), keys[id].as_bytes());
                    assert_eq!(cache.find(entry.key.as_bytes()), Ok(slot));
                    assert_eq!(entry.image, image);
                    assert_eq!(cache.slots[entry.next].prev, slot);
                    slot = entry.next;
                }
                assert_eq!(slot, cache.oldest);
            }
        }
    }

    #[test]
    fn borrowed_keys_survive_request_reuse_and_replace_owned_entries() {
        let mut cache = ThumbnailCache::default();
        let keys = ["", "缩略图1234567", "0123456789abcdef", "0123456789abcdef0", "a\0b"];
        let mut request = String::new();
        for (i, key) in keys.iter().enumerate() {
            request.clear();
            request.push_str(key);
            cache.insert_borrowed(&request, i);
        }
        drop(request);
        for (i, key) in keys.iter().enumerate().rev() {
            assert_eq!(cache.get(key), Some(&i));
            cache.insert((*key).to_owned(), i + 10);
            assert_eq!(cache.get(key), Some(&(i + 10)));
            cache.insert_borrowed(key, i + 20);
            assert_eq!(cache.get(key), Some(&(i + 20)));
        }
        assert_eq!(cache.slots.len(), keys.len());
        assert_index(&cache);
    }

    #[test]
    fn eviction_handles_inline_and_variable_length_keys_in_the_same_slot() {
        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        let keys = ["缩略图1234567", "", "0123456789abcdef", "0123456789abcdef0", "0123456789abcde"];
        assert_eq!(keys[0].len(), 16);
        for (round, key) in keys.iter().enumerate() {
            cache.insert((*key).into(), round);
            assert_eq!(cache.get(key), Some(&round));
            if round > 0 {
                assert_eq!(cache.get(keys[round - 1]), None);
            }
            for i in 1..cap {
                cache.insert(format!("{round}/{i}"), i);
            }
            assert_eq!(cache.slots.len(), cap);
            assert_index(&cache);
            assert_eq!(cache.slots[cache.oldest].key.as_bytes(), key.as_bytes());
        }
    }

    #[test]
    fn replacing_a_full_page_does_not_allocate_the_next_one() {
        let mut cache = ThumbnailCache::default();
        for i in 0..120 {
            cache.insert(format!("{i:016x}"), i);
        }
        let reserved = (cache.slots.capacity(), cache.buckets.capacity());
        cache.insert(format!("{:016x}", 0), 120);
        assert_eq!((cache.slots.capacity(), cache.buckets.capacity()), reserved);
        assert_eq!(cache.get("0000000000000000"), Some(&120));
    }

    #[test]
    fn replacing_and_evicting_release_only_the_displaced_image() {
        let mut cache = ThumbnailCache::default();
        let old = Rc::new(0);
        let replacement = Rc::new(1);
        cache.insert("first".into(), old.clone());
        assert_eq!(cache.get("first"), Some(&old));
        cache.insert("first".into(), replacement.clone());
        assert_eq!(Rc::strong_count(&old), 1);
        for i in 1..ThumbnailCache::<Rc<usize>>::CAPACITY {
            cache.insert(i.to_string(), Rc::new(i));
        }
        assert_eq!(Rc::strong_count(&replacement), 2);
        cache.insert("new".into(), Rc::new(2));
        assert_eq!(Rc::strong_count(&replacement), 1);
        assert_eq!(cache.get("first"), None);
    }

    #[test]
    fn overflow_preserves_the_revisited_page_and_evicts_only_the_oldest() {
        let mut cache = ThumbnailCache::default();
        let cap = ThumbnailCache::<usize>::CAPACITY;
        for i in 0..cap {
            cache.insert(i.to_string(), i);
        }
        for i in 0..120 {
            assert_eq!(cache.get(&i.to_string()), Some(&i));
        }
        for i in cap..cap + 120 {
            cache.insert(i.to_string(), i);
        }
        assert_eq!(cache.slots.len(), cap);
        for i in 0..cap + 120 {
            assert_eq!(cache.get(&i.to_string()), (!(120..240).contains(&i)).then_some(&i));
        }
        cache.insert("0".to_owned(), cap);
        assert_eq!(cache.get("0"), Some(&cap));
        assert_eq!(cache.slots.len(), cap);
    }
}
