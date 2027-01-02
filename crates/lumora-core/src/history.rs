//! Capture history: an index of past screenshots, recordings and `.lumora`
//! documents, browsed in the history window (⌥⇧H).
//!
//! The history view merges a save-folder scan ([`scan_folder`]) with
//! `~/Library/Application Support/Lumora/history.json` ([`HistoryIndex`]),
//! which remembers what a scan can't cheaply recompute: dimensions, captures
//! saved under an older file-name template or another folder, and OCR text
//! recognised on this Mac (for search). Favorites and tags live only in this index.
//! A corrupt or newer-schema file is moved aside before rebuilding.
//!
//! Which files count as Lumora's: every `.lumora` document; a PNG with a
//! `.lumora` sibling or whose name matches the file-name template; a movie
//! with a Lumora sidecar (click log, steps, transcript) or a matching name.
//! Other images on the Desktop are never listed.
//!
//! Deleting from history only ever moves files to the Trash; this module
//! just says which files belong to an item ([`HistoryItem::files`]) and which
//! items and files a cleanup would move ([`HistorySettings::cleanup_preview`]).

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::i18n::Msg;

pub mod albums;
pub mod annotation;
pub mod archive;
pub mod audit;
pub use archive::{ArchiveError, ArchivePlan, ArchiveRules};
pub mod backup;
mod browse;
mod calendar;
pub use calendar::{CalendarDay, HistoryDate, HistoryMonth};
mod checked_edit;
mod cleanup;
pub mod collage;
mod details;
pub mod duplicates;
pub mod inbox;
pub mod integrity;
pub mod long_image;
pub mod mask;
pub mod metadata;
pub use integrity::{
    IntegrityError, IntegrityIssue, IntegrityKind, IntegrityPlan, IntegrityRepairReport, IntegrityReport,
    IntegritySeverity, RepairAction,
};
pub mod rename;
pub use rename::{RenameEntry, RenameError, RenamePlan, RenameUndo};
mod markdown;
pub mod ocr_entities;
pub mod ocr_hits;
pub mod ocr_replace;
pub mod ocr_review;
pub mod ocr_table;
pub mod ocr_translation;
mod organize;
pub mod palette;
pub mod projects;
mod query;
pub use query::SearchSnippet;
mod saved_filters;
mod statistics;
pub use statistics::LibraryStatistics;
pub mod tag_rules;
mod text;
mod thumbnails;
pub mod timeline;
pub mod watermark;
pub use browse::{
    HistoryDay, HistoryFilterCounts, HistoryOcrLength, HistoryOverview, HistorySearch, HistorySort, HistoryStats,
    HistoryStatus, HistoryTagStatus, HistoryTimeRange, TagChange, ThumbnailCache,
};
pub use cleanup::CleanupPreview;
pub use details::{HistoryDetails, HistoryDetailsEdit};
pub use markdown::{
    ocr_markdown, ocr_markdown_copy, ocr_markdown_export, CheckedOcr, FavoriteList, FilteredOcrList, NotePreview,
    OcrMarkdown, SelectedOcrList, SelectedPaths, TaggedNotes,
};
pub use organize::CheckedTagRemoval;
pub use saved_filters::{FilterNameError, HistoryFilters, SavedHistoryFilter, SavedHistoryFilters};
pub use thumbnails::{visit_thumbnails, write_thumbnail};

/// Current `history.json` schema.
pub const SCHEMA_VERSION: u32 = 1;
/// The index file inside the support folder.
pub const INDEX_FILE_NAME: &str = "history.json";
/// Cached thumbnails inside the support folder.
pub const THUMBNAIL_DIR_NAME: &str = "Thumbnails";
/// Longest side of a cached thumbnail, in pixels.
pub const THUMB_MAX_PX: u32 = 480;
/// OCR text kept per item (characters); longer text is cut.
pub const OCR_TEXT_MAX_CHARS: usize = 20_000;
/// Take a prefix at a UTF-8 boundary. Most captures fit even in bytes.
fn ocr_excerpt(text: &str) -> &str {
    let text = text.trim();
    if text.len() > OCR_TEXT_MAX_CHARS {
        if let Some((end, _)) = text.char_indices().nth(OCR_TEXT_MAX_CHARS) {
            return &text[..end];
        }
    }
    text
}

/// Seconds per day.
const DAY: u64 = 24 * 60 * 60;

/// `~/Library/Application Support/Lumora`.
pub fn support_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Lumora")
}

/// `~/Library/Application Support/Lumora/history.json`.
pub fn index_path(home: &Path) -> PathBuf {
    support_dir(home).join(INDEX_FILE_NAME)
}

/// `~/Library/Application Support/Lumora/Thumbnails`.
pub fn thumbnail_dir(home: &Path) -> PathBuf {
    support_dir(home).join(THUMBNAIL_DIR_NAME)
}

// -- items ----------------------------------------------------------------------

/// What a history item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A PNG (maybe with an editable `.lumora` beside it).
    Screenshot,
    /// An MP4 / MOV recording.
    Recording,
    /// A `.lumora` document whose PNG is gone.
    Document,
}

/// FileMeta rounds times to seconds. An atomic replacement can have the
/// same length and timestamps but a different file number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    modified: std::time::SystemTime,
    len: u64,
}

impl SourceFile {
    pub fn of(path: &Path) -> Option<Self> {
        Self::from_metadata(&std::fs::metadata(path).ok()?)
    }

    pub(crate) fn from_metadata(meta: &std::fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            #[cfg(unix)]
            device: meta.dev(),
            #[cfg(unix)]
            inode: meta.ino(),
            modified: meta.modified().ok()?,
            len: meta.len(),
        })
    }

    fn modified_seconds(self) -> u64 {
        self.modified.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }
}

/// A reviewed path must still name a regular file. Following a link to a
/// moved original would give the old identity even after the path changed.
fn regular_file_identity(path: &Path) -> Option<SourceFile> {
    SourceFile::from_metadata(&std::fs::symlink_metadata(path).ok()?)
}

/// Only the window explicitly chosen for this capture. Never infer a
/// source from the frontmost application or a screenshot's directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSource {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub window_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    image: Option<SourceFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document: Option<SourceFile>,
}

impl CaptureSource {
    pub fn from_window(app: String, window_title: String) -> Option<Self> {
        (!app.trim().is_empty() || !window_title.trim().is_empty()).then_some(Self {
            app,
            window_title,
            image: None,
            document: None,
        })
    }

    /// Bind the title to the finished PNG before dispatching the index update.
    pub fn for_image(self, path: &Path) -> Option<Self> {
        Some(self.for_image_file(SourceFile::of(path)?))
    }

    /// Share the saved file observation with the editor's pending OCR.
    pub fn for_image_file(mut self, file: SourceFile) -> Self {
        self.image = Some(file);
        self
    }
}

/// One past capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    /// The primary file: the PNG, the movie, or an orphaned `.lumora`.
    pub path: PathBuf,
    pub kind: ItemKind,
    /// Original path for merge conflict detection only. Never open this path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<PathBuf>,
    /// The editable `.lumora` next to a screenshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<PathBuf>,
    /// Unix seconds (UTC).
    pub created_at: u64,
    /// Unix seconds of the primary file's last change (detects edits).
    #[serde(default)]
    pub modified_at: u64,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_px: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_px: Option<u32>,
    /// Archived items retain their files and metadata outside the main list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    /// Explicit user preference, independent of edits, OCR and retention.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Literal tag names, kept unique and in a stable display order.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tags: BTreeSet<String>,
    /// Manual memberships follow the capture through renames and rescans.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub project_ids: BTreeSet<u64>,
    /// User-entered history metadata, independent of source titles and file names.
    #[serde(default, skip_serializing_if = "HistoryDetails::is_empty")]
    pub details: HistoryDetails,
    /// Per-capture drawing defaults for the next mark when reopened from History.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation_template: Option<crate::annotate::AnnotationTemplate>,
    /// Optional window metadata, absent from older indexes and area captures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<CaptureSource>,
    /// Primary file at the time of indexing, even for captures without a window.
    /// A pending OCR request carries this identity before it has any text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_identity: Option<SourceFile>,
    /// Text recognised on this Mac; `Some("")` = looked, found none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
}

impl HistoryItem {
    fn cmp_newest_first(&self, other: &Self) -> std::cmp::Ordering {
        other.created_at.cmp(&self.created_at).then_with(|| self.path.cmp(&other.path))
    }

    /// A bare item for `path` of `kind` with `meta`.
    pub fn new(path: PathBuf, kind: ItemKind, meta: FileMeta) -> Self {
        HistoryItem {
            file_identity: Self::identity_for(&path, kind),
            path,
            kind,
            document: None,
            restored_from: None,
            created_at: meta.created,
            modified_at: meta.modified,
            size_bytes: meta.len,
            width_px: None,
            height_px: None,
            favorite: false,
            archived: false,
            tags: BTreeSet::new(),
            project_ids: BTreeSet::new(),
            details: HistoryDetails::default(),
            annotation_template: None,
            source: None,
            ocr_text: None,
        }
    }

    fn identity_for(path: &Path, kind: ItemKind) -> Option<SourceFile> {
        if kind == ItemKind::Recording {
            return None;
        }
        SourceFile::of(path)
    }

    fn file_on_disk(&self) -> Option<SourceFile> {
        Self::identity_for(&self.path, self.kind)
    }

    /// A scan can finish after another file has taken over the same path.
    /// Never rebind already recognised text to that replacement.
    fn refresh_identity(&mut self, file: Option<SourceFile>) {
        if self.file_identity != file {
            self.ocr_text = None;
            self.file_identity = file;
            if let Some(file) = file {
                self.size_bytes = file.len;
                self.modified_at = file.modified_seconds();
            }
        }
    }

    fn inherit_preferences(&mut self, previous: &Self) {
        self.favorite |= previous.favorite;
        self.archived = previous.archived;
        self.restored_from.clone_from(&previous.restored_from);
        self.tags.extend(previous.tags.iter().cloned());
        self.project_ids.clone_from(&previous.project_ids);
        self.details.clone_from(&previous.details);
        self.annotation_template = previous.annotation_template;
    }

    /// A saved title is valid only for the file it was recorded against.
    /// Check both during indexing and when exporting an older snapshot.
    fn current_source(&self, file: Option<SourceFile>) -> Option<&CaptureSource> {
        let source = self.source.as_ref()?;
        let expected = match self.kind {
            ItemKind::Screenshot => source.image,
            ItemKind::Document => source.document,
            ItemKind::Recording => return None,
        };
        (expected == file).then_some(source)
    }

    /// Keep both identities across primary file changes. A different PNG
    /// must not claim the title simply by appearing next to the document.
    fn verify_source(&mut self, file: Option<SourceFile>) {
        if self.current_source(file).is_none() {
            self.source = None;
        } else if self.kind == ItemKind::Screenshot {
            if let Some(source) = &mut self.source {
                source.document = self.document.as_deref().and_then(SourceFile::of);
            }
        }
    }

    /// A linked document can become the primary file, or regain its PNG.
    /// This relationship is independent of same-path cache reuse.
    fn inherit_from_counterpart(&mut self, previous: &Self) {
        self.inherit_preferences(previous);
        if self.source.is_none()
            && matches!(
                (previous.kind, self.kind),
                (ItemKind::Screenshot, ItemKind::Document) | (ItemKind::Document, ItemKind::Screenshot)
            )
            && self.editable_document().is_some()
            && self.editable_document() == previous.editable_document()
        {
            self.source.clone_from(&previous.source);
        }
    }

    /// Check the incoming file before carry_cache restores the first-seen time.
    /// A path, or a birth time rounded to seconds, alone cannot identify a capture.
    fn matches_capture(&self, meta: FileMeta) -> bool {
        self.created_at != 0
            && self.created_at == meta.created
            && self.modified_at == meta.modified
            && self.size_bytes == meta.len
    }

    fn set_tag(&mut self, name: &str, present: bool) -> bool {
        if present {
            self.tags.insert(name.to_owned())
        } else {
            self.tags.remove(name)
        }
    }

    /// The file name shown under the thumbnail.
    pub fn file_name(&self) -> String {
        self.file_name_lossy().into_owned()
    }

    /// Borrow UTF-8 names while building a tile and its accessibility labels.
    pub fn file_name_lossy(&self) -> Cow<'_, str> {
        self.path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default()
    }

    /// Pixel dimensions, when known.
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        Some((self.width_px?, self.height_px?))
    }

    /// The `.lumora` to reopen in the editor (preferred over the PNG).
    pub fn editable_document(&self) -> Option<&Path> {
        match self.kind {
            ItemKind::Document => Some(&self.path),
            _ => self.document.as_deref(),
        }
    }

    /// Whether the editor can open it at all (screenshots and documents).
    pub fn is_editable(&self) -> bool {
        self.kind != ItemKind::Recording
    }

    /// Every path that belongs to this item, primary file first: the
    /// `.lumora` sibling, and a recording's click log, tutorial steps,
    /// tutorial images and transcript. Callers check which exist.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut out = vec![self.path.clone()];
        out.extend(self.document.iter().cloned());
        if self.kind == ItemKind::Recording {
            out.extend(recording_sidecars(&self.path));
        }
        out
    }

    /// Whether the item passes `filter` and matches the AND/OR `query`
    /// (case-insensitive) in names, titles, notes, tags or recognised text. Use
    /// [`matching_items`] to search a whole snapshot.
    pub fn matches(&self, filter: Filter, query: &str) -> bool {
        !self.archived && filter.accepts(self) && query::Query::parse(query).matches(self, false)
    }

    // Use the same identity as the indexed snapshot. A search must never
    // read the live window or probe the file system while the user types.
    fn metadata_contains(&self, term: &str) -> bool {
        let contains = |value: &str| value.contains(term) || value.to_lowercase().contains(term);
        contains(&self.details.title)
            || contains(&self.details.note)
            || self.current_source(self.file_identity).is_some_and(|source| contains(&source.window_title))
            || self.tags.iter().any(|tag| contains(tag))
    }

    fn contains_terms(&self, terms: &[String]) -> bool {
        if terms.is_empty() {
            return true;
        }
        // A single term needs each name at most once. Skip both on an
        // immediate OCR hit, and the document when the primary name matches.
        if let [term] = terms {
            let in_metadata = || {
                name_contains(&self.path, term)
                    || self.document.as_deref().is_some_and(|doc| name_contains(doc, term))
                    || self.metadata_contains(term)
            };
            let Some(text) = self.ocr_text.as_deref() else { return in_metadata() };
            if !term.is_ascii() {
                return text.contains(term) || in_metadata() || non_ascii_ocr_fallback(text, term);
            }
            if term.len() <= ASCII_SCAN_LIMIT {
                return starts_with_ascii(text.as_bytes(), term.as_bytes())
                    || in_metadata()
                    || ascii_ocr_after_start(text, term, &mut None);
            }
            return in_metadata() || lowercase_ocr(text).contains(term);
        }
        let name = SearchName::new(&self.path);
        let document = self.document.as_deref().map(SearchName::new);
        let mut lowered = None;
        // The last term is the one being extended during typing. Check it
        // before doing work for earlier, often broader, terms.
        terms.iter().rev().all(|t| {
            name.contains(t)
                || document.as_ref().is_some_and(|doc| doc.contains(t))
                || self.metadata_contains(t)
                || self.ocr_text.as_deref().is_some_and(|text| ocr_contains(text, t, &mut lowered))
        })
    }

    /// Thumbnail cache key: changes whenever the file does.
    pub fn thumb_key(&self) -> String {
        thumb_key(&self.path, self.size_bytes, self.modified_at)
    }

    /// Whether OCR could still add searchable text (images not yet read).
    pub fn wants_ocr(&self) -> bool {
        self.kind != ItemKind::Recording && self.ocr_text.is_none()
    }
}

/// A recording's sidecars: click log, tutorial steps, tutorial images
/// folder and transcript.
pub fn recording_sidecars(movie: &Path) -> [PathBuf; 4] {
    [
        crate::click_log::sidecar_path(movie),
        crate::tutorial::sidecar_path(movie),
        crate::tutorial::image_dir(movie),
        crate::transcript::sidecar_path(movie),
    ]
}

/// Lower-cased, whitespace-separated search terms.
pub fn query_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// Filter a history snapshot in input order, parsing the query once per search.
pub fn matching_items<'a>(
    items: &'a [HistoryItem],
    filter: Filter,
    query: &str,
) -> impl Iterator<Item = &'a HistoryItem> {
    let terms = query::Query::parse(query);
    items.iter().filter(move |item| !item.archived && filter.accepts(item) && terms.matches(item, false))
}

fn search_file_name(path: &Path) -> &std::ffi::OsStr {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        // Only '/' separates Unix components, even in a non-UTF-8 path.
        // Let Path resolve trailing separators, '.' and '..' as usual.
        let bytes = path.as_os_str().as_bytes();
        let last = bytes.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if !matches!(last, b"" | b"." | b"..") {
            return std::ffi::OsStr::from_bytes(last);
        }
    }
    path.file_name().unwrap_or_default()
}

// Bound byte comparisons on imported names, OCR prefixes and pasted queries.
const ASCII_SCAN_LIMIT: usize = 64;

fn short_ascii_name(name: &std::ffi::OsStr) -> Option<&[u8]> {
    let bytes = name.as_encoded_bytes();
    (bytes.len() <= ASCII_SCAN_LIMIT && bytes.is_ascii()).then_some(bytes)
}

// For one term we can test the borrowed name directly.
fn name_contains(path: &Path, term: &str) -> bool {
    let name = search_file_name(path);
    if let Some(bytes) = short_ascii_name(name) {
        ascii_name_contains(bytes, term.as_bytes())
    } else {
        name.to_string_lossy().to_lowercase().contains(term)
    }
}

fn ascii_name_contains(bytes: &[u8], needle: &[u8]) -> bool {
    if let [byte] = needle {
        return contains_ascii_byte(bytes, *byte);
    }
    starts_with_ascii(bytes, needle) || contains_ascii_after_start(bytes, needle)
}

// Query terms are already lowercased. Only letters have a second spelling.
fn contains_ascii_byte(bytes: &[u8], byte: u8) -> bool {
    bytes.contains(&byte) || (byte.is_ascii_alphabetic() && bytes.contains(&byte.to_ascii_uppercase()))
}

// File names are short and commonly ASCII. Borrow their bytes without
// allocating a lowercase String or decoding a valid ASCII name twice.
enum SearchName<'a> {
    Ascii(&'a [u8]),
    Lower(String),
}

impl<'a> SearchName<'a> {
    fn new(path: &'a Path) -> Self {
        let name = search_file_name(path);
        if let Some(bytes) = short_ascii_name(name) {
            Self::Ascii(bytes)
        } else {
            Self::Lower(name.to_string_lossy().to_lowercase())
        }
    }

    fn contains(&self, term: &str) -> bool {
        match self {
            Self::Lower(name) => name.contains(term),
            Self::Ascii(name) => ascii_name_contains(name, term.as_bytes()),
        }
    }
}

// At least one side is ASCII. Try the common prefix as a single comparison.
fn starts_with_ascii(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.get(..needle.len()).is_some_and(|head| head.eq_ignore_ascii_case(needle))
}

fn contains_ascii_after_start(bytes: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else { return false };
    // The bit test also pairs punctuation. Verify the entire candidate.
    first.is_ascii()
        && bytes
            .windows(needle.len())
            .skip(1)
            .any(|w| (w[0] | 0x20) == (first | 0x20) && w.eq_ignore_ascii_case(needle))
}

// E3..E9 lead U+3000..U+9FFF, which all lowercase to themselves.
fn needs_unicode_case(b: u8) -> bool {
    b >= 0xc0 && !(0xe3..=0xe9).contains(&b)
}

// For an ASCII match, the ends must occur at the right distance. The
// bit mask also folds some punctuation, so a positive still needs a check.
fn may_contain_ascii(text: &str, needle: &[u8]) -> bool {
    let bytes = text.as_bytes();
    let distance = needle.len() - 1;
    let first = needle[0] | 0x20;
    let last = needle[distance] | 0x20;
    let possible = bytes
        .iter()
        .zip(bytes.iter().skip(distance))
        .fold(false, |found, (&x, &y)| found | (((x | 0x20) == first) & ((y | 0x20) == last)));

    possible || unicode_may_match_ascii(text, needle)
}

// Only two non-ASCII scalars lowercase into ASCII (checked in tests).
// İ adds a combining dot after i, so only a final i can match it.
// Look across the entire text, including the suffix omitted by zip.
fn unicode_may_match_ascii(text: &str, needle: &[u8]) -> bool {
    (needle.ends_with(b"i") && text.contains('İ')) || (needle.contains(&b'k') && text.contains('K'))
}

fn ocr_contains(text: &str, term: &str, lowered: &mut Option<String>) -> bool {
    if let Some(lower) = lowered {
        return lower.contains(term);
    }
    if term.is_ascii() {
        if term.len() <= ASCII_SCAN_LIMIT {
            return starts_with_ascii(text.as_bytes(), term.as_bytes()) || ascii_ocr_after_start(text, term, lowered);
        }
    } else if text.contains(term) {
        // A literal occurrence of a lowercased term survives lowercasing.
        return true;
    }
    lowered.get_or_insert_with(|| lowercase_ocr(text)).contains(term)
}

// The nonempty, lowercased ASCII term is at most ASCII_SCAN_LIMIT bytes.
fn ascii_ocr_after_start(text: &str, term: &str, lowered: &mut Option<String>) -> bool {
    let bytes = text.as_bytes();
    let needle = term.as_bytes();
    if let [byte] = needle {
        // For one byte the two Unicode exceptions are exact matches too.
        return contains_ascii_byte(bytes, *byte) || unicode_may_match_ascii(text, needle);
    }
    if !may_contain_ascii(text, needle) {
        return false;
    }
    // A suffix outside the prefix window is also cheap to verify directly.
    // Compare bytes since the window can cut through a UTF-8 character.
    if (bytes.len() > ASCII_SCAN_LIMIT && bytes[bytes.len() - needle.len()..].eq_ignore_ascii_case(needle))
        || contains_ascii_after_start(&bytes[..bytes.len().min(ASCII_SCAN_LIMIT)], needle)
    {
        return true;
    }
    lowered.get_or_insert_with(|| lowercase_ocr(text)).contains(term)
}

// After a literal miss, changing ASCII letters cannot create a match
// for a term without any. Check for other case mappings before allocating.
fn non_ascii_ocr_fallback(text: &str, term: &str) -> bool {
    if !term.as_bytes().iter().any(u8::is_ascii_alphabetic)
        && !text.as_bytes().iter().fold(false, |other, &b| other | needs_unicode_case(b))
    {
        return false;
    }
    lowercase_ocr(text).contains(term)
}

fn lowercase_ocr(text: &str) -> String {
    // Find the span of blocks needing full Unicode casing. The bitwise
    // reduction lets the compiler check multiple bytes at a time.
    const BLOCK: usize = 64;
    let bytes = text.as_bytes();
    let mut blocks = bytes
        .chunks(BLOCK)
        .enumerate()
        .filter(|(_, block)| block.iter().fold(false, |other, &b| other | needs_unicode_case(b)));
    let Some((first, head)) = blocks.next() else {
        return text.to_ascii_lowercase();
    };
    let (last, tail) = blocks.next_back().unwrap_or((first, head));

    // Each retained block has at least one such lead. Expand from those
    // leads to spaces to keep UTF-8 and Greek final-sigma context intact.
    let left = first * BLOCK + head.iter().position(|&b| needs_unicode_case(b)).unwrap();
    let right = last * BLOCK + tail.iter().rposition(|&b| needs_unicode_case(b)).unwrap();
    let start = bytes[..left].iter().rposition(|&b| b == b' ').map_or(0, |i| i + 1);
    let end = bytes[right..].iter().position(|&b| b == b' ').map_or(bytes.len(), |i| right + i);
    if start == 0 && end == bytes.len() {
        return text.to_lowercase();
    }
    let middle = text[start..end].to_lowercase();
    let mut lower = String::with_capacity(text.len() - (end - start) + middle.len());
    lower.push_str(&text[..start]);
    lower.push_str(&middle);
    lower.push_str(&text[end..]);
    lower.make_ascii_lowercase();
    lower
}

const THUMB_SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn thumb_hash(start: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(start, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Thumbnail cache file stem for a file at `path` with `len` bytes, last
/// modified at `modified` (FNV-1a 64, hex).
pub fn thumb_key(path: &Path, len: u64, modified: u64) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    let hash = if bytes.is_ascii() {
        thumb_hash(THUMB_SEED, bytes)
    } else {
        thumb_hash(THUMB_SEED, path.to_string_lossy().as_bytes())
    };
    finish_thumb_key(hash, len, modified)
}

// Materialise the disk String or the shared grid key directly from the same
// ASCII bytes, so a grid rebuild never needs an intermediate String here.
fn finish_thumb_key<K: for<'a> From<&'a str>>(path_hash: u64, len: u64, modified: u64) -> K {
    let h = thumb_hash(path_hash, &[0]);
    let h = thumb_hash(h, &len.to_le_bytes());
    let h = thumb_hash(h, &modified.to_le_bytes());
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut key = [0; 16];
    for (pair, byte) in key.chunks_exact_mut(2).zip(h.to_be_bytes()) {
        pair[0] = HEX[(byte >> 4) as usize];
        pair[1] = HEX[(byte & 15) as usize];
    }
    K::from(std::str::from_utf8(&key).unwrap())
}

/// Delete cached thumbnails (`<key>.png` in `dir`) whose key is not in
/// `live`; returns how many were removed. Only `.png` files with a 16-hex
/// stem are touched, so nothing else that ends up in the folder is lost.
pub fn prune_thumbnails(dir: &Path, live: &HashSet<String>) -> usize {
    let Ok(read) = std::fs::read_dir(dir) else { return 0 };
    let mut removed = 0;
    for e in read.flatten() {
        let p = e.path();
        let is_png = p.extension().is_some_and(|x| x == "png");
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
        let is_key = stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit());
        if is_png && is_key && !live.contains(stem) && std::fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The type filter above the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    All,
    Screenshots,
    Recordings,
    /// Anything with an editable `.lumora`.
    Documents,
}

impl Filter {
    pub const ALL: [Filter; 4] = [Filter::All, Filter::Screenshots, Filter::Recordings, Filter::Documents];

    pub fn msg(self) -> Msg {
        match self {
            Filter::All => Msg::HistoryFilterAll,
            Filter::Screenshots => Msg::HistoryFilterScreenshots,
            Filter::Recordings => Msg::HistoryFilterRecordings,
            Filter::Documents => Msg::HistoryFilterDocuments,
        }
    }

    pub fn accepts(self, item: &HistoryItem) -> bool {
        match self {
            Filter::All => true,
            Filter::Screenshots => item.kind == ItemKind::Screenshot,
            Filter::Recordings => item.kind == ItemKind::Recording,
            Filter::Documents => item.editable_document().is_some(),
        }
    }
}

// -- retention --------------------------------------------------------------------

/// How long history keeps captures. Anything but `KeepAll` only *offers* to
/// move older captures to the Trash, with confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Retention {
    #[default]
    #[serde(rename = "all")]
    KeepAll,
    #[serde(rename = "30d")]
    Days30,
    #[serde(rename = "90d")]
    Days90,
    #[serde(rename = "180d")]
    Days180,
}

impl Retention {
    pub const ALL: [Retention; 4] = [Self::KeepAll, Self::Days30, Self::Days90, Self::Days180];

    pub fn days(self) -> Option<u64> {
        match self {
            Retention::KeepAll => None,
            Retention::Days30 => Some(30),
            Retention::Days90 => Some(90),
            Retention::Days180 => Some(180),
        }
    }

    // Only timestamps strictly before this instant expire.
    fn cutoff(self, now: u64) -> Option<u64> {
        self.days().map(|days| now.saturating_sub(days * DAY))
    }

    pub fn msg(self) -> Msg {
        match self {
            Retention::KeepAll => Msg::HistoryKeepAll,
            Retention::Days30 => Msg::HistoryKeep30,
            Retention::Days90 => Msg::HistoryKeep90,
            Retention::Days180 => Msg::HistoryKeep180,
        }
    }
}

/// `[history]` in `settings.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    pub retention: Retention,
    pub protect_favorites: bool,
    pub protect_tagged: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self { retention: Retention::KeepAll, protect_favorites: true, protect_tagged: true }
    }
}

/// Age-only count for a newest-first snapshot (see [`HistoryIndex::sort`]).
/// For cleanup, use [`HistorySettings::cleanup_count_sorted`] to honor protections.
pub fn expired_count_sorted(items: &[HistoryItem], now: u64, retention: Retention) -> usize {
    let Some(cutoff) = retention.cutoff(now) else { return 0 };
    items.len() - items.partition_point(|i| i.created_at >= cutoff)
}

/// Items older than `retention` allows at `now` (unix seconds), in any order.
pub fn expired(items: &[HistoryItem], now: u64, retention: Retention) -> Vec<&HistoryItem> {
    let Some(cutoff) = retention.cutoff(now) else { return Vec::new() };
    items.iter().filter(|i| i.created_at < cutoff).collect()
}

// Most captures have distinct names in the same directory. On Unix a
// different suffix rules out a match unless a trailing slash or '/.' hides
// the final component.
fn primary_matcher(path: &Path) -> impl Fn(&HistoryItem) -> bool + '_ {
    // On Unix, equal paths may differ by redundant separators and "."
    // components. A plain spelling already has the minimum possible length.
    #[cfg(unix)]
    fn plain(bytes: &[u8]) -> bool {
        bytes.split(|&b| b == b'/').skip(1).all(|part| !matches!(part, b"" | b"."))
    }
    #[cfg(unix)]
    let (name, raw, compact) = {
        let raw = path.as_os_str().as_encoded_bytes();
        (path.file_name().unwrap_or_default().as_encoded_bytes(), raw, plain(raw))
    };
    move |item| {
        #[cfg(unix)]
        {
            let bytes = item.path.as_os_str().as_encoded_bytes();
            if compact && bytes.len() <= raw.len() {
                return bytes == raw;
            }
            if let Some(prefix) = bytes.strip_suffix(name) {
                // A longer spelling of a compact path needs an alias.
                // The matched filename cannot contain one, so only scan
                // the directory, excluding its separator. A path without
                // a filename (e.g. "..") still needs the complete check.
                if compact {
                    let dir = if name.is_empty() { bytes } else { prefix.strip_suffix(b"/").unwrap_or(prefix) };
                    if plain(dir) {
                        return false;
                    }
                }
            } else if !matches!(bytes.last(), Some(b'/' | b'.')) {
                return false;
            }
        }
        item.path == path
    }
}

/// Borrow the first row with this primary path, ignoring sidecars.
pub fn find_primary<'a>(items: &'a [HistoryItem], path: &Path) -> Option<&'a HistoryItem> {
    // Avoid preparing a scan for the newest capture. Include it in the
    // fallback scan too, since a different spelling can be the same Path.
    let first = items.first()?;
    if first.path.as_os_str() == path.as_os_str() {
        return Some(first);
    }
    let matches = primary_matcher(path);
    items.iter().find(|item| matches(item))
}

// On Unix, index requests by bytes from a single path component.
// A key only narrows the search. Full path equality decides every match.
// Use standard Path collections elsewhere or when the indexes collide.
#[cfg(unix)]
struct SuffixIndex<'a> {
    paths: &'a [PathBuf],
    window: PathWindow,
    mask: u64,
    shift: u32,
    heads: Vec<u32>,
    entries: Vec<SuffixEntry>,
}

#[cfg(unix)]
enum PathWindow {
    Filename,
    // Mixed names with colliding tails. Locate the parent in each path.
    Parent,
    // Skip a common filename ending, measured in bytes.
    BeforeEnding(usize),
    // Skip the filename, directories of verified lengths and a common
    // ending of the target directory, working from the leaf up.
    Folder { name_len: usize, shared: Box<[usize]>, skip: usize },
    // Record how to cross varying and shared directories, including aliases.
    Ancestor { name_len: usize, levels: Box<[FolderStep]>, skip: usize },
}

#[cfg(unix)]
enum FolderCollision {
    Normal,
    TryAncestor,
    Stop,
}

#[cfg(unix)]
#[derive(Clone, Copy)]
enum FolderStep {
    Fixed(usize),
    Variable,
}

#[cfg(unix)]
impl FolderStep {
    fn varying(dirs: &[&Path]) -> Option<Self> {
        let (first, rest) = dirs.split_first()?;
        let len = search_file_name(first).len();
        Some(if rest.iter().all(|dir| search_file_name(dir).len() == len) { Self::Fixed(len) } else { Self::Variable })
    }

    #[inline]
    fn ascend<'p>(&self, path: &'p Path) -> Option<&'p Path> {
        match self {
            Self::Fixed(len) => SuffixIndex::above(path, *len),
            Self::Variable => Some(SuffixIndex::parent(path)),
        }
    }
}

#[cfg(unix)]
struct SuffixEntry {
    key: u64,
    slot: u32,
    next: u32,
}

#[cfg(unix)]
impl<'a> SuffixIndex<'a> {
    const MAX_DEPTH: usize = 8;
    // Try at most eight varying folders, including the initial collision.
    const MAX_ANCESTOR_RETRIES: usize = 7;

    fn new(paths: &'a [PathBuf]) -> Option<Self> {
        let (window, width) = Self::window(paths.iter())?;
        if matches!(window, PathWindow::Folder { .. }) {
            return Self::build(paths, window, width, FolderCollision::TryAncestor);
        }
        Self::from_window(paths, window, width)
    }

    // A folder containing a fixed filename (and possibly a shared subtree)
    // can be checked in one pass over the selection. Restrict the shortcut
    // to literal suffixes and keys entirely inside the varying directory.
    fn export_folder(paths: &HashSet<PathBuf>) -> Option<(PathWindow, usize)> {
        // For small sets the ordinary component scan is cheap.
        if paths.len() < EXPORT_FOLDER_MIN {
            return None;
        }
        let mut iter = paths.iter().map(|p| p.as_os_str().as_encoded_bytes());
        let first = iter.next()?;
        let mut parts = first.rsplit(|&b| b == b'/');
        let mut second = iter.next()?.rsplit(|&b| b == b'/');
        let file = parts.next()?;
        if matches!(file, b"" | b"." | b"..") || file != second.next()? {
            return None;
        }
        let mut shared = Vec::new();
        let mut tail = file.len() + 1;
        for part in parts {
            if matches!(part, b"" | b"." | b"..") {
                return None;
            }
            let other = second.next()?;
            if part == other {
                shared.push(part.len());
                tail += part.len() + 1;
                continue;
            }
            // Let the general window handle long shared endings.
            if part.last_chunk::<8>().is_some_and(|end| other.ends_with(end)) {
                return None;
            }
            let suffix = &first[first.len() - tail..];
            let mut width = part.len().min(other.len()).min(8);
            for path in iter {
                let dir = path.strip_suffix(suffix)?;
                // Only the last 'width' bytes matter. Shorter folders
                // shrink the window for every request.
                let key = &dir[dir.len().saturating_sub(width)..];
                width = key.rsplit(|&b| b == b'/').next()?.len();
            }
            // This also excludes a trailing slash or "/." before the
            // shared suffix. The lookup can still accept aliased rows.
            if width < 2 || other.ends_with(&part[part.len() - width..]) {
                return None;
            }
            return Some((
                PathWindow::Folder { name_len: file.len(), shared: shared.into_boxed_slice(), skip: 0 },
                width,
            ));
        }
        None
    }

    // A small set of repeated subfolders can hide a useful key one level
    // higher. The sample suggests the depth only. Verify the literal suffix
    // and group boundary on every request. Mixed widths need a component
    // walk at the group, but still allow jumps over the shared suffix.
    #[inline(never)]
    fn export_ancestor(paths: &HashSet<PathBuf>, depth: usize, variable: bool) -> Option<(PathWindow, usize)> {
        let first = paths.iter().next()?.as_os_str().as_encoded_bytes();
        let mut parts = first.rsplit(|&b| b == b'/');
        let file = parts.next()?;
        if matches!(file, b"" | b"." | b"..") {
            return None;
        }
        let mut shared = Vec::with_capacity(depth);
        let mut tail = file.len() + 1;
        for _ in 1..depth {
            let part = parts.next()?;
            if matches!(part, b"" | b"." | b"..") {
                return None;
            }
            shared.push(part.len());
            tail += part.len() + 1;
        }
        let folder = parts.next()?;
        if matches!(folder, b"" | b"." | b"..") {
            return None;
        }
        let suffix = &first[first.len() - tail..];
        let mut width = 8;
        for path in paths {
            let dir = path.as_os_str().as_encoded_bytes().strip_suffix(suffix)?;
            let end = if variable {
                dir.iter().rposition(|&b| b == b'/')?
            } else {
                dir.len().checked_sub(folder.len() + 1)?
            };
            let part = &dir[end + 1..];
            if dir[end] != b'/' || part.contains(&b'/') || matches!(part, b"" | b"." | b"..") {
                return None;
            }
            let key = &dir[end.saturating_sub(width)..end];
            width = key.rsplit(|&b| b == b'/').next()?.len();
            if width < 2 {
                return None;
            }
        }
        if variable {
            let mut levels = Vec::with_capacity(depth);
            levels.extend(shared.into_iter().map(FolderStep::Fixed));
            levels.push(FolderStep::Variable);
            return Some((
                PathWindow::Ancestor { name_len: file.len(), levels: levels.into_boxed_slice(), skip: 0 },
                width,
            ));
        }
        shared.push(folder.len());
        Some((PathWindow::Folder { name_len: file.len(), shared: shared.into_boxed_slice(), skip: 0 }, width))
    }

    // Choose a window while the export selection can still be borrowed.
    // Unusable folders can then fall back without draining and rehashing it.
    fn window<'p>(paths: impl Iterator<Item = &'p PathBuf> + Clone) -> Option<(PathWindow, usize)> {
        // Different eight-byte tails need no component parsing when
        // all eight bytes fit within each filename.
        let tail = |p: &PathBuf| p.as_os_str().as_encoded_bytes().last_chunk::<8>().copied();
        let mut pair = paths.clone();
        if let (Some(first), Some(second)) = (pair.next(), pair.next()) {
            if tail(first) != tail(second) && paths.clone().all(|p| tail(p).is_some_and(|t| !t.contains(&b'/'))) {
                return Some((PathWindow::Filename, 8));
            }
        }

        let mut names = paths.clone().map(|p| search_file_name(Self::trim(p)).as_encoded_bytes());
        let first = names.next()?;
        let Some((shortest, common)) = Self::component_lengths(first, names) else {
            return Self::by_folder(paths, first.len());
        };
        let window = match Self::ending_skip(shortest, common) {
            0 => PathWindow::Filename,
            skip => PathWindow::BeforeEnding(skip),
        };
        Some((window, shortest.min(8)))
    }

    // None means all components are identical. Measure the shortest
    // component and the suffix shared by *all* requests, since the first
    // two dates may be the same day of different months.
    fn component_lengths<'p>(first: &[u8], mut names: impl Iterator<Item = &'p [u8]>) -> Option<(usize, usize)> {
        let other = names.find(|name| *name != first)?;
        let common_len = |name: &[u8]| first.iter().rev().zip(name.iter().rev()).take_while(|(a, b)| a == b).count();
        let mut shortest = first.len().min(other.len());
        let mut common = common_len(other);
        for name in names {
            shortest = shortest.min(name.len());
            if common != 0 && !name.ends_with(&first[first.len() - common..]) {
                common = common_len(name);
            }
        }
        Some((shortest, common))
    }

    fn ending_skip(shortest: usize, common: usize) -> usize {
        // Keep all eight bytes inside even the shortest component.
        if common >= 8 {
            common.min(shortest.saturating_sub(8))
        } else {
            0
        }
    }

    fn from_window(paths: &'a [PathBuf], window: PathWindow, width: usize) -> Option<Self> {
        if matches!(window, PathWindow::Folder { .. } | PathWindow::Ancestor { .. }) {
            return Self::build(paths, window, width, FolderCollision::Normal);
        }
        Self::build(paths, window, width, FolderCollision::Normal).or_else(|| Self::by_parent(paths))
    }

    // Only strip trailing separators and entire "." components. Keep
    // "..", dots in filenames and non-UTF-8 bytes intact. The original
    // path is still used for equality and returned to the caller.
    #[inline]
    fn trim(path: &Path) -> &Path {
        #[cold]
        fn strip(path: &Path) -> &Path {
            use std::os::unix::ffi::OsStrExt;
            let mut bytes = path.as_os_str().as_bytes();
            while let [rest @ .., b'/'] | [rest @ .., b'/', b'.'] = bytes {
                bytes = rest;
            }
            Path::new(std::ffi::OsStr::from_bytes(bytes))
        }
        match path.as_os_str().as_encoded_bytes().last() {
            Some(b'/' | b'.') => strip(path),
            _ => path,
        }
    }

    // Mixed filenames may still collide. In that case the parent has
    // to be found separately for each path.
    fn parent(path: &Path) -> &Path {
        use std::os::unix::ffi::OsStrExt;
        let bytes = Self::trim(path).as_os_str().as_bytes();
        let len = bytes.iter().rposition(|&b| b == b'/').unwrap_or(0);
        Self::trim(Path::new(std::ffi::OsStr::from_bytes(&bytes[..len])))
    }

    fn by_parent(paths: &'a [PathBuf]) -> Option<Self> {
        let mut names = paths.iter().map(|p| search_file_name(Self::parent(p)));
        let first = names.next()?;
        let other = names.find(|name| *name != first)?;
        let width = names.map(|name| name.len()).fold(first.len().min(other.len()).min(8), usize::min);
        Self::build(paths, PathWindow::Parent, width, FolderCollision::Normal)
    }

    fn build(paths: &'a [PathBuf], window: PathWindow, width: usize, collision: FolderCollision) -> Option<Self> {
        Self::build_with(paths, window, width, collision, |index, slot| index.key(&paths[slot]))
    }

    fn build_with(
        paths: &'a [PathBuf],
        window: PathWindow,
        width: usize,
        mut collision: FolderCollision,
        key_for: impl Fn(&Self, usize) -> Option<u64>,
    ) -> Option<Self> {
        // Numbered folders can be just two or three bytes wide. Keep
        // the same chain limit and require more than one occupied bucket.
        let minimum = if matches!(window, PathWindow::Folder { .. } | PathWindow::Ancestor { .. }) { 2 } else { 4 };
        // Reserve u32::MAX for the end of each chain.
        if width < minimum || paths.len() >= u32::MAX as usize {
            return None;
        }
        let size = (2 * paths.len()).next_power_of_two().max(256);
        let mut index = Self {
            paths,
            window,
            mask: u64::MAX << (8 * (8 - width)),
            shift: 64 - size.trailing_zeros(),
            heads: vec![u32::MAX; size],
            entries: Vec::with_capacity(paths.len()),
        };
        let mut occupied = 0;
        'insert: for (slot, path) in paths.iter().enumerate() {
            let key = key_for(&index, slot)?;
            let bucket = index.bucket(key);
            let head = index.heads[bucket];
            let mut link = head;
            let mut depth = 0;
            while let Some(entry) = index.entries.get(link as usize) {
                if entry.key == key {
                    if paths[entry.slot as usize] == *path {
                        continue 'insert;
                    }
                    if let PathWindow::Folder { name_len, ref shared, skip } = index.window {
                        // A repeated subfolder can hide a distinct ancestor.
                        // Keep the original bounded chain if all retries fail.
                        match collision {
                            FolderCollision::TryAncestor => {
                                collision = FolderCollision::Normal;
                                if let Some(ancestor) = Self::by_ancestor(paths, name_len, shared) {
                                    return Some(ancestor);
                                }
                            }
                            FolderCollision::Stop => return None,
                            FolderCollision::Normal => {}
                        }
                        if skip != 0 {
                            return None;
                        }
                    } else if matches!(collision, FolderCollision::Stop) {
                        return None;
                    }
                }
                // Bound the number of full comparisons per lookup.
                depth += 1;
                if depth == Self::MAX_DEPTH {
                    return None;
                }
                link = entry.next;
            }
            occupied += usize::from(depth == 0);
            index.heads[bucket] = index.entries.len() as u32;
            index.entries.push(SuffixEntry { key, slot: slot as u32, next: head });
        }
        (occupied > 1).then_some(index)
    }

    #[inline]
    fn tail(&self, path: &Path) -> u64 {
        #[cold]
        fn component_tail(path: &Path) -> [u8; 8] {
            let bytes = SuffixIndex::trim(path).as_os_str().as_encoded_bytes();
            let suffix = &bytes[bytes.len().saturating_sub(8)..];
            let mut tail = [0; 8];
            tail[8 - suffix.len()..].copy_from_slice(suffix);
            tail
        }
        let tail = match path.as_os_str().as_encoded_bytes().last_chunk::<8>() {
            Some(tail) if !matches!(tail[7], b'.' | b'/') => *tail,
            _ => component_tail(path),
        };
        u64::from_le_bytes(tail) & self.mask
    }

    #[inline]
    fn key(&self, path: &Path) -> Option<u64> {
        match self.window {
            PathWindow::Filename => Some(self.tail(path)),
            PathWindow::Parent => Some(self.tail(Self::parent(path))),
            PathWindow::Folder { name_len, ref shared, skip } => {
                let mut dir = Self::above(Self::trim(path), name_len)?;
                for &len in shared {
                    dir = Self::above(dir, len)?;
                }
                self.directory_key(dir, skip)
            }
            PathWindow::Ancestor { name_len, ref levels, skip } => {
                let mut dir = Self::above(Self::trim(path), name_len)?;
                for step in levels {
                    dir = step.ascend(dir)?;
                }
                self.directory_key(dir, skip)
            }
            PathWindow::BeforeEnding(skip) => Self::before_ending(Self::trim(path), skip),
        }
    }

    #[inline]
    fn directory_key(&self, dir: &Path, skip: usize) -> Option<u64> {
        // The cursor is already trimmed. Only short paths need padding,
        // and only for unshifted keys.
        Self::before_ending(dir, skip).map(|key| key & self.mask).or_else(|| (skip == 0).then(|| self.tail(dir)))
    }

    #[inline]
    fn before_ending(path: &Path, skip: usize) -> Option<u64> {
        let bytes = path.as_os_str().as_encoded_bytes();
        let prefix = &bytes[..bytes.len().checked_sub(skip)?];
        Some(u64::from_le_bytes(*prefix.last_chunk::<8>()?))
    }

    #[inline]
    fn bucket(&self, key: u64) -> usize {
        (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> self.shift) as usize
    }

    #[inline]
    fn slot(&self, path: &Path) -> Option<usize> {
        self.slot_for(path, self.key(path)?)
    }

    // Keep the common filename scan independent of the other windows.
    #[inline]
    fn filename_slot(&self, path: &Path) -> Option<usize> {
        self.slot_for(path, self.tail(path))
    }

    #[inline]
    fn ending_slot(&self, path: &Path, skip: usize) -> Option<usize> {
        self.slot_for(path, Self::before_ending(Self::trim(path), skip)?)
    }

    #[inline]
    fn slot_for(&self, path: &Path, key: u64) -> Option<usize> {
        let head = self.heads[self.bucket(key)];
        if head == u32::MAX {
            return None;
        }
        self.find(path, key, head)
    }

    // Jump over a known component length, checking the separator and
    // stripping aliases at each boundary. Full paths still decide matches.
    fn above(path: &Path, len: usize) -> Option<&Path> {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        let end = bytes.len().checked_sub(len + 1)?;
        (bytes[end] == b'/').then(|| Self::trim(Path::new(std::ffi::OsStr::from_bytes(&bytes[..end]))))
    }

    #[inline(never)]
    fn by_folder<'p>(paths: impl Iterator<Item = &'p PathBuf>, name_len: usize) -> Option<(PathWindow, usize)> {
        if name_len == 0 {
            return None;
        }
        let mut dirs = Vec::with_capacity(paths.size_hint().0);
        for path in paths {
            dirs.push(Self::above(Self::trim(path), name_len)?);
        }
        let mut shared = Vec::new();
        // Move each cursor only once per level, even for long shared tails.
        loop {
            let mut names = dirs.iter().map(|dir| search_file_name(dir).as_encoded_bytes());
            let first = names.next()?;
            if first.is_empty() {
                return None;
            }
            if let Some((shortest, common)) = Self::component_lengths(first, names) {
                // A whole name shared as a suffix provides no distinguishing bytes.
                if shortest < 2 || common == shortest {
                    return None;
                }
                let skip = Self::ending_skip(shortest, common);
                let window = PathWindow::Folder { name_len, shared: shared.into_boxed_slice(), skip };
                return Some((window, shortest.min(8)));
            }
            for dir in &mut dirs {
                *dir = Self::above(dir, first.len())?;
            }
            shared.push(first.len());
        }
    }

    // Start at the known collision. Even a short chain can require a full
    // path comparison on every row when a small set of folders repeats.
    // Count only varying ancestors. Reuse the cursors to build each index
    // without walking from the filename again for every request.
    #[inline(never)]
    fn by_ancestor(paths: &'a [PathBuf], name_len: usize, shared: &[usize]) -> Option<Self> {
        let mut dirs = Vec::with_capacity(paths.len());
        for path in paths {
            let dir = Self::above(Self::trim(path), name_len)?;
            dirs.push(shared.iter().try_fold(dir, |dir, &len| Self::above(dir, len))?);
        }
        let mut levels = Vec::with_capacity(shared.len() + Self::MAX_ANCESTOR_RETRIES);
        levels.extend(shared.iter().copied().map(FolderStep::Fixed));
        let mut step = FolderStep::varying(&dirs)?;
        for _ in 0..Self::MAX_ANCESTOR_RETRIES {
            let (shortest, common) = loop {
                for dir in &mut dirs {
                    *dir = step.ascend(dir)?;
                }
                levels.push(step);
                let mut names = dirs.iter().map(|dir| search_file_name(dir).as_encoded_bytes());
                let first = names.next()?;
                if first.is_empty() {
                    return None;
                }
                // Both outcomes of component_lengths visit every name. Remember
                // the width for the next jump so a collision needs no rescan.
                let mut fixed = true;
                let lengths = Self::component_lengths(first, names.inspect(|name| fixed &= name.len() == first.len()));
                step = if fixed { FolderStep::Fixed(first.len()) } else { FolderStep::Variable };
                if let Some(lengths) = lengths {
                    break lengths;
                }
            };
            if shortest < 2 || common == shortest {
                return None;
            }
            let skip = Self::ending_skip(shortest, common);
            let window = PathWindow::Ancestor { name_len, levels: levels.as_slice().into(), skip };
            let candidate = Self::build_with(paths, window, shortest.min(8), FolderCollision::Stop, |index, slot| {
                index.directory_key(dirs[slot], skip)
            });
            if let Some(index) = candidate {
                return Some(index);
            }
        }
        None
    }

    fn export_hits<'r>(&self, items: &'r [HistoryItem]) -> Vec<(usize, &'r HistoryItem)> {
        if matches!(self.window, PathWindow::Filename) {
            return primary_hits(items, self.paths.len(), |path| self.filename_slot(path));
        }
        primary_hits(items, self.paths.len(), |path| self.slot(path))
    }

    // Keep the full comparison out of the scan loop for empty buckets.
    #[inline(never)]
    fn find(&self, path: &Path, key: u64, mut link: u32) -> Option<usize> {
        while let Some(entry) = self.entries.get(link as usize) {
            if entry.key == key {
                let request = &self.paths[entry.slot as usize];
                if request.as_os_str() == path.as_os_str() || indexed_alias_eq(request, path) {
                    return Some(entry.slot as usize);
                }
            }
            link = entry.next;
        }
        None
    }
}

// Unix cleanup and export hits can differ only in spelling. Compare borrowed byte
// slices after the exact check in find. Keep the first component (root or
// leading "." included) and every "..". Only subsequent empty and "."
// components are redundant. An empty path has no root.
#[cfg(unix)]
#[inline(never)]
fn indexed_alias_eq(request: &Path, row: &Path) -> bool {
    if request.as_os_str().is_empty() || row.as_os_str().is_empty() {
        return request.as_os_str() == row.as_os_str();
    }
    // A trailing slash or "/." alone needs no component walk.
    let mut left = SuffixIndex::trim(request).as_os_str().as_encoded_bytes();
    let mut right = SuffixIndex::trim(row).as_os_str().as_encoded_bytes();
    if left == right {
        return true;
    }
    // Compare bytes once. Only a matched separator permits skipping aliases,
    // so a leading dot, a root and dots inside names remain significant.
    fn after_separator(mut bytes: &[u8]) -> &[u8] {
        while let [b'/', rest @ ..] | [b'.', b'/', rest @ ..] = bytes {
            bytes = rest;
        }
        bytes
    }
    while let ([a, l @ ..], [b, r @ ..]) = (left, right) {
        if a != b {
            return false;
        }
        (left, right) = if *a == b'/' { (after_separator(l), after_separator(r)) } else { (l, r) };
    }
    left.is_empty() && right.is_empty()
}

// Minimum remaining selection for the literal folder and filename scans.
#[cfg(unix)]
pub(crate) const EXPORT_FOLDER_MIN: usize = 64;

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportProbe {
    Index,
    Scan,
    Ancestor(usize),
    VariableAncestor(usize),
}

// At medium density, rebuilding a drained set after a collision can cost
// more than a direct scan. Estimate key diversity on a few borrowed paths
// before trying the full index. Sampling only chooses a scan strategy.
#[cfg(unix)]
#[inline(never)]
pub(crate) fn export_probe(selected: &HashSet<PathBuf>) -> ExportProbe {
    const SAMPLE: usize = 2 * SuffixIndex::MAX_DEPTH;
    // On tiny selections the probe itself can outweigh the saved lookups.
    if selected.len() < 2 * SAMPLE {
        return ExportProbe::Scan;
    }
    fn distinct(keys: &[&[u8]]) -> bool {
        keys.iter().enumerate().all(|(i, key)| !keys[..i].contains(key))
    }
    let mut paths = selected.iter();
    let mut sample: [_; SAMPLE] = std::array::from_fn(|_| paths.next().unwrap().iter());
    let mut depth = 0;
    loop {
        // Find the first varying component, starting at the filename.
        let names = sample.each_mut().map(|path| path.next_back().unwrap_or_default().as_encoded_bytes());
        if names.iter().any(|name| name.is_empty()) {
            return ExportProbe::Scan;
        }
        let Some((shortest, common)) = SuffixIndex::component_lengths(names[0], names[1..].iter().copied()) else {
            depth += 1;
            continue;
        };
        let skip = SuffixIndex::ending_skip(shortest, common);
        let width = shortest.min(8);
        let keys = names.map(|name| {
            let end = name.len() - skip;
            &name[end - width..end]
        });
        if distinct(&keys) {
            return ExportProbe::Index;
        }
        // A short fixed-width key covers the entire directory name.
        // Otherwise confirm a repeated name before trying its parent.
        if depth > 0 && selected.len() >= EXPORT_FOLDER_MIN {
            let variable = names.iter().any(|n| n.len() != shortest);
            if (variable || shortest > 8) && distinct(&names) {
                return ExportProbe::Scan;
            }
            let parents = sample.each_mut().map(|path| path.next_back().unwrap_or_default().as_encoded_bytes());
            let width = parents.iter().map(|part| part.len()).min().unwrap().min(8);
            if width >= 2 && distinct(&parents.map(|part| &part[part.len() - width..])) {
                return if variable { ExportProbe::VariableAncestor(depth) } else { ExportProbe::Ancestor(depth) };
            }
        }
        return ExportProbe::Scan;
    }
}

/// Drain a selection in history order. Leave the set intact if
/// the index cannot distinguish its paths, so the caller can scan directly.
#[cfg(unix)]
#[inline(never)] // Keep index construction out of the dense selection loop.
pub(crate) fn drain_indexed_primary<'a>(
    items: &'a [HistoryItem],
    selected: &mut HashSet<PathBuf>,
    probe: ExportProbe,
) -> Option<impl Iterator<Item = (&'a HistoryItem, PathBuf, Option<FileClass>)>> {
    let literal = match probe {
        ExportProbe::Index => SuffixIndex::export_folder(selected),
        ExportProbe::Ancestor(depth) => Some(SuffixIndex::export_ancestor(selected, depth, false)?),
        ExportProbe::VariableAncestor(depth) => Some(SuffixIndex::export_ancestor(selected, depth, true)?),
        ExportProbe::Scan => return None,
    };
    // The literal folder checks already verified every separator and
    // component width below the key. Read it directly when building the
    // index. History rows can have aliases and still take the normal walk.
    let skip = match &literal {
        Some((PathWindow::Folder { name_len, shared, .. }, _)) => {
            Some(name_len + 1 + shared.iter().map(|len| len + 1).sum::<usize>())
        }
        _ => None,
    };
    let (window, width) = literal.or_else(|| SuffixIndex::window(selected.iter()))?;
    let mut paths: Vec<_> = selected.drain().collect();
    let built = if let Some(skip) = skip {
        SuffixIndex::build_with(&paths, window, width, FolderCollision::Normal, |index, slot| {
            let path = &paths[slot];
            SuffixIndex::before_ending(path, skip).map(|key| key & index.mask).or_else(|| index.key(path))
        })
    } else {
        SuffixIndex::from_window(&paths, window, width)
    };
    let Some(index) = built else {
        selected.extend(paths);
        return None;
    };
    let hits = index.export_hits(items);
    // Both folder builders verified one filename across all requests. Full
    // path equality preserves that component even for differently spelled
    // rows. Cache negative classifications too, but check each row's kind.
    let shared_class =
        matches!(index.window, PathWindow::Folder { .. } | PathWindow::Ancestor { .. }).then(|| classify(&paths[0]));
    // The index borrows the paths. Move them only after the last lookup.
    Some(hits.into_iter().map(move |(slot, row)| {
        let class = shared_class.unwrap_or_else(|| classify(&row.path));
        (row, std::mem::take(&mut paths[slot]), class)
    }))
}

#[cfg(unix)]
fn primary_hits(
    items: &[HistoryItem],
    count: usize,
    lookup: impl Fn(&Path) -> Option<usize>,
) -> Vec<(usize, &HistoryItem)> {
    let mut seen = vec![false; count];
    let mut hits = Vec::with_capacity(count.min(items.len()));
    for item in items {
        let Some(slot) = lookup(&item.path) else { continue };
        if !seen[slot] {
            seen[slot] = true;
            hits.push((slot, item));
            if hits.len() == count {
                break;
            }
        }
    }
    hits
}

/// Resolve selected primary paths once, in request order (also the order of
/// Trash errors). Ignore stale or repeated paths. Borrow even large OCR rows.
pub fn selected_for_trash<'a>(items: &'a [HistoryItem], paths: &[PathBuf]) -> Vec<&'a HistoryItem> {
    if items.is_empty() || paths.is_empty() {
        return Vec::new();
    }
    if let [path] = paths {
        return find_primary(items, path).into_iter().collect();
    }

    #[cfg(unix)]
    if let Some(index) = SuffixIndex::new(paths) {
        if matches!(index.window, PathWindow::Filename) {
            return select_slots(items, paths.len(), index.entries.len(), |path| index.filename_slot(path));
        }
        if let PathWindow::BeforeEnding(skip) = index.window {
            return select_slots(items, paths.len(), index.entries.len(), |path| index.ending_slot(path, skip));
        }
        return select_slots(items, paths.len(), index.entries.len(), |path| index.slot(path));
    }
    let mut pending = HashMap::with_capacity(paths.len());
    for (slot, path) in paths.iter().enumerate() {
        pending.entry(path.as_path()).or_insert(slot);
    }
    select_slots(items, paths.len(), pending.len(), |path| pending.remove(path))
}

fn select_slots(
    items: &[HistoryItem],
    slots: usize,
    mut remaining: usize,
    mut lookup: impl FnMut(&Path) -> Option<usize>,
) -> Vec<&HistoryItem> {
    let mut selected = vec![None; slots];
    for item in items {
        let Some(slot) = lookup(&item.path) else { continue };
        if selected[slot].is_some() {
            continue;
        }
        selected[slot] = Some(item);
        remaining -= 1;
        if remaining == 0 {
            break;
        }
    }
    selected.into_iter().flatten().collect()
}

// -- the index file -------------------------------------------------------------------

#[derive(Debug, Error, PartialEq)]
pub enum IndexError {
    #[error("history index is not valid JSON: {0}")]
    Json(String),
    #[error("history index has no schema_version")]
    MissingSchemaVersion,
    #[error("history index schema {found} is newer than this Lumora ({supported})")]
    FutureSchema { found: u32, supported: u32 },
    #[error("no migration from history schema {0}")]
    NoMigration(u32),
    #[error("could not read or write the history index: {0}")]
    Io(String),
}

/// `history.json`: every known capture, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryIndex {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "ArchiveRules::disabled")]
    pub archive_rules: ArchiveRules,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<projects::Project>,
    /// Do not reassign IDs referenced by an outstanding cleanup receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_project_id: Option<u64>,
    #[serde(default)]
    pub items: Vec<HistoryItem>,
}

/// Only the accepted OCR results for an unchanged snapshot. Keep the
/// original rows so the receiver can validate the entire batch first.
pub struct OcrPatch(Vec<(usize, HistoryItem, String)>);

impl Default for HistoryIndex {
    fn default() -> Self {
        HistoryIndex {
            schema_version: SCHEMA_VERSION,
            items: Vec::new(),
            archive_rules: ArchiveRules::default(),
            projects: Vec::new(),
            last_project_id: None,
        }
    }
}

type MigrationStep = fn(Value) -> Result<Value, IndexError>;

/// `MIGRATIONS[n - 1]` upgrades schema `n` to `n + 1`. Schema 1 is the first,
/// so there is nothing to run yet; the next schema adds its step here.
const MIGRATIONS: [MigrationStep; (SCHEMA_VERSION - 1) as usize] = [];

/// Upgrade an index from schema `from` to [`SCHEMA_VERSION`].
pub fn migrate(mut json: Value, from: u32) -> Result<Value, IndexError> {
    migrate_with(&mut json, from, SCHEMA_VERSION, &MIGRATIONS)?;
    Ok(json)
}

fn migrate_with(json: &mut Value, from: u32, to: u32, steps: &[MigrationStep]) -> Result<(), IndexError> {
    if from > to {
        return Err(IndexError::FutureSchema { found: from, supported: to });
    }
    if from == 0 {
        return Err(IndexError::NoMigration(0));
    }
    for v in from..to {
        let step = steps.get((v - 1) as usize).ok_or(IndexError::NoMigration(v))?;
        *json = step(std::mem::take(json))?;
    }
    if let Some(obj) = json.as_object_mut() {
        obj.insert("schema_version".into(), Value::from(to));
    }
    Ok(())
}

/// The same literal, case-sensitive names are used for all tag edits.
pub fn tag_name(input: &str) -> std::io::Result<&str> {
    let name = input.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(name)
}

impl HistoryIndex {
    /// Parse (and migrate) `history.json`. Unknown keys are ignored and
    /// missing optional ones default, so additive changes need no migration.
    pub fn parse(json: &str) -> Result<HistoryIndex, IndexError> {
        let value: Value = serde_json::from_str(json).map_err(|e| IndexError::Json(e.to_string()))?;
        let from = value.get("schema_version").and_then(Value::as_u64).ok_or(IndexError::MissingSchemaVersion)?;
        let from = u32::try_from(from).unwrap_or(u32::MAX);
        let value = migrate(value, from)?;
        let mut index: HistoryIndex = serde_json::from_value(value).map_err(|e| IndexError::Json(e.to_string()))?;
        index.sort();
        Ok(index)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Load from `path`; a missing file is an empty index.
    pub fn load(path: &Path) -> Result<HistoryIndex, IndexError> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HistoryIndex::default()),
            Err(e) => Err(IndexError::Io(e.to_string())),
        }
    }

    /// Load, or start empty. An unreadable index (corrupt, or written by a
    /// newer Lumora) is moved aside to `history.json.bak` first; the next
    /// scan rebuilds what matters.
    pub fn load_or_default(path: &Path) -> HistoryIndex {
        match Self::load(path) {
            Ok(i) => i,
            Err(IndexError::Io(_)) => HistoryIndex::default(),
            Err(_) => {
                let _ = std::fs::rename(path, path.with_extension("json.bak"));
                HistoryIndex::default()
            }
        }
    }

    /// Write atomically, creating the folder.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::lumora_doc::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Persist a star change before publishing it. A stale action must never
    /// recreate a removed row. Return whether the index revision should advance.
    pub fn save_favorite(&mut self, index_path: &Path, path: &Path, favorite: bool) -> std::io::Result<bool> {
        let row = self
            .items
            .iter()
            .position(|i| i.path == path)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let previous = self.items[row].favorite;
        if previous == favorite {
            return Ok(false);
        }
        self.items[row].favorite = favorite;
        if let Err(error) = self.save(index_path) {
            self.items[row].favorite = previous;
            return Err(error);
        }
        Ok(true)
    }

    /// Persist a batch star change atomically. Stale paths are ignored so a
    /// selection that raced with a refresh cannot prevent the other rows from
    /// being updated.
    pub fn save_favorites(&mut self, index_path: &Path, paths: &[PathBuf], favorite: bool) -> std::io::Result<bool> {
        self.save_favorites_count(index_path, paths, favorite).map(|count| count != 0)
    }

    /// Count checked paths that changed in the committed index. If the index
    /// repeats a path, update all its rows but count the capture only once.
    pub fn save_favorites_count(
        &mut self,
        index_path: &Path,
        paths: &[PathBuf],
        favorite: bool,
    ) -> std::io::Result<usize> {
        if paths.is_empty() {
            return Ok(0);
        }
        let mut affected_by_path: HashMap<&Path, bool> = paths.iter().map(|path| (path.as_path(), false)).collect();
        let mut changed = Vec::new();
        for (position, item) in self.items.iter_mut().enumerate() {
            if item.favorite == favorite {
                continue;
            }
            if let Some(affected) = affected_by_path.get_mut(item.path.as_path()) {
                *affected = true;
                changed.push((position, item.favorite));
                item.favorite = favorite;
            }
        }
        if changed.is_empty() {
            return Ok(0);
        }
        if let Err(error) = self.save(index_path) {
            for (position, previous) in changed {
                self.items[position].favorite = previous;
            }
            return Err(error);
        }
        Ok(affected_by_path.values().filter(|&&affected| affected).count())
    }

    /// Add or remove one tag in one atomic write. Count distinct changed
    /// paths, but track each changed row separately for rollback.
    pub fn save_tag(
        &mut self,
        index_path: &Path,
        paths: &[PathBuf],
        name: &str,
        present: bool,
    ) -> std::io::Result<usize> {
        let name = tag_name(name)?;
        if !present {
            return self.edit_checked_tag(index_path, paths, name, None);
        }
        let mut affected_by_path: HashMap<&Path, bool> = paths.iter().map(|path| (path.as_path(), false)).collect();
        let mut changed = Vec::new();
        for (row, item) in self.items.iter_mut().enumerate() {
            let Some(affected) = affected_by_path.get_mut(item.path.as_path()) else { continue };
            if item.set_tag(name, true) {
                changed.push(row);
                *affected = true;
            }
        }
        if changed.is_empty() {
            return Ok(0);
        }
        if let Err(error) = self.save(index_path) {
            for row in changed {
                self.items[row].set_tag(name, false);
            }
            return Err(error);
        }
        Ok(affected_by_path.values().filter(|&&affected| affected).count())
    }

    /// Replace a tag using typed names, trimming surrounding whitespace.
    pub fn replace_tag(
        &mut self,
        index_path: &Path,
        paths: &[PathBuf],
        from: &str,
        to: &str,
    ) -> std::io::Result<usize> {
        self.edit_checked_tag(index_path, paths, tag_name(from)?, Some(to))
    }

    /// Remove or replace the literal source frozen by the picker. Validate
    /// without trimming it into a different key, even if it disappeared
    /// between selection and save. Count each affected path once.
    pub fn edit_checked_tag(
        &mut self,
        index_path: &Path,
        paths: &[PathBuf],
        from: &str,
        to: Option<&str>,
    ) -> std::io::Result<usize> {
        tag_name(from)?;
        let to = to.map(tag_name).transpose()?;
        if Some(from) == to || paths.is_empty() {
            return Ok(0);
        }
        let mut selected: HashMap<&Path, bool> = paths.iter().map(|path| (path.as_path(), false)).collect();
        let mut rows = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            let Some(affected) = selected.get_mut(item.path.as_path()) else { continue };
            if item.tags.contains(from) {
                rows.push((i, to.is_some_and(|name| item.tags.contains(name))));
                *affected = true;
            }
        }
        self.commit_tag_rewrite(index_path, from, to, rows)?;
        Ok(selected.values().filter(|&&affected| affected).count())
    }

    /// Rename a tag throughout the index in one atomic save. A destination
    /// created since the dialog opened must never cause an unconfirmed merge.
    pub fn rename_tag(&mut self, index_path: &Path, from: &str, to: &str, allow_merge: bool) -> std::io::Result<bool> {
        let (from, to) = (tag_name(from)?, tag_name(to)?);
        if from == to {
            return Ok(false);
        }
        self.rewrite_tag(index_path, from, Some(to), allow_merge)
    }

    /// Remove only this tag from every indexed capture, independent of the view.
    pub fn delete_tag(&mut self, index_path: &Path, name: &str) -> std::io::Result<bool> {
        // Validate the picker value, but never trim it into a different key.
        // An imported index may contain both spellings, or the chosen one may be gone.
        tag_name(name)?;
        self.rewrite_tag(index_path, name, None, false)
    }

    fn rewrite_tag(
        &mut self,
        index_path: &Path,
        from: &str,
        to: Option<&str>,
        allow_merge: bool,
    ) -> std::io::Result<bool> {
        let mut rows = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            let had_destination = to.is_some_and(|name| item.tags.contains(name));
            if !allow_merge && had_destination {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            if item.tags.contains(from) {
                rows.push((i, had_destination));
            }
        }
        self.commit_tag_rewrite(index_path, from, to, rows)
    }

    fn commit_tag_rewrite(
        &mut self,
        index_path: &Path,
        from: &str,
        to: Option<&str>,
        rows: Vec<(usize, bool)>,
    ) -> std::io::Result<bool> {
        if rows.is_empty() {
            return Ok(false);
        }
        for &(i, _) in &rows {
            self.items[i].set_tag(from, false);
            if let Some(to) = to {
                self.items[i].set_tag(to, true);
            }
        }
        if let Err(error) = self.save(index_path) {
            // A row may have carried both tags before the merge.
            for (i, had_destination) in rows {
                if let Some(to) = to {
                    self.items[i].set_tag(to, had_destination);
                }
                self.items[i].set_tag(from, true);
            }
            return Err(error);
        }
        Ok(true)
    }

    /// Newest first; ties by path, so the order is stable.
    pub fn sort(&mut self) {
        self.items.sort_by(HistoryItem::cmp_newest_first);
    }

    pub fn get(&self, path: &Path) -> Option<&HistoryItem> {
        find_primary(&self.items, path)
    }

    fn get_mut(&mut self, path: &Path) -> Option<&mut HistoryItem> {
        self.items.iter_mut().find(|i| i.path == path)
    }

    /// Insert or replace the item for `item.path`, keeping cached OCR text
    /// and dimensions when the file is unchanged.
    pub fn upsert(&mut self, item: HistoryItem) {
        self.upsert_if_current(item);
    }

    /// Called under the index lock. A delayed note can have either the old
    /// file metadata or freshly read metadata paired with the old window.
    /// Return false when there is no index change to save or publish.
    pub fn upsert_if_current(&mut self, mut item: HistoryItem) -> bool {
        let file = item.file_on_disk();
        // Only an explicit new source may acquire an identity. Never bind
        // inherited metadata to whatever happens to exist at the path.
        if let Some(source) = &mut item.source {
            if item.kind == ItemKind::Screenshot && source.image.is_none() {
                source.image = item.file_identity;
            }
        }
        // A newly bound window can accompany a reused row. Trust the verified
        // binding for the title, but discard any text from the row's old file.
        if file.is_some() && item.current_source(file).is_some() {
            item.refresh_identity(file);
        }
        if item.file_identity != file || (item.source.is_some() && item.current_source(file).is_none()) {
            // Reject before removing a counterpart or merging any preferences.
            if let Some(previous) = self.get_mut(&item.path) {
                if previous.file_identity == file {
                    return false;
                }
                // Only an obsolete row exists. Invalidate it independently
                // of the rejected note, using the current file on disk.
                previous.refresh_identity(file);
                previous.verify_source(file);
                return true;
            }
            // A registration may have started before a confirmed Trash move.
            // Do not recreate the missing primary or displace its surviving document.
            if item.source.is_some() || (item.file_identity.is_some() && file.is_none()) {
                return false;
            }
            item.refresh_identity(file);
        }
        // Saving a document after its PNG disappears and exporting it again
        // both change the primary path. Preferences and the capture source follow across files.
        let counterpart = if item.kind == ItemKind::Document {
            self.items.iter().position(|i| i.document.as_ref() == Some(&item.path))
        } else {
            item.document.as_ref().and_then(|doc| self.items.iter().position(|i| &i.path == doc))
        };
        if let Some(row) = counterpart {
            item.inherit_from_counterpart(&self.items.remove(row));
        }
        let old = self.get_mut(&item.path);
        if let Some(prev) = old.as_deref() {
            carry_cache(prev, &mut item);
        }
        item.verify_source(file);
        if let Some(old) = old {
            *old = item;
        } else {
            self.items.push(item);
        }
        self.sort();
        true
    }

    /// Forget the item whose primary file is `path`.
    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.items.len();
        let matches = primary_matcher(path);
        self.items.retain(|item| !matches(item));
        self.items.len() != before
    }

    /// Forget successful Trash moves in one pass, preserving the order and
    /// cached data of all remaining rows. Only primary paths identify rows.
    pub fn remove_many(&mut self, paths: &[PathBuf]) -> bool {
        match paths {
            [] => return false,
            [path] => return self.remove(path),
            _ => {}
        }
        let before = self.items.len();
        #[cfg(unix)]
        if let Some(index) = SuffixIndex::new(paths) {
            if matches!(index.window, PathWindow::Filename) {
                self.items.retain(|item| index.filename_slot(&item.path).is_none());
            } else if let PathWindow::BeforeEnding(skip) = index.window {
                self.items.retain(|item| index.ending_slot(&item.path, skip).is_none());
            } else {
                self.items.retain(|item| index.slot(&item.path).is_none());
            }
            return self.items.len() != before;
        }
        let gone: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        self.items.retain(|item| !gone.contains(item.path.as_path()));
        self.items.len() != before
    }

    /// Remember text recognised on the item at `path` (or the item whose
    /// `.lumora` is `path`), cut to [`OCR_TEXT_MAX_CHARS`].
    pub fn set_ocr_text(&mut self, path: &Path, text: &str) -> bool {
        let Some(item) = self.items.iter_mut().find(|i| i.path == path || i.document.as_deref() == Some(path)) else {
            return false;
        };
        if item.file_identity != item.file_on_disk() {
            return false;
        }
        let text = ocr_excerpt(text);
        if item.ocr_text.as_deref() == Some(text) {
            return false;
        }
        item.ocr_text = Some(text.to_owned());
        true
    }

    /// Apply one background result. The snapshot position is a hint only.
    /// A rescan can reorder or replace files while Vision is running.
    pub fn backfill_ocr(&mut self, position: usize, source: &HistoryItem, text: String) -> bool {
        let item = match self.items.get_mut(position) {
            Some(item) if item.path == source.path => item,
            _ => match self.get_mut(&source.path) {
                Some(item) => item,
                None => return false,
            },
        };
        if !item.wants_ocr() || !item.same_source(source) || item.file_identity != item.file_on_disk() {
            return false;
        }
        let excerpt = ocr_excerpt(&text);
        item.ocr_text = Some(if excerpt.len() == text.len() { text } else { excerpt.to_owned() });
        true
    }

    /// Apply every result, even if one stale row rules out a patch. The
    /// caller must also check the index revision to cover unrelated edits.
    pub fn backfill_ocr_batch(
        &mut self,
        mut results: Vec<(usize, HistoryItem, String)>,
        mut can_patch: bool,
    ) -> (bool, Option<OcrPatch>) {
        let mut changed = false;
        for (position, source, text) in &mut results {
            can_patch = can_patch && self.items.get(*position) == Some(source);
            let accepted = self.backfill_ocr(*position, source, std::mem::take(text));
            changed |= accepted;
            can_patch &= accepted;
        }
        let patch = (can_patch && changed).then(|| {
            // Copy only the final, trimmed excerpts. Reuse the batch storage.
            for (position, _, text) in &mut results {
                text.clone_from(self.items[*position].ocr_text.as_ref().unwrap());
            }
            OcrPatch(results)
        });
        (changed, patch)
    }

    pub fn set_dimensions(&mut self, path: &Path, width: u32, height: u32) -> bool {
        match self.get_mut(path) {
            Some(i) if i.dimensions() != Some((width, height)) => {
                i.width_px = Some(width);
                i.height_px = Some(height);
                true
            }
            _ => false,
        }
    }

    /// Merge a fresh scan of a folder into the index.
    ///
    /// * Scanned items replace their old entries; OCR text and dimensions
    ///   carry over while the file is unchanged (same size and mtime), and
    ///   favorites, tags and the first-seen creation time survive edits.
    /// * Old entries the scan didn't produce (another folder, an older file
    ///   name template) stay while their file exists (`stat`), refreshed;
    ///   missing ones are dropped.
    /// * An old entry whose file a scanned item now owns (an orphaned
    ///   document whose PNG reappeared) is dropped as a duplicate.
    pub fn refresh(&mut self, mut scanned: Vec<HistoryItem>, stat: impl Fn(&Path) -> Option<FileMeta>) {
        // Transfer metadata before draining the index when a document
        // gains or loses its PNG. Same-path edits are covered by carry_cache.
        let documents: HashMap<_, _> = self
            .items
            .iter()
            .filter(|i| {
                i.favorite
                    || i.archived
                    || !i.tags.is_empty()
                    || !i.project_ids.is_empty()
                    || !i.details.is_empty()
                    || i.annotation_template.is_some()
                    || i.source.is_some()
            })
            .filter_map(|i| Some((i.editable_document()?, i)))
            .collect();
        for item in &mut scanned {
            if let Some(prev) = item.editable_document().and_then(|doc| documents.get(doc)) {
                if item.path != prev.path {
                    item.inherit_from_counterpart(prev);
                }
            }
        }
        let mut old: HashMap<PathBuf, HistoryItem> = self.items.drain(..).map(|i| (i.path.clone(), i)).collect();
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut items = Vec::with_capacity(scanned.len() + old.len());
        for mut item in scanned {
            let file = item.file_on_disk();
            // Scans run outside the index lock. A once-observed file that
            // disappeared since the scan must not claim a surviving sidecar.
            if item.file_identity.is_some() && file.is_none() {
                continue;
            }
            if let Some(prev) = old.remove(&item.path) {
                // A scan launched before a new capture was registered can
                // reach the lock afterwards. Keep the already current row.
                if item.file_identity != file && prev.file_identity == file {
                    item = prev;
                } else {
                    carry_cache(&prev, &mut item);
                }
            }
            item.refresh_identity(file);
            item.verify_source(file);
            claimed.insert(item.path.clone());
            claimed.extend(item.document.iter().cloned());
            items.push(item);
        }
        for (path, mut item) in old {
            if claimed.contains(&path) {
                continue;
            }
            let Some(meta) = stat(&path) else { continue };
            // A restored copy has a new birth time. verify_source below
            // still requires its newly bound, exact file identity.
            if item.restored_from.is_none() && !item.matches_capture(meta) {
                item.source = None;
            }
            if (meta.len, meta.modified) != (item.size_bytes, item.modified_at) {
                item.size_bytes = meta.len;
                item.modified_at = meta.modified;
                item.ocr_text = None;
                if item.kind != ItemKind::Recording {
                    item.width_px = None;
                    item.height_px = None;
                }
            }
            if item.kind == ItemKind::Screenshot {
                let doc = crate::lumora_doc::doc_path_for(&path);
                item.document = stat(&doc).map(|_| doc);
            }
            if item.document.as_ref().is_some_and(|d| claimed.contains(d)) {
                continue;
            }
            let file = item.file_on_disk();
            item.refresh_identity(file);
            item.verify_source(file);
            claimed.insert(path);
            items.push(item);
        }
        self.items = items;
        self.sort();
    }

    /// Items without dimensions that can be read from the file header
    /// (screenshots and documents).
    pub fn missing_dimensions(&self) -> Vec<(PathBuf, ItemKind)> {
        self.items
            .iter()
            .filter(|i| i.dimensions().is_none() && i.kind != ItemKind::Recording)
            .map(|i| (i.path.clone(), i.kind))
            .collect()
    }

    /// Paths of items that could gain OCR text, newest first, at most `n`.
    pub fn wanting_ocr(&self, n: usize) -> Vec<PathBuf> {
        self.items.iter().filter(|i| i.wants_ocr()).take(n).map(|i| i.path.clone()).collect()
    }
}

/// Keep `prev`'s cached values on `item` when it describes the same file
/// contents. User preferences survive edits even when provenance is unknown.
fn carry_cache(prev: &HistoryItem, item: &mut HistoryItem) {
    item.inherit_preferences(prev);
    let meta = FileMeta { created: item.created_at, modified: item.modified_at, len: item.size_bytes };
    if item.source.is_none() && item.kind == prev.kind && prev.matches_capture(meta) {
        item.source.clone_from(&prev.source);
    }
    // A new window capture brings its own birth time. Keep it so its source
    // can be verified again on the next scan.
    if prev.created_at > 0 && (item.source.is_none() || item.created_at == 0) {
        item.created_at = prev.created_at;
    }
    if item.ocr_text.is_none() && item.same_source(prev) {
        item.ocr_text.clone_from(&prev.ocr_text);
    }
    if item.dimensions().is_none() && (prev.size_bytes, prev.modified_at) == (item.size_bytes, item.modified_at) {
        item.width_px = prev.width_px;
        item.height_px = prev.height_px;
    }
}

// -- scanning -----------------------------------------------------------------------

/// What the file system says about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FileMeta {
    pub len: u64,
    /// Unix seconds.
    pub modified: u64,
    /// Unix seconds (birth time; the modification time where unavailable).
    pub created: u64,
}

impl FileMeta {
    /// Stat a regular file (`None` for folders and missing paths).
    pub fn of(path: &Path) -> Option<FileMeta> {
        Self::from_metadata(&std::fs::metadata(path).ok()?)
    }

    fn from_metadata(m: &std::fs::Metadata) -> Option<FileMeta> {
        if !m.is_file() {
            return None;
        }
        let secs = |t: std::io::Result<std::time::SystemTime>| {
            t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs())
        };
        let modified = secs(m.modified()).unwrap_or(0);
        let created = secs(m.created()).filter(|c| *c > 0).unwrap_or(modified);
        Some(FileMeta { len: m.len(), modified, created })
    }
}

/// What a file is, by extension. Hidden files are never anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClass {
    Image,
    Movie,
    Document,
}

pub fn classify(path: &Path) -> Option<FileClass> {
    let name = search_file_name(path).to_str()?;
    if name.starts_with('.') {
        return None;
    }
    let (_, ext) = name.rsplit_once('.')?;
    if ext.eq_ignore_ascii_case("png") {
        Some(FileClass::Image)
    } else if ["mp4", "mov", "m4v"].iter().any(|suffix| ext.eq_ignore_ascii_case(suffix)) {
        Some(FileClass::Movie)
    } else if ext.eq_ignore_ascii_case(crate::lumora_doc::EXTENSION) {
        Some(FileClass::Document)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Literal(String),
    Digits(usize),
    /// `Screenshot` / `Recording` (`{kind}`).
    Kind,
}

/// Recognises file stems produced by a file-name template (see
/// [`crate::filename`]), with or without a ` (2)` uniqueness suffix.
#[derive(Debug, Clone, PartialEq)]
pub struct NameMatcher {
    pieces: Vec<Piece>,
}

impl NameMatcher {
    pub fn new(template: &str) -> NameMatcher {
        let template = if template.trim().is_empty() { crate::filename::DEFAULT_TEMPLATE } else { template };
        let mut pieces = Vec::new();
        let mut lit = String::new();
        let mut rest = template;
        let d = Piece::Digits;
        let l = |s: &str| Piece::Literal(s.to_string());
        let tokens: [(&str, Vec<Piece>); 9] = [
            // `YYYY-MM-DD` and `hh.mm.ss`, as `filename::render` writes them.
            ("{date}", vec![d(4), l("-"), d(2), l("-"), d(2)]),
            ("{time}", vec![d(2), l("."), d(2), l("."), d(2)]),
            ("{YYYY}", vec![d(4)]),
            ("{MM}", vec![d(2)]),
            ("{DD}", vec![d(2)]),
            ("{hh}", vec![d(2)]),
            ("{mm}", vec![d(2)]),
            ("{ss}", vec![d(2)]),
            ("{kind}", vec![Piece::Kind]),
        ];
        'outer: while !rest.is_empty() {
            for (tok, expansion) in &tokens {
                if let Some(r) = rest.strip_prefix(tok) {
                    if !lit.is_empty() {
                        pieces.push(Piece::Literal(sanitise(&std::mem::take(&mut lit))));
                    }
                    pieces.extend(expansion.iter().cloned());
                    rest = r;
                    continue 'outer;
                }
            }
            let c = rest.chars().next().unwrap_or_default();
            lit.push(c);
            rest = &rest[c.len_utf8()..];
        }
        if !lit.is_empty() {
            pieces.push(Piece::Literal(sanitise(&lit)));
        }
        // `render` trims the result; trim the outer literals the same way.
        if let Some(Piece::Literal(s)) = pieces.first_mut() {
            *s = s.trim_start().trim_start_matches('.').trim_start().to_string();
        }
        if let Some(Piece::Literal(s)) = pieces.last_mut() {
            *s = s.trim_end().to_string();
        }
        pieces.retain(|p| !matches!(p, Piece::Literal(s) if s.is_empty()));
        NameMatcher { pieces }
    }

    /// Whether `stem` (file name without extension) was made by the
    /// template, allowing a trailing ` (N)`.
    pub fn matches(&self, stem: &str) -> bool {
        if self.pieces.is_empty() {
            return false;
        }
        let base = strip_unique_suffix(stem);
        match_pieces(&self.pieces, base) || (base != stem && match_pieces(&self.pieces, stem))
    }
}

/// `"a (2)"` → `"a"`; anything else unchanged.
fn strip_unique_suffix(stem: &str) -> &str {
    if let Some(open) = stem.rfind(" (") {
        let inner = &stem[open + 2..];
        if let Some(n) = inner.strip_suffix(')') {
            if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
                return &stem[..open];
            }
        }
    }
    stem
}

/// The same character clean-up [`crate::filename::render`] applies.
fn sanitise(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).map(|c| if c == '/' || c == ':' { '-' } else { c }).collect()
}

fn match_pieces(pieces: &[Piece], s: &str) -> bool {
    let Some((first, rest)) = pieces.split_first() else { return s.is_empty() };
    match first {
        Piece::Literal(l) => s.strip_prefix(l.as_str()).is_some_and(|r| match_pieces(rest, r)),
        Piece::Digits(n) => {
            s.len() >= *n
                && s.is_char_boundary(*n)
                && s[..*n].bytes().all(|b| b.is_ascii_digit())
                && match_pieces(rest, &s[*n..])
        }
        Piece::Kind => {
            ["Screenshot", "Recording"].iter().any(|k| s.strip_prefix(k).is_some_and(|r| match_pieces(rest, r)))
        }
    }
}

/// Pixel size from the start of a PNG file (signature + IHDR).
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
    if bytes.len() < 24 || bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Backing scale for an image file's DPI: `dpi / 72`, rounded to a whole
/// scale in 1…4 (Lumora writes 144 dpi for a 2× capture); 1× without DPI.
pub fn scale_for_dpi(dpi: Option<f64>) -> f64 {
    match dpi {
        Some(d) if d.is_finite() && d > 0.0 => (d / 72.0).round().clamp(1.0, 4.0),
        _ => 1.0,
    }
}

/// Read a screenshot's or document's pixel size from its file header.
pub fn read_dimensions(path: &Path, kind: ItemKind) -> Option<(u32, u32)> {
    use std::io::Read;
    match kind {
        ItemKind::Screenshot => {
            let mut buf = [0u8; 24];
            std::fs::File::open(path).ok()?.read_exact(&mut buf).ok()?;
            png_dimensions(&buf)
        }
        ItemKind::Document => {
            let h = crate::lumora_doc::read_header(path).ok()?;
            Some((h.image.width_px, h.image.height_px))
        }
        ItemKind::Recording => None,
    }
}

/// List Lumora's captures in `dir` (not recursive). Dimensions and OCR text
/// are left for [`HistoryIndex::refresh`] to carry over and the caller to
/// fill.
pub fn scan_folder(dir: &Path, names: &NameMatcher) -> Vec<HistoryItem> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let files: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    let present: HashSet<&Path> = files.iter().map(PathBuf::as_path).collect();
    let has = |p: &Path| present.contains(p);
    let stem_of = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = Vec::new();
    for path in &files {
        let Some(class) = classify(path) else { continue };
        let item = match class {
            FileClass::Image => {
                let doc = crate::lumora_doc::doc_path_for(path);
                let has_doc = has(&doc);
                if !has_doc && !names.matches(&stem_of(path)) {
                    continue;
                }
                FileMeta::of(path).map(|m| HistoryItem {
                    document: has_doc.then_some(doc),
                    ..HistoryItem::new(path.clone(), ItemKind::Screenshot, m)
                })
            }
            FileClass::Movie => {
                let sidecar = recording_sidecars(path).iter().any(|s| has(s));
                if !sidecar && !names.matches(&stem_of(path)) {
                    continue;
                }
                FileMeta::of(path).map(|m| HistoryItem::new(path.clone(), ItemKind::Recording, m))
            }
            FileClass::Document => {
                // Listed with its PNG when that exists.
                if files
                    .iter()
                    .any(|f| classify(f) == Some(FileClass::Image) && crate::lumora_doc::doc_path_for(f) == *path)
                {
                    continue;
                }
                FileMeta::of(path).map(|m| HistoryItem::new(path.clone(), ItemKind::Document, m))
            }
        };
        out.extend(item);
    }
    out
}

// -- grid layout ---------------------------------------------------------------------

/// Thumbnail grid geometry for the history window (points, y down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub columns: usize,
    pub cell_width: f64,
    pub cell_height: f64,
    pub gap: f64,
    pub margin: f64,
}

/// Narrowest a cell may get before a column is dropped.
pub const CELL_MIN_W: f64 = 180.0;
/// Text + buttons under the thumbnail.
pub const CELL_FOOTER_H: f64 = 72.0;

impl Grid {
    /// As many columns of at least [`CELL_MIN_W`] as fit `width`, sharing
    /// the spare width; thumbnails are 16:10.
    pub fn new(width: f64) -> Grid {
        let (gap, margin) = (16.0, 20.0);
        let usable = (width - 2.0 * margin).max(CELL_MIN_W);
        let columns = (((usable + gap) / (CELL_MIN_W + gap)).floor() as usize).max(1);
        let cell_width = (usable - gap * (columns as f64 - 1.0)) / columns as f64;
        Grid { columns, cell_width, cell_height: cell_width * 0.625 + CELL_FOOTER_H, gap, margin }
    }

    /// Height of the thumbnail part of a cell.
    pub fn thumb_height(&self) -> f64 {
        self.cell_height - CELL_FOOTER_H
    }

    /// Top-left corner of cell `index`.
    pub fn origin(&self, index: usize) -> (f64, f64) {
        let (row, col) = (index / self.columns, index % self.columns);
        (
            self.margin + col as f64 * (self.cell_width + self.gap),
            self.margin + row as f64 * (self.cell_height + self.gap),
        )
    }

    /// Document height for `count` cells (plus `extra` below them).
    pub fn content_height(&self, count: usize, extra: f64) -> f64 {
        let rows = count.div_ceil(self.columns);
        let cells = if rows == 0 { 0.0 } else { rows as f64 * self.cell_height + (rows as f64 - 1.0) * self.gap };
        2.0 * self.margin + cells + extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(len: u64, t: u64) -> FileMeta {
        FileMeta { len, modified: t, created: t }
    }

    fn item(path: &str, kind: ItemKind, t: u64) -> HistoryItem {
        HistoryItem::new(PathBuf::from(path), kind, meta(100, t))
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lumora-history-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn paths_live_in_application_support() {
        let h = Path::new("/Users/a");
        assert_eq!(index_path(h), PathBuf::from("/Users/a/Library/Application Support/Lumora/history.json"));
        assert_eq!(thumbnail_dir(h), PathBuf::from("/Users/a/Library/Application Support/Lumora/Thumbnails"));
    }

    #[test]
    fn default_template_names_match() {
        let m = NameMatcher::new(crate::filename::DEFAULT_TEMPLATE);
        assert!(m.matches("Lumora 2026-11-15 at 04.30.12"));
        assert!(m.matches("Lumora 2026-11-15 at 04.30.12 (2)"));
        assert!(!m.matches("Lumora 2026-11-15 at 04.30"));
        assert!(!m.matches("Screenshot 2026-11-15 at 04.30.12"));
        assert!(!m.matches("Lumora 2026-11-15 at 04.30.12 copy"));
        assert!(!m.matches("Lumora 2026-1x-15 at 04.30.12"));
    }

    #[test]
    fn custom_templates_match_what_render_produces() {
        use crate::filename::{render, CaptureKind, DateTimeParts};
        let t = DateTimeParts { year: 2026, month: 1, day: 2, hour: 3, minute: 4, second: 5 };
        for tpl in ["{kind}_{YYYY}{MM}{DD}-{hh}{mm}{ss}", "截图 {date} {time}", "  shot:{date}  ", "{kind}"] {
            let m = NameMatcher::new(tpl);
            for kind in [CaptureKind::Screenshot, CaptureKind::Recording] {
                let name = render(tpl, &t, kind);
                assert!(m.matches(&name), "{tpl:?} should match {name:?}");
                assert!(m.matches(&format!("{name} (12)")), "{tpl:?} with suffix");
            }
        }
        assert!(!NameMatcher::new("{kind}").matches("Video"));
        // A constant template is matched literally.
        assert!(NameMatcher::new("capture").matches("capture (3)"));
        assert!(!NameMatcher::new("capture").matches("capture 3"));
        // Empty falls back to the default.
        assert!(NameMatcher::new("  ").matches("Lumora 2026-11-15 at 04.30.12"));
    }

    #[test]
    fn png_header_dimensions() {
        let mut b = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', 0, 0, 0, 13];
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&3024u32.to_be_bytes());
        b.extend_from_slice(&1964u32.to_be_bytes());
        assert_eq!(png_dimensions(&b), Some((3024, 1964)));
        assert_eq!(png_dimensions(&b[..20]), None);
        let mut bad = b.clone();
        bad[0] = 0;
        assert_eq!(png_dimensions(&bad), None);
        let mut zero = b;
        zero[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(png_dimensions(&zero), None);
    }

    #[test]
    fn dpi_maps_to_backing_scale() {
        assert_eq!(scale_for_dpi(Some(144.0)), 2.0);
        assert_eq!(scale_for_dpi(Some(72.0)), 1.0);
        assert_eq!(scale_for_dpi(Some(216.0)), 3.0);
        assert_eq!(scale_for_dpi(Some(150.0)), 2.0);
        assert_eq!(scale_for_dpi(Some(10_000.0)), 4.0);
        assert_eq!(scale_for_dpi(Some(0.0)), 1.0);
        assert_eq!(scale_for_dpi(Some(f64::NAN)), 1.0);
        assert_eq!(scale_for_dpi(None), 1.0);
    }

    #[test]
    fn classify_by_extension_ignoring_hidden() {
        assert_eq!(classify(Path::new("/a/x.PNG")), Some(FileClass::Image));
        assert_eq!(classify(Path::new("/a/x.mov")), Some(FileClass::Movie));
        assert_eq!(classify(Path::new("/a/x.mp4")), Some(FileClass::Movie));
        assert_eq!(classify(Path::new("/a/x.lumora")), Some(FileClass::Document));
        assert_eq!(classify(Path::new("a//b.c.M4v/.")), Some(FileClass::Movie));
        assert_eq!(classify(Path::new("a/截圖.PnG/")), Some(FileClass::Image));
        assert_eq!(classify(Path::new("a/x.LuMoRa")), Some(FileClass::Document));
        assert_eq!(classify(Path::new("a/x.png.")), None);
        assert_eq!(classify(Path::new("a/x.png/..")), None);
        assert_eq!(classify(Path::new("/a/.x.lumora.123.tmp")), None);
        assert_eq!(classify(Path::new("/a/.hidden.png")), None);
        assert_eq!(classify(Path::new("/a/x.jpg")), None);
        assert_eq!(classify(Path::new("/a/x")), None);
    }

    #[test]
    fn scan_adopts_only_lumora_files() {
        let d = temp_dir("scan");
        let w = |name: &str| std::fs::write(d.join(name), b"x").unwrap();
        w("Lumora 2026-11-15 at 04.30.12.png");
        w("Lumora 2026-11-15 at 04.30.12.lumora");
        w("Lumora 2026-11-15 at 05.00.00.png");
        w("holiday.png"); // someone else's image
        w("renamed.png");
        w("renamed.lumora"); // editable → ours
        w("orphan.lumora"); // PNG deleted
        w("Lumora 2026-11-15 at 06.00.00.mp4");
        w("demo.mov");
        w("demo.events.json"); // click log → ours
        w("other.mp4");
        w(".Lumora 2026-11-15 at 07.00.00.png");
        std::fs::create_dir_all(d.join("Lumora 2026-11-15 at 08.00.00.png")).unwrap(); // a folder
        let m = NameMatcher::new(crate::filename::DEFAULT_TEMPLATE);
        let mut items = scan_folder(&d, &m);
        items.sort_by(|a, b| a.path.cmp(&b.path));
        let names: Vec<(String, ItemKind, bool)> =
            items.iter().map(|i| (i.file_name(), i.kind, i.document.is_some())).collect();
        assert_eq!(
            names,
            vec![
                ("Lumora 2026-11-15 at 04.30.12.png".into(), ItemKind::Screenshot, true),
                ("Lumora 2026-11-15 at 05.00.00.png".into(), ItemKind::Screenshot, false),
                ("Lumora 2026-11-15 at 06.00.00.mp4".into(), ItemKind::Recording, false),
                ("demo.mov".into(), ItemKind::Recording, false),
                ("orphan.lumora".into(), ItemKind::Document, false),
                ("renamed.png".into(), ItemKind::Screenshot, true),
            ]
        );
        assert!(items.iter().all(|i| i.size_bytes == 1 && i.created_at > 0));
        assert!(scan_folder(&d.join("missing"), &m).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn dimensions_from_png_and_document_headers() {
        let d = temp_dir("dims");
        let mut png = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&800u32.to_be_bytes());
        png.extend_from_slice(&600u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        std::fs::write(d.join("a.png"), &png).unwrap();
        assert_eq!(read_dimensions(&d.join("a.png"), ItemKind::Screenshot), Some((800, 600)));
        let doc = crate::lumora_doc::LumoraDoc::from_editor_state(
            &crate::annotate::Document::new(crate::geometry::Size::new(400.0, 300.0)),
            png.clone(),
            crate::lumora_doc::ImageInfo { width_px: 800, height_px: 600, scale: 2.0 },
            None,
            1,
        );
        std::fs::write(d.join("a.lumora"), doc.encode()).unwrap();
        assert_eq!(read_dimensions(&d.join("a.lumora"), ItemKind::Document), Some((800, 600)));
        assert_eq!(read_dimensions(&d.join("a.lumora"), ItemKind::Recording), None);
        assert_eq!(read_dimensions(&d.join("nope.png"), ItemKind::Screenshot), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn filter_and_search() {
        let mut shot = item("/c/Lumora 2026-11-15 at 04.30.12.png", ItemKind::Screenshot, 10);
        shot.ocr_text = Some("Invoice total 42 €\n发票号码 123".into());
        let mut edited = item("/c/plan.png", ItemKind::Screenshot, 11);
        edited.document = Some(PathBuf::from("/c/plan.lumora"));
        let movie = item("/c/Demo Recording.mp4", ItemKind::Recording, 12);
        let orphan = item("/c/old.lumora", ItemKind::Document, 13);
        assert!(shot.matches(Filter::All, ""));
        assert!(shot.matches(Filter::Screenshots, "invoice"));
        assert!(shot.matches(Filter::All, "INVOICE 42"));
        assert!(shot.matches(Filter::All, "发票"));
        assert!(shot.matches(Filter::All, "lumora 2026"));
        assert!(!shot.matches(Filter::All, "invoice receipt"), "every term must match");
        assert!(!shot.matches(Filter::Recordings, ""));
        assert!(!shot.matches(Filter::Documents, ""));
        assert!(edited.matches(Filter::Documents, "plan"));
        assert!(edited.matches(Filter::All, "lumora"));
        assert!(orphan.matches(Filter::Documents, ""));
        assert!(!orphan.matches(Filter::Screenshots, ""));
        assert!(movie.matches(Filter::Recordings, "demo"));
        assert!(!movie.matches(Filter::Screenshots, ""));
        assert_eq!(edited.editable_document(), Some(Path::new("/c/plan.lumora")));
        assert_eq!(orphan.editable_document(), Some(Path::new("/c/old.lumora")));
        assert_eq!(shot.editable_document(), None);
        assert!(!movie.is_editable() && orphan.is_editable());
        assert!(edited.wants_ocr() && !shot.wants_ocr() && !movie.wants_ocr());
    }

    #[test]
    fn history_keyword_search_matches_independent_fields_and_only_the_indexed_title() {
        let mut shot = item("hidden/shot.png", ItemKind::Screenshot, 10);
        shot.ocr_text = Some(format!("{}\nNeedle", "前".repeat(2048)));
        shot.tags.extend(["RéVision".to_owned(), "草稿".to_owned()]);
        shot.source = CaptureSource::from_window("AppName".into(), "設計 Draft".into());
        for query in ["設計", "DRA", "évi", "草", "SHOT\t設計  révi\n草稿 NEEDLE"] {
            assert!(shot.matches(Filter::All, query), "{query}");
            assert_eq!(matching_items(std::slice::from_ref(&shot), Filter::All, query).count(), 1);
        }
        for query in ["hidden", "appname", "draft草稿", "草稿révision", "needle absent"] {
            assert!(!shot.matches(Filter::All, query), "{query}");
        }
        shot.source.as_mut().unwrap().image = Some(SourceFile {
            #[cfg(unix)]
            device: 1,
            #[cfg(unix)]
            inode: 2,
            modified: std::time::UNIX_EPOCH,
            len: 3,
        });
        assert!(!shot.matches(Filter::All, "draft"));
        assert!(shot.matches(Filter::All, "草稿 needle"));
    }

    #[test]
    fn batch_search_preserves_order_and_field_boundaries() {
        let mut first = item("/hidden/Photo.PNG", ItemKind::Screenshot, 42);
        first.document = Some("/private/編輯.Lumora".into());
        first.ocr_text = Some("Invoice 截图 擷取畫面".into());
        let mut last = first.clone();
        last.created_at = 1;
        let movie = item("/hidden/Photo.mov", ItemKind::Recording, 5);
        let items = [first, movie, last];
        let ids = |filter, query: &str| matching_items(&items, filter, query).map(|i| i.created_at).collect::<Vec<_>>();
        assert_eq!(ids(Filter::All, " \t\u{3000}"), [42, 5, 1]);
        assert_eq!(ids(Filter::Documents, " PHOTO\u{3000}編輯\t截图\nINVOICE 擷取 photo "), [42, 1]);
        assert_eq!(ids(Filter::Recordings, "pHoTo"), [5]);
        for query in ["hidden", "private", "png編輯", "lumorainvoice", "photo absent"] {
            assert!(ids(Filter::All, query).is_empty(), "{query}");
        }
        assert_eq!(matching_items(&items, Filter::All, "invoice").next(), Some(&items[0]));
        let mut changed = items;
        changed[0].ocr_text = Some(String::new());
        changed[2].ocr_text = None;
        assert_eq!(matching_items(&changed, Filter::All, "invoice").count(), 0);
    }

    #[test]
    fn ocr_lowercasing_matches_unicode_including_context_and_expansion() {
        let mut mixed = String::from("ABC");
        mixed.extend('\u{3000}'..='\u{9fff}');
        mixed.push_str("XyZ");
        for text in ["", "ABC Def", &mixed, "ⰀꙀ", "İ K ÉCOLE", "ΟΣ ΟΣΑ", "𐐀🎥截圖"] {
            assert_eq!(lowercase_ocr(text), text.to_lowercase());
        }
        let mut shot = item("Example.png", ItemKind::Screenshot, 1);
        shot.ocr_text = Some("İSTANBUL ΟΣ ΟΣΑ K".into());
        assert!(shot.matches(Filter::All, "example i\u{307}stanbul ος οσα k"));
        assert!(!shot.matches(Filter::All, "istanbul"));
    }

    #[test]
    fn ocr_blocks_preserve_utf8_expansion_and_word_context() {
        for offset in 0..128 {
            let pad = "X".repeat(offset);
            for word in ["İ", "AΣ", "AΣ'B", "A'Σ", "𐐀", "K", "截圖", "İΣ 截图 ΟΣ", "Σ\u{301}A"] {
                let text = format!("{} {pad}{word}{} {}", "Hi 截图 ".repeat(12), "畫".repeat(24), "Z ".repeat(64));
                assert_eq!(lowercase_ocr(&text), text.to_lowercase(), "{word} at {offset}");
            }
            let unbroken = format!("{pad}AΣ{}B", "'".repeat(130));
            assert_eq!(lowercase_ocr(&unbroken), unbroken.to_lowercase());
        }
    }

    #[test]
    fn ocr_prefilters_cover_unicode_lowercase_mappings() {
        // Guard the shortcuts against changes to Rust's Unicode tables.
        for c in '\u{80}'..=char::MAX {
            let mut lower = c.to_lowercase();
            let first = lower.next().unwrap();
            if !needs_unicode_case(c.encode_utf8(&mut [0; 4]).as_bytes()[0]) {
                assert_eq!(first, c);
                assert_eq!(lower.next(), None);
            } else if first.is_ascii() || lower.any(|v| v.is_ascii()) {
                match c {
                    'İ' => assert_eq!(c.to_lowercase().to_string(), "i\u{307}"),
                    'K' => assert_eq!(c.to_lowercase().to_string(), "k"),
                    _ => panic!("unhandled ASCII output from {c:?}"),
                }
            }
        }
    }

    #[test]
    fn single_term_ocr_and_name_shortcuts_match_lowercased_fields() {
        let mut shot = item("/ignored/樣本.PNG", ItemKind::Screenshot, 1);
        shot.document = Some("/ignored/計畫.LUMORA".into());
        for text in ["Photo截图ABC", "截圖 123", "ÉTÉ ΟΣ ΟΣΑ", "xİZ Key AKB"] {
            shot.ocr_text = Some(text.to_owned());
            let fields = ["樣本.png".to_owned(), "計畫.lumora".to_owned(), text.to_lowercase()];
            for term in [
                "樣本",
                "計畫",
                "截圖",
                "截图",
                "截图abc",
                "o截图",
                "未找到",
                "截圖1",
                "été",
                "ος",
                "οσα",
                "xi",
                "xiz",
                "xi\u{307}z",
                "key",
                "akb",
                "計畫截圖",
            ] {
                let expected = fields.iter().any(|field| field.contains(term));
                assert_eq!(shot.matches(Filter::All, term), expected, "{text} / {term}");
            }
        }
    }

    #[test]
    fn ascii_ocr_filter_only_rejects_impossible_matches() {
        for offset in [0, 1, 60, 61, 62, 63, 64, 127, 128] {
            let pad = "截圖".repeat(2) + &".".repeat(offset);
            // Same endpoints, punctuation sharing bit 5, and mappings
            // inside the unpaired suffix all need the exact result.
            for (text, term, expected) in [
                ("NeEdLe", "needle", true),
                ("nature", "needle", false),
                ("@b[", "`b{", false),
                ("xK", "xk", true),
                ("abcK", "abck", true),
                ("İ", "i", true),
                ("KELVIN", "kelvin", true),
                ("ΣΟΣ", "σος", true),
                ("ΣΟΣ", "σοσ", false),
            ] {
                let text = format!("{pad}{text}");
                assert_eq!(ocr_contains(&text, term, &mut None), expected, "{term} at {offset}");
            }
        }
        for len in [2, 63, 64, 65, 129] {
            let term = "a".repeat(len);
            let text = format!("畫{}", "A".repeat(len));
            assert!(ocr_contains(&text, &term, &mut None));
            assert!(!ocr_contains(&term[..len - 1], &term, &mut None));
        }
    }

    #[test]
    fn ocr_fast_paths_leave_the_lowercase_buffer_lazy() {
        let text = "Screenshot 截图 擷取畫面 ".repeat(16);
        let mut lower = None;
        assert!(!ocr_contains(&text, "summary", &mut lower));
        assert!(ocr_contains(&text, "screen", &mut lower));
        assert!(!ocr_contains("İstanbul ΟΣ Kelvin", "needle", &mut lower));
        assert!(!ocr_contains("xİZ", "xiz", &mut lower));
        assert!(lower.is_none());
        assert!(ocr_contains("abcK", "abck", &mut lower));
        assert_eq!(lower.as_deref(), Some("abck"));
    }

    #[test]
    fn single_byte_matches_do_not_need_a_lowercase_buffer() {
        for byte in 0..=127u8 {
            let term = char::from(byte).to_ascii_lowercase().to_string();
            // Flipping bit 5 also pairs distinct punctuation, such as [ and {.
            for candidate in [byte, byte ^ 0x20] {
                let name = [candidate];
                let expected = candidate.eq_ignore_ascii_case(&byte);
                assert_eq!(ascii_name_contains(&name, term.as_bytes()), expected);
                let text = format!("{}{}", "圖".repeat(32), char::from(candidate));
                let mut lowered = None;
                assert_eq!(ocr_contains(&text, &term, &mut lowered), expected);
                assert!(lowered.is_none());
            }
        }
        for text in ["", "İ", "K", "ÉΣ", "iK", "Ｋ"] {
            for term in ["i", "k", "e"] {
                let mut lowered = None;
                assert_eq!(ocr_contains(text, term, &mut lowered), text.to_lowercase().contains(term));
                assert!(lowered.is_none());
            }
        }
    }

    #[test]
    fn late_ascii_matches_verify_the_suffix_and_keep_the_interior_fallback() {
        let pad = "畫".repeat(32);
        for len in [2, 3, 63, 64] {
            let term = "a".repeat(len);
            let text = format!("{pad}{}", term.to_uppercase());
            let mut lowered = None;
            assert!(ocr_contains(&text, &term, &mut lowered));
            assert!(lowered.is_none());
            assert!(ocr_contains(&format!("{text}末"), &term, &mut None));
        }
        // A possible pair earlier in the text still needs exact verification.
        // The last three bytes of 畫X begin inside a UTF-8 character.
        for (suffix, term) in [("畫X", "abx"), ("A[X", "a{x"), ("aKX", "akx")] {
            let text = format!("a!x{pad}{suffix}");
            assert_eq!(ocr_contains(&text, term, &mut None), text.to_lowercase().contains(term));
        }
    }

    #[test]
    fn search_file_name_matches_path_components() {
        for parent in ["", "/", "./", "../", "ignored//", "截图/./", "歷史/../"] {
            for name in ["", ".", "..", "...", ".hidden", "Photo.PNG", "計畫.lumora", "a\\b"] {
                for suffix in ["", "/", "/.", "//./", "/.."] {
                    let path = PathBuf::from(format!("{parent}{name}{suffix}"));
                    assert_eq!(search_file_name(&path), path.file_name().unwrap_or_default(), "{path:?}");
                }
            }
        }
    }

    #[test]
    fn ascii_candidates_verify_case_and_punctuation_at_start_and_inside() {
        for byte in 0..=127u8 {
            let bytes = [b'.', byte, b'B'];
            for first in [byte, byte ^ 0x20] {
                let needle = [first, b'b'];
                let expected = byte.eq_ignore_ascii_case(&first);
                assert_eq!(starts_with_ascii(&bytes[1..], &needle), expected);
                assert_eq!(contains_ascii_after_start(&bytes, &needle), expected);
            }
        }
    }

    #[test]
    fn single_ascii_queries_keep_name_and_unicode_fallbacks() {
        let mut shot = item("ignored/Photo.PNG", ItemKind::Screenshot, 1);
        shot.document = Some("ignored/Plan.LUMORA".into());
        for len in [1, 2, 63, 64, 65] {
            let prefix = "A".repeat(len);
            let text = format!("{prefix}@b[ Key xİz");
            let lower = text.to_lowercase();
            shot.ocr_text = Some(text);
            for query in [&prefix[..], "a@B", "KEY", "xI", "xiz", "photo", "PLAN", "ignored", "a[b"] {
                let term = query.to_lowercase();
                let expected = [lower.as_str(), "photo.png", "plan.lumora"].iter().any(|field| field.contains(&term));
                assert_eq!(shot.matches(Filter::All, query), expected, "{len} / {query}");
            }
        }
    }

    #[test]
    fn search_shortcuts_match_whole_field_lowercasing() {
        for len in [1, 4, 62, 63, 64, 65, 96] {
            let path = format!("{}Z", "A".repeat(len - 1));
            let mut shot = item(&path, ItemKind::Screenshot, 1);
            shot.document = Some("EdIt-計畫.LUMORA".into());
            let text = format!("{} İstanbul ΟΣ ΟΣΑ KELVIN 𐐀", "Photo 截图 ".repeat(24));
            shot.ocr_text = Some(text.clone());
            let fields = [path.to_lowercase(), "EdIt-計畫.LUMORA".to_lowercase(), text.to_lowercase()];
            for query in [
                "",
                &path,
                "aZ",
                "z edit 截图",
                "Z計畫",
                "ｚ",
                "Z 计划",
                "計畫 PHOTO",
                "截图 kelvin",
                "photo 截图",
                "截圖",
                "İst ος",
                "ist",
                "ΟΣΑ",
                "𐐨",
                "Α",
                "截圖 z",
                "z edit z",
                "截图 absent",
            ] {
                let expected = query.split_whitespace().all(|term| {
                    let lower = term.to_lowercase();
                    fields.iter().any(|field| field.contains(&lower))
                });
                assert_eq!(shot.matches(Filter::All, query), expected, "{len} {query}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_search_handles_lossy_file_names() {
        use std::os::unix::ffi::OsStrExt;
        let mut shot = item("/", ItemKind::Screenshot, 1);
        shot.path = std::ffi::OsStr::from_bytes(b"/a/A\xff.png").into();
        assert_eq!(shot.file_name_lossy(), "A�.png");
        shot.document = Some(std::ffi::OsStr::from_bytes(b"/b/B\xfe.lumora").into());
        assert_eq!(matching_items(&[shot], Filter::Documents, "a� B�").count(), 1);
    }

    #[test]
    fn tile_name_borrows_utf8_and_handles_missing_components() {
        let shot = item("/c/截圖 {1}.png", ItemKind::Screenshot, 1);
        assert!(matches!(shot.file_name_lossy(), Cow::Borrowed("截圖 {1}.png")));
        assert_eq!(shot.file_name(), "截圖 {1}.png");
        assert_eq!(item("/", ItemKind::Screenshot, 1).file_name_lossy(), "");
    }

    #[test]
    fn files_include_document_and_recording_sidecars() {
        let mut shot = item("/c/a.png", ItemKind::Screenshot, 1);
        shot.document = Some(PathBuf::from("/c/a.lumora"));
        assert_eq!(shot.files(), vec![PathBuf::from("/c/a.png"), PathBuf::from("/c/a.lumora")]);
        let movie = item("/c/m.mp4", ItemKind::Recording, 1);
        assert_eq!(
            movie.files(),
            vec![
                PathBuf::from("/c/m.mp4"),
                PathBuf::from("/c/m.events.json"),
                PathBuf::from("/c/m.steps.json"),
                PathBuf::from("/c/m.tutorial"),
                PathBuf::from("/c/m.transcript.json"),
            ]
        );
    }

    #[test]
    fn retention_selects_only_older_items() {
        let now = 1_000 * DAY;
        let items = vec![
            item("/a", ItemKind::Screenshot, now - 31 * DAY),
            item("/b", ItemKind::Screenshot, now - 30 * DAY),
            item("/c", ItemKind::Recording, now - 91 * DAY),
            item("/d", ItemKind::Screenshot, now + 5), // clock skew: never expired
        ];
        assert!(expired(&items, now, Retention::KeepAll).is_empty());
        let e30: Vec<&Path> = expired(&items, now, Retention::Days30).iter().map(|i| i.path.as_path()).collect();
        assert_eq!(e30, vec![Path::new("/a"), Path::new("/c")]);
        let e90: Vec<&Path> = expired(&items, now, Retention::Days90).iter().map(|i| i.path.as_path()).collect();
        assert_eq!(e90, vec![Path::new("/c")]);
    }

    #[test]
    fn sorted_banner_agrees_with_strict_age_check_at_all_boundaries() {
        let mut index = HistoryIndex::default();
        for t in [0, 1, 10 * DAY - 1, 10 * DAY, 10 * DAY, 10 * DAY + 1, 70 * DAY, u64::MAX] {
            index.items.push(item(&t.to_string(), ItemKind::Screenshot, t));
        }
        index.sort();
        for now in [0, 30 * DAY, 30 * DAY + 1, 40 * DAY, 100 * DAY, 100 * DAY + 1, u64::MAX] {
            for retention in Retention::ALL {
                for end in 0..=index.items.len() {
                    let items = &index.items[..end];
                    let expected = items
                        .iter()
                        .filter(|i| retention.days().is_some_and(|d| now.saturating_sub(i.created_at) > d * DAY))
                        .count();
                    assert_eq!(expired_count_sorted(items, now, retention), expected);
                    assert_eq!(expired(items, now, retention).len(), expected);
                }
            }
        }
    }

    #[test]
    fn trash_selection_borrows_first_match_in_request_order() {
        let mut shot = item("/a.png", ItemKind::Screenshot, 2);
        shot.document = Some("/a.lumora".into());
        shot.ocr_text = Some("x".repeat(OCR_TEXT_MAX_CHARS));
        let rows = [shot, item("/b.mov", ItemKind::Recording, 1), item("/a.png", ItemKind::Screenshot, 0)];
        let paths = ["/b.mov", "/missing", "/a.lumora", "/a.png", "/b.mov"].map(PathBuf::from);
        let selected = selected_for_trash(&rows, &paths);
        assert_eq!(selected.len(), 2);
        assert!(std::ptr::eq(selected[0], &rows[1]));
        assert!(std::ptr::eq(selected[1], &rows[0]));
        assert_eq!(selected_for_trash(&rows, &paths[..1]), [&rows[1]]);
        assert!(selected_for_trash(&rows, &paths[1..2]).is_empty());
        assert!(selected_for_trash(&rows, &[]).is_empty());
        assert!(selected_for_trash(&[], &paths).is_empty());
    }

    #[test]
    fn single_cleanup_matches_path_equality_for_first_hit_and_all_removals() {
        let aliases = ["a/./b.png", "a//b.png/", "a/b.png/.", "a/b.png", "a//b.png", "a/././b.png"];
        let similar = ["a/long-b.png", "b.png", "/a/b.png", "a/b.lumora", "other/b.png", "a/B.png"];
        let special =
            ["", ".", "..", "/", "a", "./a", "a/", "a/.", "a/..", "a/图.png", "a/.hidden", "a/end.", "a/.../"];
        let mut paths: Vec<_> = aliases.into_iter().chain(similar).chain(special).map(PathBuf::from).collect();
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            for raw in [b"a/\xff.png" as &[u8], b"a/\xfe.png", b"a/./\xff.png/."] {
                paths.push(std::ffi::OsStr::from_bytes(raw).into());
            }
        }
        let mut index = HistoryIndex::default();
        for (n, path) in paths.iter().enumerate() {
            let mut row = HistoryItem::new(
                path.clone(),
                ItemKind::Screenshot,
                FileMeta { created: n as u64, modified: 0, len: 0 },
            );
            row.document = Some("sidecar.lumora".into());
            row.ocr_text = Some(n.to_string());
            index.items.push(row);
        }
        assert!(find_primary(&[], &paths[0]).is_none());
        paths.extend(["sidecar.lumora".into(), "missing.png".into(), "a/../b.png".into()]);
        for path in paths {
            let expected = index.items.iter().find(|row| row.path == path);
            assert_eq!(index.get(&path), expected);
            assert_eq!(selected_for_trash(&index.items, std::slice::from_ref(&path)), expected.as_slice());
            let mut remaining = index.clone();
            assert_eq!(remaining.remove_many(std::slice::from_ref(&path)), expected.is_some());
            assert!(remaining.items.iter().eq(index.items.iter().filter(|row| row.path != path)));
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_bounds_collisions_and_preserves_the_first_request() {
        let paths: Vec<_> = (0..65).map(|i| PathBuf::from(format!("shot-{i:04}.png"))).collect();
        assert!(SuffixIndex::new(&paths).is_some());
        for other in ["dir/a", "dir/..", ""] {
            assert!(SuffixIndex::new(&[paths[0].clone(), other.into()]).is_none());
        }

        let mut same: Vec<_> = (0..8).map(|i| PathBuf::from(format!("{i}/same.png"))).collect();
        assert!(SuffixIndex::new(&same).is_none());
        same.push("shot-0000.png".into());
        let index = SuffixIndex::new(&same).unwrap();
        for (i, path) in same.iter().enumerate() {
            assert_eq!(index.slot(path), Some(i));
        }
        assert_eq!(index.slot(Path::new("8/same.png")), None);
        same.push("8/same.png".into());
        same.push("1//./same.png/".into());
        assert!(SuffixIndex::new(&same).is_none());
        let rows = [item("2/same.png", ItemKind::Screenshot, 1), item("1/same.png", ItemKind::Screenshot, 2)];
        assert_eq!(selected_for_trash(&rows, &same), [&rows[1], &rows[0]]);
        let mut remaining = HistoryIndex::default();
        remaining.items.extend(rows);
        assert!(remaining.remove_many(&same));
        assert!(remaining.items.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn batch_suffix_uses_only_filename_bytes_and_checks_aliases_against_path_equality() {
        use std::os::unix::ffi::OsStrExt;

        let raw = PathBuf::from(std::ffi::OsStr::from_bytes(b"a/\xff-01234567"));
        for width in 4..=9 {
            let name = &"123456789"[..width];
            let paths = [
                PathBuf::from(format!("a//./{name}/.")),
                "b/ending.".into(),
                format!("a/{name}").into(),
                raw.clone(),
                "missing.png".into(),
                "else/01234567".into(),
            ];
            let lookup = SuffixIndex::new(&paths).unwrap();
            for path in [
                raw.join("."),
                format!("a/{name}").into(),
                format!("a/{name}//").into(),
                format!("other/{name}").into(),
                format!("./a/{name}").into(),
                format!("a/../a/{name}").into(),
                "b/ending.//.".into(),
                "else/./01234567".into(),
                "01234567".into(),
                "a".into(),
                "..".into(),
                "".into(),
            ] {
                assert_eq!(lookup.slot(&path), paths.iter().position(|p| p == &path));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_and_export_windows_keep_days_even_when_the_first_two_match() {
        let mut paths: Vec<PathBuf> =
            (1..=12).map(|day| format!("shots/Lumora 2026-01-{day:02} at 12.00.00.png").into()).collect();
        let rows: Vec<_> = paths.iter().map(|p| item(p.to_str().unwrap(), ItemKind::Screenshot, 5)).collect();
        paths.insert(1, "shots/Lumora 2026-02-01 at 12.00.00.png".into());
        // The first two alone suggest a window that collapses all January rows.
        for _ in 0..paths.len() {
            let index = SuffixIndex::new(&paths).expect("cross-month window");
            assert!(matches!(index.window, PathWindow::BeforeEnding(_)));
            let expected: Vec<_> = paths.iter().filter_map(|p| rows.iter().find(|r| r.path == *p)).collect();
            assert_eq!(selected_for_trash(&rows, &paths), expected);
            let mut history = HistoryIndex::default();
            history.items.clone_from(&rows);
            assert!(history.remove_many(&paths));
            assert!(history.items.is_empty());
            let hits = index.export_hits(&rows);
            assert_eq!(hits.len(), rows.len());
            for ((slot, row), expected) in hits.iter().zip(&rows) {
                assert_eq!(paths[*slot], expected.path);
                assert_eq!(row.path, expected.path);
            }
            paths.rotate_left(1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_shared_ending_selects_first_alias_and_removes_every_matching_row() {
        use std::os::unix::ffi::OsStrExt;

        let raw = PathBuf::from(std::ffi::OsStr::from_bytes(b"shots/\xff-Screen.png"));
        let paths = [
            PathBuf::from("shots//./2026-12-28-Screen.png/."),
            "shots/2026-12-27-Screen.png".into(),
            "shots/2026-12-28-Screen.png".into(),
            raw.join("."),
            "shots/missing-Screen.png".into(),
        ];
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::BeforeEnding(_)));
        assert_eq!(lookup.entries.len(), 4);
        let mut index = HistoryIndex::default();
        for (i, path) in [
            raw,
            "shots/./2026-12-27-Screen.png/".into(),
            "else/2026-12-28-Screen.png".into(),
            "shots/2026-12-28-Screen.png".into(),
            "shots//2026-12-28-Screen.png/.".into(),
            "shots/2025-12-28-Screen.png".into(),
            "x".into(),
            "".into(),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(&path), paths.iter().position(|p| p == &path));
            let mut row = HistoryItem::new(path, ItemKind::Screenshot, meta(100, i as u64));
            row.document = Some(paths[1].clone());
            row.ocr_text = Some(i.to_string());
            index.items.push(row);
        }
        let rows = &index.items;
        let selected = selected_for_trash(rows, &paths);
        assert_eq!(selected, [&rows[3], &rows[1], &rows[0]]);
        assert!(std::ptr::eq(selected[0], &rows[3]));
        let kept = [2, 5, 6, 7].map(|i| rows[i].clone());
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_window_stays_inside_shortest_name_and_bounds_collisions() {
        let name = "abcdefghi1234567.";
        for width in 8..=name.len() {
            let short = &name[name.len() - width..];
            let paths = [
                PathBuf::from("a/2026-12-28-1234567."),
                "a/2026-12-27-1234567.".into(),
                format!("a//./{short}/.").into(),
            ];
            let window = SuffixIndex::new(&paths);
            if width == 8 {
                assert!(window.is_none());
                continue;
            }
            let lookup = window.unwrap();
            for p in &paths {
                let name = p.file_name().unwrap();
                let alias = Path::new("a").join(name);
                assert_eq!(lookup.slot(&alias), paths.iter().position(|p| p == &alias));
                assert_eq!(lookup.slot(&Path::new("b").join(name)), None);
            }
        }
        let mut paths: Vec<PathBuf> = (0..=8).map(|i| format!("a/{i}-same-2026-Screen.png").into()).collect();
        paths.insert(0, "a/other-2025-Screen.png".into());
        assert!(SuffixIndex::new(&paths).is_none());
        let row = item("a/7-same-2026-Screen.png", ItemKind::Screenshot, 1);
        assert_eq!(selected_for_trash(std::slice::from_ref(&row), &paths), [&row]);
        let mut index = HistoryIndex::default();
        index.items.push(row);
        assert!(index.remove_many(&paths));
        assert!(index.items.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn batch_shared_folder_keeps_raw_first_matches_and_removes_all_aliases() {
        use std::os::unix::ffi::OsStrExt;

        let path = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            path(b"shots/char\xff/Shared/photo./"),
            path(b"shots/alpha//./Shared/./photo."),
            path(b"shots/char\xff/Shared/photo."),
            path(b"shots/missing/Shared/photo."),
        ];
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Folder { ref shared, .. } if shared.as_ref() == [6]));
        assert_eq!(lookup.entries.len(), 3);
        let mut index = HistoryIndex::default();
        for (i, p) in [
            path(b"shots/alpha/Shared/photo."),
            path(b"shots/alpha/../Shared/photo."),
            path(b"shots/char\xff//././Shared//./photo.//./."),
            path(b"other/char\xff/Shared/photo."),
            path(b"shots/alphaXShared/photo."),
            path(b"shots/alpha/SharedXphoto."),
            path(b"shots/char\xff/Shared/photo."),
            path(b"shots/alpha/Shared/photo./."),
            path(b"photo."),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(&p), paths.iter().position(|request| request == &p));
            let mut row = HistoryItem::new(p, ItemKind::Screenshot, meta(100, i as u64));
            row.document = Some(paths[0].clone());
            row.ocr_text = Some(i.to_string());
            index.items.push(row);
        }
        let rows = &index.items;
        let selected = selected_for_trash(rows, &paths);
        assert_eq!(selected.len(), 2);
        assert!(std::ptr::eq(selected[0], &rows[2]));
        assert!(std::ptr::eq(selected[1], &rows[0]));
        let kept = [1, 3, 4, 5, 8].map(|i| rows[i].clone());
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_deep_folders_preserve_request_order_and_remove_all_aliases() {
        let paths = ["a/02/x/Y/Z/same.png", "a/01//x/./Y/Z/same.png", "a/02/x/Y//Z/same.png/."].map(PathBuf::from);
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert_eq!(lookup.entries.len(), 2);
        let mut index = HistoryIndex::default();
        for (n, path) in [
            "a/01/x/Y/Z/same.png/.",
            "b/02/x/Y/Z/same.png",
            "a/02//./x/Y/./Z//same.png",
            "a/01/x/Y/Z/same.png",
            "a/02/x/../Z/same.png",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(Path::new(path)), paths.iter().position(|p| p == Path::new(path)));
            index.items.push(item(path, ItemKind::Screenshot, n as u64));
        }
        let rows = &index.items;
        assert_eq!(selected_for_trash(rows, &paths), [&rows[2], &rows[0]]);
        let kept = [rows[1].clone(), rows[4].clone()];
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
    }

    #[cfg(unix)]
    #[test]
    fn indexed_alias_comparison_agrees_with_unix_paths() {
        use std::os::unix::ffi::OsStrExt;
        let paths: &[&[u8]] = &[
            b"",
            b"/",
            b"//",
            b"/.",
            b".",
            b"./.",
            b"./",
            b"..",
            b"../.",
            b"./..",
            b"/..",
            b"a",
            b"/a",
            b"//./a//.",
            b"./a",
            b"././a/",
            b"a/.",
            b"a/..",
            b"a//./../",
            b"a/../b",
            b"a/b",
            b"a//./b/.",
            b"a/.//.///./b//./c/.",
            b"a/b//./c",
            b"a/b/cd",
            b"a//./.b",
            b"a//./.././b",
            b"/./a//./b",
            b"/a/b",
            b"./a//./b",
            b"./a/b",
            b"b",
            b"a./b",
            b"a/.b",
            b"a/.../b",
            b"a\\b",
            b"a/\xff.png",
            b"a//./\xff.png/.",
            b"a/\xfe.png",
            b"a/\0.png",
            b"a//\0.png/",
        ];
        for &a in paths {
            for &b in paths {
                let a = Path::new(std::ffi::OsStr::from_bytes(a));
                let b = Path::new(std::ffi::OsStr::from_bytes(b));
                assert_eq!(indexed_alias_eq(a, b), a == b, "{a:?} vs {b:?}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn export_folder_checks_the_shortest_key_and_literal_suffix() {
        let folder = |i: usize| format!("shots/{i:0width$}/A/Images/same.png", width = 2 + i % 10);
        let mut paths: HashSet<PathBuf> = (0..63).map(|i| folder(i).into()).collect();
        assert!(SuffixIndex::export_folder(&paths).is_none());
        paths.insert(folder(63).into());
        let (window, width) = SuffixIndex::export_folder(&paths).unwrap();
        assert_eq!(width, 2);
        assert!(matches!(window, PathWindow::Folder { name_len: 8, shared, skip: 0 } if *shared == [6, 1]));

        for extra in [
            "shots/7/A/Images/same.png",
            "shots/77//A/Images/same.png",
            "shots/77/./A/Images/same.png",
            "shots/77/A/Images/other.png",
            "shots/77/A/Images/same.png/.",
        ] {
            let mut mixed = paths.clone();
            mixed.insert(extra.into());
            assert!(SuffixIndex::export_folder(&mixed).is_none(), "{extra}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn export_folder_defers_shared_endings_to_the_shifted_window() {
        let paths: HashSet<PathBuf> = (0..64).map(|i| format!("shots/{i:03}-processed/A/same.png").into()).collect();
        assert!(SuffixIndex::export_folder(&paths).is_none());
        let (window, _) = SuffixIndex::window(paths.iter()).unwrap();
        assert!(matches!(window, PathWindow::Folder { skip: 5, .. }));
    }

    #[cfg(unix)]
    #[test]
    fn batch_folder_window_uses_all_dates_regardless_of_request_order() {
        let mut paths: Vec<PathBuf> =
            (1..=12).map(|day| format!("shots/2026-01-{day:02}-processed/Shared/Images/shot.png").into()).collect();
        let rows: Vec<_> = paths.iter().map(|p| item(p.to_str().unwrap(), ItemKind::Screenshot, 1)).collect();
        paths.insert(1, "shots/2026-02-01-processed/Shared/Images/shot.png".into());
        for _ in 0..paths.len() {
            let lookup = SuffixIndex::new(&paths).unwrap();
            assert!(matches!(lookup.window, PathWindow::Folder { skip: 10, .. }));
            let expected: Vec<_> = paths.iter().filter_map(|p| rows.iter().find(|r| r.path == *p)).collect();
            assert_eq!(selected_for_trash(&rows, &paths), expected);
            let mut index = HistoryIndex::default();
            index.items.clone_from(&rows);
            assert!(index.remove_many(&paths));
            assert!(index.items.is_empty());
            paths.rotate_left(1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_folder_ending_stays_inside_shortest_raw_name_and_checks_full_paths() {
        use std::os::unix::ffi::OsStrExt;
        let path = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            path(b"a/\xff-processed/./X/Y/shot.png/."),
            path(b"a/longer-processed//X/Y/shot.png"),
            path(b"a/\xff-processed/X/Y/shot.png"),
            path(b"a/missing-processed/X/Y/shot.png"),
        ];
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Folder { skip: 3, .. }));
        assert_eq!(lookup.entries.len(), 3);
        let mut index = HistoryIndex::default();
        for (n, p) in [
            path(b"a/longer-processed/X/./Y/shot.png/"),
            path(b"b/\xff-processed/X/Y/shot.png"),
            path(b"a/\xff-processed//X/./Y//shot.png"),
            path(b"a/\xff-processed/X/../shot.png"),
            path(b"a/\xff-processed/X/Y/shot.png"),
            path(b"a/\xff-procesXYZ/X/Y/shot.png"),
            path(b"X/Y/shot.png"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(&p), paths.iter().position(|request| request == &p));
            index.items.push(HistoryItem::new(p, ItemKind::Screenshot, meta(1, n as u64)));
        }
        let rows = &index.items;
        assert_eq!(selected_for_trash(rows, &paths), [&rows[2], &rows[0]]);
        let kept = [1, 3, 5, 6].map(|i| rows[i].clone());
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_folder_collision_retries_a_distinct_ancestor() {
        let paths: Vec<_> =
            (0..64).map(|i| format!("shots/{i:04}/{:02}-processed/Shared/photo.png", i % 4).into()).collect();
        // The shared export builder must still decline this shifted collision.
        let (window, width) = SuffixIndex::window(paths.iter()).unwrap();
        assert!(SuffixIndex::from_window(&paths, window, width).is_none());
        let lookup = SuffixIndex::new(&paths).expect("distinct ancestor keys");
        assert!(matches!(lookup.window, PathWindow::Ancestor { .. }));
        assert_eq!(lookup.entries.len(), paths.len());

        let rows: Vec<_> =
            paths.iter().rev().map(|path| item(path.to_str().unwrap(), ItemKind::Screenshot, 1)).collect();
        let selected = selected_for_trash(&rows, &paths);
        assert_eq!(selected.len(), paths.len());
        assert!(selected.iter().zip(rows.iter().rev()).all(|(actual, expected)| std::ptr::eq(*actual, expected)));

        let mut index = HistoryIndex { items: rows, ..HistoryIndex::default() };
        assert!(index.remove_many(&paths));
        assert!(index.items.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn batch_ancestor_handles_mixed_width_aliases_and_checks_the_full_path() {
        let paths = [
            "shots/002-processed/Archive/East/Shared/photo.png",
            "shots/001-processed//Archive/./North/Shared/photo.png/.",
            "shots/002-processed/Archive/./East/Shared//photo.png/",
            "shots/003-processed/Archive/East/Shared/photo.png",
        ]
        .map(PathBuf::from);
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Ancestor { skip: 5, .. }));
        assert_eq!(lookup.entries.len(), 3);
        let mut index = HistoryIndex::default();
        for (i, path) in [
            "shots/001-processed/Archive/North/Shared/photo.png",
            "shots/002-processed/Archive/West/Shared/photo.png",
            "shots/002-processed//Archive/East/./Shared/photo.png/.",
            "other/002-processed/Archive/East/Shared/photo.png",
            "shots/002-processed/Archive/East/Shared/photo.png",
            "photo.png",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(Path::new(path)), paths.iter().position(|p| p == Path::new(path)));
            index.items.push(item(path, ItemKind::Screenshot, i as u64));
        }
        let rows = &index.items;
        let selected = selected_for_trash(rows, &paths);
        assert_eq!(selected.len(), 2);
        assert!(std::ptr::eq(selected[0], &rows[2]));
        assert!(std::ptr::eq(selected[1], &rows[0]));
        let kept = [1, 3, 5].map(|i| rows[i].clone());
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_second_folder_collision_uses_a_distinct_third_folder() {
        let paths: Vec<_> =
            (0..64).map(|i| format!("shots/{i:04}/set-{:02}/day-{:02}/photo.png", i / 4 % 4, i % 4).into()).collect();
        for requests in [&paths[..5], &paths[..]] {
            let lookup = SuffixIndex::new(requests).unwrap();
            assert!(matches!(lookup.window, PathWindow::Ancestor { ref levels, .. } if levels.len() == 2));
            for (slot, path) in requests.iter().enumerate() {
                assert_eq!(lookup.slot(path), Some(slot));
            }
        }
        let (window, width) = SuffixIndex::window(paths.iter()).unwrap();
        assert!(SuffixIndex::from_window(&paths, window, width).is_none());
        let mut index = HistoryIndex::default();
        for i in [63, 1, 0, 1] {
            index.items.push(HistoryItem::new(paths[i].clone(), ItemKind::Screenshot, meta(1, i as u64)));
        }
        let rows = &index.items;
        assert_eq!(selected_for_trash(rows, &paths), [&rows[2], &rows[1], &rows[0]]);
        assert!(index.remove_many(&paths));
        assert!(index.items.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn batch_third_folder_handles_aliases_mixed_widths_and_shifted_keys() {
        use std::os::unix::ffi::OsStrExt;
        let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/Images/photo.png"),
            raw(b"shots/001-processed//Archive/./North/Shared/June/Images/photo.png/."),
            raw(b"shots/\xff02-processed/Archive//East/./Shared/May/Images/photo.png/"),
            raw(b"shots/003-processed/Archive/East/Shared/May/Images/photo.png"),
        ];
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Ancestor { skip: 5, ref levels, .. } if levels.len() == 5));
        assert_eq!(lookup.entries.len(), 3);
        let mut index = HistoryIndex::default();
        for (i, path) in [
            raw(b"shots/001-processed/Archive/North/Shared/June/Images/photo.png"),
            raw(b"shots/\xff02-processed/Archive/West/Shared/May/Images/photo.png"),
            raw(b"shots/\xff02-processed//Archive/East/Shared//May/./Images/photo.png/."),
            raw(b"other/\xff02-processed/Archive/East/Shared/May/Images/photo.png"),
            paths[0].clone(),
            raw(b"photo.png"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(lookup.slot(&path), paths.iter().position(|request| *request == path));
            index.items.push(HistoryItem::new(path, ItemKind::Screenshot, meta(1, i as u64)));
        }
        let rows = &index.items;
        let selected = selected_for_trash(rows, &paths);
        assert_eq!(selected.len(), 2);
        assert!(std::ptr::eq(selected[0], &rows[2]));
        assert!(std::ptr::eq(selected[1], &rows[0]));
        let kept = [1, 3, 5].map(|i| rows[i].clone());
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_fourth_folder_reuses_cursors_and_checks_the_full_path() {
        use std::os::unix::ffi::OsStrExt;
        let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/aa/Images/photo.png"),
            raw(b"shots/001-processed//Archive/./North/Shared/June/bb/Images/photo.png/."),
            raw(b"shots/\xff02-processed/Archive//East/Shared/May/./aa/Images/photo.png/"),
            raw(b"shots/003-processed/Archive/East/Shared/May/aa/Images/photo.png"),
            raw(b"shots/004-processed/Archive/North/Shared/June/bb/Images/photo.png"),
        ];
        let candidates = [
            raw(b"shots/001-processed/Archive/North/Shared/June/bb/Images/photo.png"),
            raw(b"shots/\xff02-processed/Archive/West/Shared/May/aa/Images/photo.png"),
            raw(b"shots/\xff02-processed//Archive/./East/Shared//May/aa/Images/photo.png/."),
            raw(b"other/001-processed/Archive/North/Shared/June/bb/Images/photo.png"),
            paths[0].clone(),
            raw(b"photo.png"),
            paths[4].clone(),
        ];
        check_deep_folder_selection(&paths, candidates, 6);
    }

    #[cfg(unix)]
    #[test]
    fn batch_fourth_collision_uses_the_fifth_folder_across_aliases_and_mixed_widths() {
        use std::os::unix::ffi::OsStrExt;
        let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/task-1/aa/Images/photo.png"),
            raw(b"shots/001-processed//Archive/North/Shared/June/task-22/bb/Images/photo.png/."),
            raw(b"shots/\xff02-processed/Archive//East/Shared/May/task-1/./aa/Images/photo.png/"),
            raw(b"shots/003-processed/Archive/East/Shared/May/task-1/aa/Images/photo.png"),
            raw(b"shots/004-processed/Archive/North/Shared/June/task-22/bb/Images/photo.png"),
        ];
        let candidates = [
            raw(b"shots/001-processed/Archive/North/Shared/June/task-22/bb/Images/photo.png"),
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/task-2/aa/Images/photo.png"),
            raw(b"shots/\xff02-processed//Archive/./East/Shared//May/./task-1/aa/Images/photo.png/."),
            raw(b"other/001-processed/Archive/North/Shared/June/task-22/bb/Images/photo.png"),
            paths[0].clone(),
            raw(b"photo.png"),
            paths[4].clone(),
        ];
        check_deep_folder_selection(&paths, candidates, 7);
    }

    #[cfg(unix)]
    fn check_deep_folder_selection(paths: &[PathBuf], candidates: [PathBuf; 7], depth: usize) {
        let lookup = SuffixIndex::new(paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Ancestor { skip: 5, ref levels, .. } if levels.len() == depth));
        assert_eq!(lookup.entries.len(), 4);
        let mut index = HistoryIndex::default();
        for (i, path) in candidates.into_iter().enumerate() {
            assert_eq!(lookup.slot(&path), paths.iter().position(|request| *request == path));
            index.items.push(HistoryItem::new(path, ItemKind::Screenshot, meta(1, i as u64)));
        }
        let rows = &index.items;
        let selected = selected_for_trash(rows, paths);
        assert_eq!(selected.len(), 3);
        for (hit, i) in selected.iter().zip([2, 0, 6]) {
            assert!(std::ptr::eq(*hit, &rows[i]));
        }
        let kept = [1, 3, 5].map(|i| rows[i].clone());
        assert!(index.remove_many(paths));
        assert_eq!(index.items, kept);
        assert!(!index.remove_many(paths));
    }

    #[cfg(unix)]
    #[test]
    fn batch_fifth_collision_uses_the_sixth_folder_across_aliases_and_mixed_widths() {
        use std::os::unix::ffi::OsStrExt;
        let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        // The zone width changes only in the final request, after both the
        // first differing name and the collision that rejects that level.
        let paths = [
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/z1/task-1/aa/Images/photo.png"),
            raw(b"shots/001-processed//Archive/North/Shared/June/z2/task-22/bb/Images/photo.png/."),
            raw(b"shots/\xff02-processed/Archive//East/Shared/May/z1/task-1/./aa/Images/photo.png/"),
            raw(b"shots/003-processed/Archive/East/Shared/May/z1/task-1/aa/Images/photo.png"),
            raw(b"shots/004-processed/Archive/North/Shared/June/zone-22/task-22/bb/Images/photo.png"),
        ];
        let candidates = [
            raw(b"shots/001-processed/Archive/North/Shared/June/z2/task-22/bb/Images/photo.png"),
            raw(b"shots/\xff02-processed/Archive/East/Shared/May/z2/task-1/aa/Images/photo.png"),
            raw(b"shots/\xff02-processed//Archive/./East/Shared//May/./z1/task-1/aa/Images/photo.png/."),
            raw(b"other/001-processed/Archive/North/Shared/June/z2/task-22/bb/Images/photo.png"),
            paths[0].clone(),
            raw(b"photo.png"),
            paths[4].clone(),
        ];
        check_deep_folder_selection(&paths, candidates, 8);
    }

    #[cfg(unix)]
    #[test]
    fn batch_sixth_collision_uses_the_seventh_folder_and_checks_the_full_path() {
        let paths = [
            "shots/002-processed/Archive/East/May/z1/task-1/aa/day-1/photo.png",
            "shots/001-processed//Archive/North/June/z2/task-22/bb/day-2/photo.png/.",
            "shots/002-processed/Archive//East/May/z1/task-1/./aa/day-1/photo.png/",
            "shots/003-processed/Archive/East/May/z1/task-1/aa/day-1/photo.png",
            "shots/004-processed/Archive/North/June/zone-22/task-22/bb/day-2/photo.png",
        ]
        .map(PathBuf::from);
        let candidates = [
            "shots/001-processed/Archive/North/June/z2/task-22/bb/day-2/photo.png".into(),
            "shots/002-processed/Archive/East/May/z2/task-1/aa/day-1/photo.png".into(),
            "shots/002-processed//Archive/./East/May/./z1/task-1/aa/day-1/photo.png/.".into(),
            "other/001-processed/Archive/North/June/z2/task-22/bb/day-2/photo.png".into(),
            paths[0].clone(),
            "photo.png".into(),
            paths[4].clone(),
        ];
        check_deep_folder_selection(&paths, candidates, 7);
    }

    #[cfg(unix)]
    #[test]
    fn batch_seventh_collision_uses_the_eighth_folder_across_aliases() {
        use std::os::unix::ffi::OsStrExt;
        let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        let paths = [
            raw(b"shots/\xff02-processed/Archive/East/May/z1/task-1/aa/day-1/set-1/photo.png"),
            raw(b"shots/001-processed//Archive/North/June/z2/task-22/bb/day-2/set-2/photo.png/."),
            raw(b"shots/\xff02-processed/Archive//East/May/z1/task-1/./aa/day-1/set-1/photo.png/"),
            raw(b"shots/003-processed/Archive/East/May/z1/task-1/aa/day-1/set-1/photo.png"),
            raw(b"shots/004-processed/Archive/North/June/zone-22/task-22/bb/day-2/set-2/photo.png"),
        ];
        let candidates = [
            raw(b"shots/001-processed/Archive/North/June/z2/task-22/bb/day-2/set-2/photo.png"),
            raw(b"shots/\xff02-processed/Archive/East/May/z2/task-1/aa/day-1/set-1/photo.png"),
            raw(b"shots/\xff02-processed//Archive/./East/May/z1/task-1/aa/day-1/./set-1/photo.png/."),
            raw(b"other/001-processed/Archive/North/June/z2/task-22/bb/day-2/set-2/photo.png"),
            paths[0].clone(),
            raw(b"photo.png"),
            paths[4].clone(),
        ];
        check_deep_folder_selection(&paths, candidates, 8);
    }

    #[cfg(unix)]
    #[test]
    fn batch_eighth_collision_keeps_short_chains_but_never_tries_a_ninth_key() {
        let paths: Vec<PathBuf> = (0..64)
            .map(|i| {
                format!(
                    "shots/{i:04}/band-{:02}/region-{:02}/area-{:02}/zone-{:02}/part-{:02}/run-{:02}/set-{:02}/day-{:02}/photo.png",
                    i % 4,
                    i % 2,
                    i % 4,
                    i % 2,
                    i % 4,
                    i % 2,
                    i / 2 % 2,
                    i % 4
                )
                .into()
            })
            .collect();
        let short = SuffixIndex::new(&paths[..5]).unwrap();
        assert!(matches!(short.window, PathWindow::Folder { .. }));
        assert_eq!(short.slot(&paths[0]), Some(0));
        assert_eq!(short.slot(&paths[4]), Some(4));
        assert!(SuffixIndex::new(&paths).is_none());
        let mut index = HistoryIndex::default();
        for i in [4, 0, 4] {
            index.items.push(HistoryItem::new(paths[i].clone(), ItemKind::Screenshot, meta(1, i as u64)));
        }
        for requests in [&paths[..5], &paths[..]] {
            let rows = &index.items;
            assert_eq!(selected_for_trash(rows, requests), [&rows[1], &rows[0]]);
            let mut copy = index.clone();
            assert!(copy.remove_many(requests));
            assert!(copy.items.is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_mixed_names_use_the_parent_after_filename_collisions() {
        let mut paths: Vec<PathBuf> = (0..12).map(|i| format!("shots/{i:04}//same.png").into()).collect();
        paths.push("shots/0012/other.png".into());
        paths.push("shots/0004/./same.png/.".into());
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Parent));
        assert_eq!(lookup.entries.len(), 13);
        for raw in ["shots/0004/same.png", "shots/0004/./same.png/./", "shots/0012/other.png", "shots/0004/other.png"] {
            let p = Path::new(raw);
            assert_eq!(lookup.slot(p), paths.iter().position(|request| request == p));
        }
    }

    #[cfg(unix)]
    #[test]
    fn batch_same_name_uses_parent_but_checks_the_whole_path() {
        let paths = ["root/0002/shot.png", "root//0001/./shot.png/.", "root/0002//shot.png"].map(PathBuf::from);
        let lookup = SuffixIndex::new(&paths).unwrap();
        assert!(matches!(lookup.window, PathWindow::Folder { ref shared, .. } if shared.is_empty()));
        assert_eq!(lookup.entries.len(), 2);
        let mut index = HistoryIndex::default();
        for (i, path) in [
            "root/0001/shot.png",
            "other/0002/shot.png",
            "root/0002/document.png",
            "root/0001//shot.png/",
            "root//./0002/shot.png/.",
            "shot.png",
        ]
        .into_iter()
        .enumerate()
        {
            index.items.push(item(path, ItemKind::Screenshot, i as u64));
        }
        let rows = &index.items;
        assert_eq!(selected_for_trash(rows, &paths), [&rows[4], &rows[0]]);
        let survivors = [rows[1].clone(), rows[2].clone(), rows[5].clone()];
        assert!(index.remove_many(&paths));
        assert_eq!(index.items, survivors);
        assert!(!index.remove_many(&paths));
    }

    #[test]
    fn batch_cleanup_checks_full_paths_and_keeps_the_first_alias_in_request_order() {
        let mut index = HistoryIndex::default();
        let paths = [
            "a/./Screen-0001.png/.",
            "other/Screen-0001.png",
            "a//Screen-0001.png",
            "a/Screen-0002.png/",
            "a/Screen-0003.png",
            "a/图像-0004.png",
            "a/12345678",
            "a/filename.",
            "a/t.png",
            "",
            "a/..",
        ]
        .map(PathBuf::from);
        #[cfg(unix)]
        let raw = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(b"a/raw-00\xff4.png"))
        };
        #[cfg(not(unix))]
        let raw = PathBuf::from("a/raw-0004.png");
        // Put the aliases beyond the unfiltered prefix in selected_for_trash.
        let filler = (0..80).map(|n| PathBuf::from(format!("filler/{n:04}.png")));
        for (n, path) in filler.chain(paths).chain([raw.clone()]).enumerate() {
            let mut row = HistoryItem::new(path, ItemKind::Screenshot, meta(100, n as u64));
            row.document = Some("a/Screen-0001.lumora".into());
            row.ocr_text = Some(n.to_string());
            index.items.push(row);
        }
        let requested = [
            "a/Screen-0002.png",
            "a/Screen-0001.lumora",
            "filler/0000.png",
            "a/Screen-0001.png",
            "a//Screen-0001.png/",
            "a/./图像-0004.png/.",
            "a/12345678",
            "a/filename.",
            "a/t.png",
            "",
            "a/..",
        ]
        .map(PathBuf::from);
        for count in 2..=requested.len() {
            let mut batch = requested[..count].to_vec();
            batch.push(raw.clone());
            let mut expected = Vec::new();
            for (i, path) in batch.iter().enumerate() {
                if !batch[..i].contains(path) {
                    expected.extend(index.items.iter().find(|row| row.path == *path));
                }
            }
            assert_eq!(selected_for_trash(&index.items, &batch), expected);
            let mut remaining = index.clone();
            assert!(remaining.remove_many(&batch));
            assert!(remaining.items.iter().eq(index.items.iter().filter(|row| !batch.contains(&row.path))));
            assert!(!remaining.remove_many(&batch));
        }
    }

    #[test]
    fn remove_many_matches_individual_removals_including_duplicates_and_misses() {
        let mut index = HistoryIndex::default();
        for i in 0..65 {
            let mut row = item(&format!("shot-{}.png", i % 60), ItemKind::Screenshot, 65 - i);
            row.document = Some(row.path.with_extension("lumora"));
            row.ocr_text = Some(i.to_string());
            index.items.push(row);
        }
        let mut paths = vec![PathBuf::from("shot-1.lumora"), "missing".into()];
        paths.extend(index.items.iter().rev().step_by(3).map(|row| row.path.clone()));
        paths.extend(index.items.iter().map(|row| row.path.clone()));
        for end in 0..=paths.len() {
            let mut expected = index.clone();
            let mut changed = false;
            for path in &paths[..end] {
                changed |= expected.remove(path);
            }
            let mut actual = index.clone();
            assert_eq!(actual.remove_many(&paths[..end]), changed);
            assert_eq!(actual, expected);
            assert!(!actual.remove_many(&paths[..end]));
        }
    }

    fn synthetic_capture(path: &Path, kind: ItemKind, created_at: u64) -> HistoryItem {
        let mut row = HistoryItem::new(path.to_owned(), kind, FileMeta::of(path).unwrap());
        row.created_at = created_at;
        row
    }

    #[test]
    fn cleanup_protections_and_age_boundary_agree_for_banner_and_preview() {
        let dir = temp_dir("cleanup-age");
        let now = 200 * DAY;
        let mut rows = Vec::new();
        for (i, age) in
            [0, 30 * DAY, 90 * DAY, 180 * DAY, 181 * DAY, 182 * DAY, 183 * DAY, 184 * DAY].into_iter().enumerate()
        {
            let path = dir.join(format!("{i}.png"));
            std::fs::write(&path, [0; 7]).unwrap();
            let mut row = synthetic_capture(&path, ItemKind::Screenshot, now - age);
            row.favorite = i == 5 || i == 7;
            if i >= 6 {
                row.tags.insert("test".into());
            }
            rows.push(row);
        }
        let defaults: HistorySettings = serde_json::from_str(r#"{"retention":"180d"}"#).unwrap();
        assert!(defaults.protect_favorites && defaults.protect_tagged);
        assert_eq!(defaults.cleanup_count_sorted(&rows, now), 1);
        assert_eq!(HistorySettings::default().cleanup_preview(&rows, now).unwrap().count(), 0);
        for retention in Retention::ALL {
            for protect_favorites in [false, true] {
                for protect_tagged in [false, true] {
                    let policy = HistorySettings { retention, protect_favorites, protect_tagged };
                    let json = serde_json::to_string(&policy).unwrap();
                    assert_eq!(serde_json::from_str::<HistorySettings>(&json).unwrap(), policy);
                    let count = policy.cleanup_count_sorted(&rows, now);
                    let mut unsorted = rows.clone();
                    unsorted.reverse();
                    let expected: Vec<_> = unsorted
                        .iter()
                        .filter(|i| {
                            retention.days().is_some_and(|d| now - i.created_at > d * DAY)
                                && !(protect_favorites && i.favorite)
                                && !(protect_tagged && !i.tags.is_empty())
                        })
                        .map(|i| vec![i.path.clone()])
                        .collect();
                    let plan = policy.cleanup_preview(&unsorted, now).unwrap();
                    assert_eq!(plan.count(), count);
                    assert_eq!(plan.bytes(), count as u64 * 7);
                    assert_eq!(plan.into_file_groups(), expected);
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cleanup_previews_only_owned_files_including_nested_tutorial_images() {
        let dir = temp_dir("cleanup-sidecars");
        let policy = HistorySettings { retention: Retention::Days30, ..Default::default() };
        let doc = dir.join("x.lumora");
        for (name, bytes) in [("x.png", 3), ("x.lumora", 2), ("a.mp4", 4), ("a.mov", 5), ("a.events.json", 6)] {
            std::fs::write(dir.join(name), vec![0; bytes]).unwrap();
        }
        let mut shot = synthetic_capture(&dir.join("x.png"), ItemKind::Screenshot, 1);
        shot.document = Some(doc.clone());
        let movie = synthetic_capture(&dir.join("a.mp4"), ItemKind::Recording, 1);
        let other = synthetic_capture(&dir.join("a.mov"), ItemKind::Recording, 1);
        let tutorial = crate::tutorial::image_dir(&movie.path);
        std::fs::create_dir_all(tutorial.join("steps")).unwrap();
        let nested = tutorial.join("steps/1.png");
        std::fs::write(&nested, [0; 11]).unwrap();
        let mut rows = [shot, movie, other];
        let preview = |items: &[HistoryItem]| policy.cleanup_preview(items, 40 * DAY).unwrap();
        let plan = preview(&rows);
        assert_eq!((plan.count(), plan.bytes()), (3, 31));
        assert!(nested.exists() && doc.exists());
        rows[2].favorite = true;
        let protected = preview(&rows);
        assert_eq!((protected.count(), protected.bytes()), (2, 9));
        assert_eq!(protected.into_file_groups(), [vec![rows[0].path.clone(), doc.clone()], vec![rows[1].path.clone()]]);
        rows[2].favorite = false;
        std::fs::rename(&nested, tutorial.join("steps/2.png")).unwrap();
        assert_ne!(plan, preview(&rows), "same bytes but different tutorial files");
        std::fs::remove_file(&doc).unwrap();
        assert_eq!(preview(&rows).bytes(), 29);
        std::fs::create_dir(&doc).unwrap();
        assert!(policy.cleanup_preview(&rows, 40 * DAY).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cleanup_respects_separately_indexed_tutorial_captures_and_detects_stale_primary() {
        let dir = temp_dir("cleanup-indexed");
        let movie = dir.join("a.mov");
        let folder = crate::tutorial::image_dir(&movie);
        let nested = folder.join("capture.png");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&movie, [0; 5]).unwrap();
        std::fs::write(&nested, [0; 3]).unwrap();
        let mut rows =
            [synthetic_capture(&movie, ItemKind::Recording, 1), synthetic_capture(&nested, ItemKind::Screenshot, 1)];
        let policy = HistorySettings { retention: Retention::Days30, ..Default::default() };
        let plan = policy.cleanup_preview(&rows, 40 * DAY).unwrap();
        assert_eq!((plan.count(), plan.bytes()), (2, 8));
        assert_eq!(plan.into_file_groups(), [vec![movie.clone()], vec![nested]]);
        rows[1].favorite = true;
        let plan = policy.cleanup_preview(&rows, 40 * DAY).unwrap();
        assert_eq!(plan.into_file_groups(), [vec![movie.clone()]]);
        std::fs::write(&movie, [1; 12]).unwrap();
        assert!(policy.cleanup_preview(&rows, 40 * DAY).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_does_not_follow_links_or_offer_a_missing_primary() {
        let dir = temp_dir("cleanup-links");
        let policy = HistorySettings { retention: Retention::Days30, ..Default::default() };
        let rows = [HistoryItem::new(dir.join("link.png"), ItemKind::Screenshot, meta(1, 0))];
        assert!(policy.cleanup_preview(&rows, 31 * DAY).is_err());
        std::os::unix::fs::symlink(&dir, &rows[0].path).unwrap();
        assert!(policy.cleanup_preview(&rows, 31 * DAY).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retention_settings_serde() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct W {
            history: HistorySettings,
        }
        let w = W { history: HistorySettings { retention: Retention::Days90, ..Default::default() } };
        let t = toml::to_string(&w).unwrap();
        assert!(t.contains("retention = \"90d\""), "{t}");
        assert_eq!(toml::from_str::<W>(&t).unwrap(), w);
        assert_eq!(toml::from_str::<HistorySettings>("").unwrap(), HistorySettings::default());
        assert_eq!(toml::from_str::<HistorySettings>("retention = \"90d\"").unwrap(), w.history);
        let custom = HistorySettings { retention: Retention::Days180, protect_favorites: false, protect_tagged: true };
        let t = toml::to_string(&custom).unwrap();
        assert!(t.contains("retention = \"180d\""));
        assert_eq!(toml::from_str::<HistorySettings>(&t).unwrap(), custom);
        assert!(toml::from_str::<HistorySettings>("retention = \"7d\"").is_err());
    }

    #[test]
    fn index_round_trips_and_tolerates_unknown_and_missing_keys() {
        let mut i = HistoryIndex::default();
        let mut a = item("/c/a.png", ItemKind::Screenshot, 5);
        a.width_px = Some(10);
        a.height_px = Some(20);
        a.ocr_text = Some("hello".into());
        i.upsert(a);
        i.upsert(item("/c/b.mp4", ItemKind::Recording, 9));
        let json = i.to_json();
        assert!(json.contains("\"schema_version\": 1") && json.contains("\"kind\": \"recording\""), "{json}");
        assert_eq!(HistoryIndex::parse(&json).unwrap(), i);
        assert_eq!(i.items[0].path, PathBuf::from("/c/b.mp4"), "newest first");
        let minimal = r#"{"schema_version":1,"future":true,"items":[{"path":"/x.png","kind":"screenshot","created_at":3,"extra":1}]}"#;
        let p = HistoryIndex::parse(minimal).unwrap();
        assert_eq!(p.items[0].size_bytes, 0);
        assert_eq!(p.items[0].ocr_text, None);
        assert_eq!(HistoryIndex::parse(r#"{"schema_version":1}"#).unwrap(), HistoryIndex::default());
    }

    #[test]
    fn batch_favorites_use_virtual_rows() {
        let mut index = HistoryIndex::default();
        index.items = vec![
            item("shots/one.png", ItemKind::Screenshot, 3),
            item("shots/two.png", ItemKind::Screenshot, 2),
            item("shots/three.png", ItemKind::Screenshot, 1),
            item("shots/ignored.png", ItemKind::Screenshot, 0),
        ];
        let selected = HashSet::from([
            PathBuf::from("shots/one.png"),
            PathBuf::from("shots/two.png"),
            PathBuf::from("shots/three.png"),
            PathBuf::from("missing.png"),
        ]);
        let dir = temp_dir("batch-favorites");
        let file = dir.join(INDEX_FILE_NAME);
        assert!(index.save_favorites(&file, &selected.clone().into_iter().collect::<Vec<_>>(), true).unwrap());
        assert!(index.items[..3].iter().all(|item| item.favorite));
        assert!(!index.save_favorites(&file, &selected.clone().into_iter().collect::<Vec<_>>(), true).unwrap());
        assert!(index.save_favorites(&dir, &[PathBuf::from("shots/one.png")], false).is_err());
        assert!(index.items[0].favorite);
        assert!(HistoryIndex::load(&file).unwrap().items[..3].iter().all(|item| item.favorite));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn batch_favorites_count_only_committed_transitions() {
        let dir = temp_dir("batch-favorites-count");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        index.items = vec![
            item("star.png", ItemKind::Screenshot, 3),
            item("movie.mov", ItemKind::Recording, 2),
            item("untouched.png", ItemKind::Screenshot, 1),
            item("movie.mov", ItemKind::Recording, 0), // Same checked path in a second index row.
        ];
        index.items[0].favorite = true;
        let paths = ["star.png", "movie.mov", "movie.mov", "missing.png"].map(PathBuf::from);
        assert_eq!(index.save_favorites_count(&file, &[], true).unwrap(), 0);
        assert_eq!(index.save_favorites_count(&file, &paths[3..], false).unwrap(), 0);
        assert!(!file.exists());
        assert_eq!(index.save_favorites_count(&file, &paths, true).unwrap(), 1);
        assert!(index.items[1].favorite && index.items[3].favorite);
        assert!(!index.items[2].favorite);
        let committed = HistoryIndex::load(&file).unwrap();
        assert_eq!(committed, index);
        // The directory cannot be replaced. A no-op must skip the write entirely.
        assert_eq!(index.save_favorites_count(&dir, &paths, true).unwrap(), 0);
        assert!(index.save_favorites_count(&dir, &paths, false).is_err());
        assert_eq!(index, committed);
        assert_eq!(index.save_favorites_count(&file, &paths, false).unwrap(), 2);
        assert!(HistoryIndex::load(&file).unwrap().items.iter().all(|row| !row.favorite));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn organize_checked_tags_freezes_visible_versions_deduplicates_and_rolls_back() {
        let dir = temp_dir("organize");
        let file = dir.join("synthetic-index.json");
        let mut a = item("virtual/a.png", ItemKind::Screenshot, 10);
        a.tags.extend(["group".to_owned(), "  literal  ".to_owned()]);
        let mut alias = a.clone();
        alias.tags.insert("extra".to_owned());
        let mut hidden = a.clone();
        hidden.tags.remove("group");
        let mut b = a.clone();
        b.path = "virtual/b.png".into();
        let mut c = a.clone();
        c.path = "virtual/c.png".into();
        let mut idx = HistoryIndex::default();
        idx.items = vec![a, alias, hidden, b, c];
        let mut search = HistorySearch::new(std::rc::Rc::new(idx.items.clone()), Filter::All, "GROUP");
        search.set_all_selected(true);
        let preview = search.checked_tag_removal();
        assert_eq!(preview.item_count(), 3);
        assert_eq!(format!("{preview:?}"), "CheckedTagRemoval { count: 3, .. }");
        search.invert_selection();
        assert!(search.selected().is_empty());
        search.set_selected(0, true);
        search.invert_selection();
        assert_eq!(search.selected().len(), 2);
        assert!(!search.selected().contains(&idx.items[0].path));
        // New tags or a replacement invalidate just those captures.
        idx.items[3].tags.insert("new".into());
        idx.items[4].modified_at += 1;
        idx.items[0].favorite = true;
        idx.items[0].ocr_text = Some("backfilled".into());
        let mut expected = idx.items.clone();
        assert!(idx.clear_checked_tags(&dir, &preview).is_err());
        assert_eq!(idx.items, expected);
        assert_eq!(idx.clear_checked_tags(&file, &preview).unwrap(), 1);
        expected[0].tags.clear();
        expected[1].tags.clear();
        assert_eq!(idx.items, expected);
        assert_eq!(HistoryIndex::load(&file).unwrap().items, expected);
        assert_eq!(idx.clear_checked_tags(&dir, &preview).unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn batch_tags_round_trip_legacy_rows_and_roll_back_mixed_selections() {
        let dir = temp_dir("batch-tags");
        let file = dir.join(INDEX_FILE_NAME);
        let legacy = r#"{"schema_version":1,"items":[{"path":"A.png","kind":"screenshot","created_at":3,"favorite":true,"ocr_text":"sample"}]}"#;
        let mut index = HistoryIndex::parse(legacy).unwrap();
        assert!(index.items[0].tags.is_empty());
        index.upsert(item("B.mov", ItemKind::Recording, 2));
        index.upsert(item("C.png", ItemKind::Screenshot, 1));
        let paths = ["A.png", "B.mov", "missing.png", "A.png"].map(PathBuf::from);
        for invalid in ["  ", "a\nb", "tag\0name"] {
            assert_eq!(
                index.save_tag(&file, &paths, invalid, true).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(index.save_tag(&file, &[], "unused", true).unwrap(), 0);
        assert_eq!(index.save_tag(&file, &paths[2..3], "unused", true).unwrap(), 0);
        assert!(!file.exists());
        assert_eq!(index.save_tag(&file, &paths[..1], "  产品 Review  ", true).unwrap(), 1);
        let before = index.clone();
        // A directory cannot be replaced by the atomic index file.
        for present in [true, false] {
            assert!(index.save_tag(&dir, &paths, "产品 Review", present).is_err());
            assert_eq!(index, before);
            assert_eq!(HistoryIndex::load(&file).unwrap(), before);
        }
        assert_eq!(index.save_tag(&file, &paths, "产品 Review", true).unwrap(), 1);
        assert_eq!(index.save_tag(&dir, &paths, "产品 Review", true).unwrap(), 0);
        assert_eq!(index.save_tag(&file, &paths[..1], "Release", true).unwrap(), 1);
        let mut restarted = HistoryIndex::load(&file).unwrap();
        assert_eq!(restarted, index);
        assert_eq!(restarted.items.len(), 3);
        assert_eq!(restarted.items[0].tags, BTreeSet::from(["Release".into(), "产品 Review".into()]));
        assert_eq!(restarted.items[1].tags, BTreeSet::from(["产品 Review".into()]));
        assert!(restarted.items[2].tags.is_empty());
        assert_eq!(restarted.save_tag(&file, &paths, "产品 Review", false).unwrap(), 2);
        assert_eq!(restarted.save_tag(&dir, &paths, "产品 Review", false).unwrap(), 0);
        let mut index = HistoryIndex::load(&file).unwrap();
        assert_eq!(index.items[0].tags, BTreeSet::from(["Release".into()]));
        assert!(index.items[0].favorite);
        assert_eq!(index.items[0].ocr_text.as_deref(), Some("sample"));
        assert!(index.items[1].tags.is_empty());
        assert_eq!(index.save_tag(&file, &paths, "Release", false).unwrap(), 1);
        assert!(!index.to_json().contains("\"tags\""));
        assert_eq!(HistoryIndex::load(&file).unwrap(), index);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replace_checked_tag_counts_distinct_paths_and_rolls_back_both_names() {
        let dir = temp_dir("checked-tag-replace");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        for (i, (path, tags)) in [
            ("A.png", &["Review", "review", "keep"][..]),
            ("A.png", &["Review"]),
            ("B.png", &["Review"]),
            ("C.png", &["review"]),
            ("D.png", &["Review"]),
        ]
        .into_iter()
        .enumerate()
        {
            let mut row = item(path, ItemKind::Screenshot, 10 - i as u64);
            row.tags = tags.iter().map(|&tag| tag.to_owned()).collect();
            index.items.push(row);
        }
        let paths = ["A.png", "B.png", "C.png", "missing.png", "A.png"].map(PathBuf::from);
        let before = index.clone();
        for (from, to) in [(" ", "review"), ("Review", "　"), ("Review", "x\ny")] {
            assert_eq!(
                index.replace_tag(&file, &paths, from, to).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(index.replace_tag(&file, &[], "Review", "review").unwrap(), 0);
        assert_eq!(index.replace_tag(&file, &paths, "Review", " Review ").unwrap(), 0);
        assert_eq!(index.replace_tag(&file, &paths, "REVIEW", "review").unwrap(), 0);
        assert!(!file.exists());
        assert!(index.replace_tag(&dir, &paths, "Review", "review").is_err());
        assert_eq!(index, before);
        assert_eq!(index.replace_tag(&file, &paths, " Review ", " review ").unwrap(), 2);
        let mut expected = before;
        for row in &mut expected.items[..3] {
            row.tags.remove("Review");
            row.tags.insert("review".into());
        }
        assert_eq!(index, expected);
        assert_eq!(HistoryIndex::load(&file).unwrap(), expected);
        // A retry must skip the save even though D still has the source.
        assert_eq!(index.replace_tag(&dir, &paths, "Review", "review").unwrap(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn filtered_tag_edits_cover_every_page_and_survive_reload() {
        use std::rc::Rc;

        let dir = temp_dir("paged-tags");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        for i in 0..247 {
            let mut shot = item(&format!("virtual/{i:03}.png"), ItemKind::Screenshot, 1);
            shot.favorite = i % 3 != 0;
            shot.ocr_text = Some(if i % 5 == 0 { "draft" } else { "审核 ready" }.into());
            index.items.push(shot);
        }
        let mut view = HistorySearch::new(Rc::new(index.items.clone()), Filter::All, "");
        let selected = |view: &HistorySearch| view.selected().iter().cloned().collect::<Vec<_>>();
        view.set_all_selected(true);
        assert_eq!(index.save_tag(&file, &selected(&view), "Review", true).unwrap(), 247);
        let mut index = HistoryIndex::load(&file).unwrap();
        assert!(index.items.iter().all(|row| row.tags.contains("Review")));
        let mut view = HistorySearch::new(Rc::new(index.items.clone()), Filter::Screenshots, "ready 审核");
        view.set_tag_filter(Some("Review"));
        view.set_favorites_only(true);
        view.set_text_only(true);
        view.set_all_selected(true);
        let matches = selected(&view);
        assert!(matches.len() > 120);
        assert_eq!(index.save_tag(&file, &matches, "Review", false).unwrap(), 131);
        let rows = HistoryIndex::load(&file).unwrap().items;
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.tags.contains("Review"), i % 3 == 0 || i % 5 == 0);
        }
        assert!(view.replace_items(Rc::new(rows), 120));
        assert!(view.is_empty());
        assert!(view.selected().is_empty());
        view.set_tag_filter(None);
        assert_eq!(view.len(), matches.len());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_tag_rejects_invalid_or_stale_edits_and_rolls_back_a_mixed_merge() {
        use std::io::ErrorKind;

        let dir = temp_dir("rename-tag");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        for (i, names) in ["old keep", "old new", "new", "Old", ""].iter().enumerate() {
            let mut row = item(&format!("virtual/{i}.png"), ItemKind::Screenshot, 10 - i as u64);
            row.tags.extend(names.split_whitespace().map(str::to_owned));
            row.favorite = i == 1;
            row.ocr_text = Some("old new".into());
            index.items.push(row);
        }
        index.save(&file).unwrap();
        let before = index.clone();
        for invalid in ["", " \t ", "a\nb", "a\0b"] {
            for (from, to) in [(invalid, "ok"), ("old", invalid)] {
                assert_eq!(index.rename_tag(&dir, from, to, true).unwrap_err().kind(), ErrorKind::InvalidInput);
            }
        }
        assert!(!index.rename_tag(&dir, "old", " old ", true).unwrap());
        assert!(!index.rename_tag(&dir, "missing", "new", true).unwrap());
        assert_eq!(index.rename_tag(&dir, "old", "new", false).unwrap_err().kind(), ErrorKind::AlreadyExists);
        // A directory forces publication to fail after all rows have been edited.
        for (name, merge) in [("new", true), ("fresh", false)] {
            assert!(index.rename_tag(&dir, "old", name, merge).is_err());
            assert_eq!(index, before);
            assert_eq!(HistoryIndex::load(&file).unwrap(), before);
        }
        assert!(index.rename_tag(&file, " old ", " 产品 Review ", false).unwrap());
        let mut index = HistoryIndex::load(&file).unwrap();
        assert!(index.items[..2].iter().all(|r| r.tags.contains("产品 Review") && !r.tags.contains("old")));
        assert!(index.rename_tag(&file, "产品 Review", "new", true).unwrap());
        let mut expected = before;
        expected.items[0].tags = BTreeSet::from(["keep".into(), "new".into()]);
        expected.items[1].tags = BTreeSet::from(["new".into()]);
        assert_eq!(index, expected);
        assert_eq!(HistoryIndex::load(&file).unwrap(), expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn delete_tag_is_atomic_across_pages_and_keeps_every_other_field() {
        let dir = temp_dir("delete-tag");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        for i in 0..300 {
            let kind = if i == 299 { ItemKind::Recording } else { ItemKind::Screenshot };
            let mut row = item(&format!("virtual/{i:03}.png"), kind, 300 - i);
            row.favorite = i % 2 == 0;
            row.ocr_text = Some("产品 Review".into());
            if i != 0 {
                row.tags.insert("产品 Review".into());
            }
            if i % 3 == 0 {
                row.tags.extend(["产品 review".into(), "keep".into()]);
            }
            index.items.push(row);
        }
        index.save(&file).unwrap();
        let mut expected = index.clone();
        let original = std::fs::read(&file).unwrap();
        for invalid in ["", "   ", "a\nb", "a\0b"] {
            assert_eq!(index.delete_tag(&file, invalid).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        }
        // Fail at publication, after writing the temporary sibling. Only the
        // original index and the blocking directory should remain in its parent.
        let blocked = dir.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        assert!(!index.delete_tag(&blocked, "missing").unwrap());
        assert!(index.delete_tag(&blocked, "产品 Review").is_err());
        assert_eq!(index, expected);
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert!(blocked.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

        assert!(!index.delete_tag(&blocked, " 产品 Review ").unwrap());
        assert!(index.delete_tag(&file, "产品 Review").unwrap());
        for row in &mut expected.items {
            row.tags.remove("产品 Review");
        }
        assert_eq!(index, expected);
        assert_eq!(HistoryIndex::load(&file).unwrap(), expected);
        assert!(!index.delete_tag(&dir, "产品 Review").unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_tag_covers_filtered_out_rows_and_preserves_only_checked_paths_on_merge() {
        use std::rc::Rc;

        let dir = temp_dir("merge-pages");
        let file = dir.join(INDEX_FILE_NAME);
        let mut index = HistoryIndex::default();
        for i in 0..300 {
            let kind = if i == 299 { ItemKind::Recording } else { ItemKind::Screenshot };
            let mut row = item(&format!("virtual/{i:03}.png"), kind, 300 - i);
            row.favorite = i % 2 == 0;
            row.ocr_text = Some(if i == 4 { "skip" } else { "review" }.into());
            if i != 0 {
                row.tags.insert("source".into());
            }
            if i < 3 {
                row.tags.insert("target".into());
            }
            index.items.push(row);
        }
        let mut view = HistorySearch::new(Rc::new(index.items.clone()), Filter::Screenshots, "review");
        view.set_tag_filter(Some("source"));
        view.set_favorites_only(true);
        view.set_text_only(true);
        assert_eq!(view.len(), 148);
        assert!(view.selected().is_empty());
        view.set_all_selected(true);
        let checked = view.selected().clone();
        assert!(index.rename_tag(&file, "source", "target", true).unwrap());
        let rows = Rc::new(HistoryIndex::load(&file).unwrap().items);
        assert!(rows.iter().all(|r| r.tags.len() == 1 && r.tags.contains("target")));
        let change = TagChange { from: "source".into(), to: Some("target".into()) };
        let (counts, changed) =
            view.publish_snapshot(rows.clone(), 120, 300, |t| HistoryDay::fixed_offset(t, 0), Some(&change));
        assert!(changed);
        assert_eq!(view.tag_filter(), Some("target"));
        assert_eq!(view.tag_options(), ["target"]);
        assert_eq!(view.selected(), &checked);
        assert!(!view.all_selected());
        assert_eq!(view.len(), 149);
        assert_eq!((counts.library.total, counts.filtered.total), (300, 149));
        assert_eq!((counts.library.tag_kinds, counts.filtered.tag_kinds), (1, 1));
        assert_eq!(counts.filtered.ocr_text, 149);
        // A later filter choice wins. A stale saved filter remains literal,
        // and never becomes a possible source for a new rename.
        view.set_tag_filter(Some("absent"));
        let (counts, _) =
            view.publish_snapshot(rows.clone(), 120, 300, |t| HistoryDay::fixed_offset(t, 0), Some(&change));
        assert_eq!(counts.filtered.total, 0);
        assert_eq!(view.tag_options(), ["absent", "target"]);
        assert_eq!(view.library_tags(), ["target"]);
        view.set_tag_filter(Some("source"));
        let (counts, changed) =
            view.publish_snapshot(rows, 120, 300, |t| HistoryDay::fixed_offset(t, 0), Some(&change));
        assert!(changed);
        assert_eq!(counts.filtered.total, 149);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tags_follow_edits_rescans_and_document_primary_path_changes() {
        let mut shot = item("A.png", ItemKind::Screenshot, 1);
        shot.document = Some("A.lumora".into());
        let doc = item("A.lumora", ItemKind::Document, 2);
        let tags = BTreeSet::from(["Design".into(), "草稿".into()]);
        let mut index = HistoryIndex::default();
        index.upsert(HistoryItem { tags: tags.clone(), ..shot.clone() });
        shot.modified_at += 1;
        index.upsert(shot.clone());
        assert_eq!(index.items[0].tags, tags);
        index.refresh(vec![shot.clone()], |_| None);
        assert_eq!(index.items[0].tags, tags);
        index.refresh(vec![], |_| Some(meta(234, 4)));
        assert_eq!(index.items[0].tags, tags);
        for row in [doc.clone(), shot.clone()] {
            index.refresh(vec![row.clone()], |_| None);
            assert_eq!(index.items.len(), 1);
            assert_eq!(index.get(&row.path).unwrap().tags, tags);
        }
        for row in [doc, shot] {
            index.upsert(row.clone());
            assert_eq!(index.items.len(), 1);
            assert_eq!(index.get(&row.path).unwrap().tags, tags);
        }
    }

    #[test]
    fn favorites_round_trip_old_index_edits_rescans_and_failures() {
        let dir = temp_dir("favorites");
        let file = dir.join(INDEX_FILE_NAME);
        let path = Path::new("A.png");
        let old =
            r#"{"schema_version":1,"items":[{"path":"A.png","kind":"screenshot","created_at":1,"ocr_text":"abc"}]}"#;
        std::fs::write(&file, old).unwrap();
        let mut idx = HistoryIndex::load(&file).unwrap();
        assert!(!idx.items[0].favorite);
        assert!(!idx.save_favorite(&file, path, false).unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
        assert!(idx.save_favorite(&file, path, true).unwrap());
        let mut idx = HistoryIndex::load(&file).unwrap();
        assert!(idx.items[0].favorite);
        assert_eq!(idx.items[0].ocr_text.as_deref(), Some("abc"));
        assert!(idx.save_favorite(&dir, path, false).is_err());
        assert!(idx.items[0].favorite);
        assert_eq!(HistoryIndex::load(&file).unwrap(), idx);
        idx.upsert(item("A.png", ItemKind::Screenshot, 2));
        assert!(idx.items[0].favorite);
        assert_eq!(idx.items[0].ocr_text, None);
        idx.refresh(vec![item("A.png", ItemKind::Screenshot, 3)], |_| None);
        assert!(idx.items[0].favorite);
        idx.refresh(vec![], |_| Some(meta(222, 4)));
        assert!(idx.items[0].favorite);
        assert!(idx.save_favorite(&file, path, false).unwrap());
        let mut idx = HistoryIndex::load(&file).unwrap();
        assert!(!idx.items[0].favorite);
        assert!(!idx.to_json().contains("favorite"));
        assert!(idx.remove(path));
        assert!(idx.save_favorite(&file, path, true).is_err());
        assert!(idx.items.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn favorite_follows_document_when_its_png_disappears_or_returns() {
        let mut shot = item("A.png", ItemKind::Screenshot, 2);
        shot.document = Some("A.lumora".into());
        let doc = item("A.lumora", ItemKind::Document, 1);
        let mut idx = HistoryIndex::default();
        idx.upsert(HistoryItem { favorite: true, ..shot.clone() });
        idx.refresh(vec![doc.clone()], |_| None);
        assert_eq!(idx.items.len(), 1);
        assert!(idx.items[0].favorite);
        idx.refresh(vec![shot.clone()], |_| None);
        assert!(idx.items[0].favorite);
        idx.refresh(vec![doc], |_| None);
        idx.upsert(shot);
        assert_eq!(idx.items.len(), 1);
        assert!(idx.items[0].favorite);
        assert_eq!(idx.items[0].kind, ItemKind::Screenshot);
    }

    #[test]
    fn saving_an_orphaned_document_transfers_the_star_before_rescan() {
        let mut shot = item("A.png", ItemKind::Screenshot, 2);
        shot.document = Some("A.lumora".into());
        shot.favorite = true;
        shot.ocr_text = Some("old screenshot".into());
        let mut idx = HistoryIndex::default();
        idx.upsert(shot.clone());
        idx.upsert(item("B.png", ItemKind::Screenshot, 3));

        // The editor saves the document after its PNG disappeared.
        let doc = item("A.lumora", ItemKind::Document, 2);
        idx.upsert(doc.clone());
        assert_eq!(idx.get(&doc.path), Some(&HistoryItem { favorite: true, ..doc }));
        assert!(idx.get(&shot.path).is_none());
        assert_eq!(idx.items.len(), 2);
        assert!(!idx.get(Path::new("B.png")).unwrap().favorite);
    }

    #[test]
    fn index_schema_errors_and_migration_steps() {
        assert_eq!(HistoryIndex::parse(r#"{"items":[]}"#), Err(IndexError::MissingSchemaVersion));
        assert_eq!(
            HistoryIndex::parse(r#"{"schema_version":7,"items":[]}"#),
            Err(IndexError::FutureSchema { found: 7, supported: SCHEMA_VERSION })
        );
        assert_eq!(HistoryIndex::parse(r#"{"schema_version":0}"#), Err(IndexError::NoMigration(0)));
        assert!(matches!(HistoryIndex::parse("{"), Err(IndexError::Json(_))));
        assert!(matches!(
            HistoryIndex::parse(r#"{"schema_version":1,"items":[{"path":"/x"}]}"#),
            Err(IndexError::Json(_))
        ));
        // The step machinery: a hypothetical schema 2 renaming `items` → `entries`
        // upgrades a schema-1 file and stamps the new version.
        fn v1_to_v2(mut v: Value) -> Result<Value, IndexError> {
            if let Some(o) = v.as_object_mut() {
                let items = o.remove("items").unwrap_or(Value::Array(vec![]));
                o.insert("entries".into(), items);
            }
            Ok(v)
        }
        let mut v: Value = serde_json::from_str(r#"{"schema_version":1,"items":[1]}"#).unwrap();
        migrate_with(&mut v, 1, 2, &[v1_to_v2]).unwrap();
        assert_eq!(v, serde_json::json!({"schema_version": 2, "entries": [1]}));
        let mut v: Value = serde_json::json!({"schema_version": 1});
        assert_eq!(migrate_with(&mut v, 1, 3, &[v1_to_v2]), Err(IndexError::NoMigration(2)));
    }

    #[test]
    fn index_on_disk_backs_up_unreadable_files() {
        let d = temp_dir("disk");
        let path = d.join("Lumora").join(INDEX_FILE_NAME);
        assert_eq!(HistoryIndex::load(&path).unwrap(), HistoryIndex::default());
        let mut i = HistoryIndex::default();
        i.upsert(item("/c/a.png", ItemKind::Screenshot, 5));
        i.save(&path).unwrap();
        assert_eq!(HistoryIndex::load(&path).unwrap(), i);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(HistoryIndex::load_or_default(&path), HistoryIndex::default());
        assert!(path.with_extension("json.bak").exists());
        std::fs::write(&path, r#"{"schema_version":99}"#).unwrap();
        assert_eq!(HistoryIndex::load_or_default(&path), HistoryIndex::default());
        assert_eq!(std::fs::read_to_string(path.with_extension("json.bak")).unwrap(), r#"{"schema_version":99}"#);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refresh_merges_scan_with_cached_values() {
        let mut idx = HistoryIndex::default();
        let mut a = item("/save/a.png", ItemKind::Screenshot, 100);
        a.ocr_text = Some("cached".into());
        a.width_px = Some(4);
        a.height_px = Some(3);
        let mut changed = item("/save/b.png", ItemKind::Screenshot, 100);
        changed.ocr_text = Some("stale".into());
        let elsewhere = item("/old/c.png", ItemKind::Screenshot, 50);
        let gone = item("/old/gone.png", ItemKind::Screenshot, 40);
        let orphan = item("/save/d.lumora", ItemKind::Document, 30);
        for i in [a, changed, elsewhere, gone, orphan] {
            idx.upsert(i);
        }
        // Scan: a unchanged, b edited (new size), d's PNG reappeared.
        let scanned = vec![
            HistoryItem::new(
                "/save/a.png".into(),
                ItemKind::Screenshot,
                FileMeta { len: 100, modified: 100, created: 200 },
            ),
            HistoryItem::new(
                "/save/b.png".into(),
                ItemKind::Screenshot,
                FileMeta { len: 999, modified: 150, created: 100 },
            ),
            HistoryItem {
                document: Some("/save/d.lumora".into()),
                ..HistoryItem::new("/save/d.png".into(), ItemKind::Screenshot, meta(5, 30))
            },
        ];
        idx.refresh(scanned, |p| match p.to_str() {
            Some("/old/c.png") => Some(meta(100, 50)),
            _ => None,
        });
        let paths: Vec<&str> = idx.items.iter().map(|i| i.path.to_str().unwrap()).collect();
        assert_eq!(paths, vec!["/save/a.png", "/save/b.png", "/old/c.png", "/save/d.png"]);
        let a = idx.get(Path::new("/save/a.png")).unwrap();
        assert_eq!((a.ocr_text.as_deref(), a.dimensions(), a.created_at), (Some("cached"), Some((4, 3)), 100));
        let b = idx.get(Path::new("/save/b.png")).unwrap();
        assert_eq!((b.ocr_text.as_deref(), b.size_bytes), (None, 999), "changed file loses its OCR text");
        assert!(idx.get(Path::new("/save/d.lumora")).is_none(), "orphan replaced by its PNG");
    }

    #[test]
    fn refresh_restats_entries_outside_the_scan() {
        let mut idx = HistoryIndex::default();
        let mut c = item("/old/c.png", ItemKind::Screenshot, 50);
        c.ocr_text = Some("x".into());
        c.width_px = Some(1);
        c.height_px = Some(1);
        idx.upsert(c);
        idx.refresh(Vec::new(), |p| match p.to_str() {
            Some("/old/c.png") => Some(meta(7, 60)),
            Some("/old/c.lumora") => Some(meta(1, 60)),
            _ => None,
        });
        let c = &idx.items[0];
        assert_eq!((c.size_bytes, c.modified_at, c.ocr_text.as_deref(), c.dimensions()), (7, 60, None, None));
        assert_eq!(c.document.as_deref(), Some(Path::new("/old/c.lumora")));
        assert_eq!(c.created_at, 50, "first-seen creation time kept");
    }

    #[test]
    fn backfill_follows_the_primary_file_and_preserves_newer_text() {
        let mut idx = HistoryIndex::default();
        let source = item("/c/a.png", ItemKind::Screenshot, 1);
        idx.upsert(source.clone());
        idx.upsert(item("/c/b.png", ItemKind::Screenshot, 2));
        let text = String::from("Hello 截图 擷取");
        let ptr = text.as_ptr();
        assert!(idx.backfill_ocr(0, &source, text));
        assert!(idx.items[0].wants_ocr());
        assert_eq!(idx.items[1].ocr_text.as_ref().unwrap().as_ptr(), ptr);
        assert!(!idx.backfill_ocr(1, &source, String::new()));
        assert_eq!(idx.items[1].ocr_text.as_deref(), Some("Hello 截图 擷取"));
        idx.remove(&source.path);
        idx.items[0].document = Some(source.path.clone());
        assert!(!idx.backfill_ocr(1, &source, "stale".into()));
        assert!(idx.items[0].wants_ocr());
    }

    #[test]
    fn backfill_rejects_replacements_and_records_empty_results() {
        let mut idx = HistoryIndex::default();
        let source = item("/c/a.lumora", ItemKind::Document, 1);
        idx.upsert(source.clone());
        idx.items[0].size_bytes += 1;
        assert!(!idx.backfill_ocr(0, &source, "old".into()));
        idx.items[0] = source.clone();
        idx.items[0].modified_at += 1;
        assert!(!idx.backfill_ocr(0, &source, "old".into()));
        idx.items[0] = source.clone();
        idx.items[0].kind = ItemKind::Screenshot;
        assert!(!idx.backfill_ocr(0, &source, "old".into()));
        idx.items[0] = source.clone();
        assert!(idx.backfill_ocr(0, &source, " \n ".into()));
        assert_eq!(idx.items[0].ocr_text.as_deref(), Some(""));
        assert!(!idx.items[0].wants_ocr());
    }

    #[test]
    fn backfill_trims_before_counting_unicode_scalars() {
        let mut idx = HistoryIndex::default();
        let source = item("/c/a.png", ItemKind::Screenshot, 1);
        idx.upsert(source.clone());
        let expected = "圖🚀".repeat(OCR_TEXT_MAX_CHARS / 2);
        assert!(idx.backfill_ocr(0, &source, format!("　{expected}多 \n")));
        assert_eq!(idx.items[0].ocr_text.as_ref(), Some(&expected));
        assert!(!idx.set_ocr_text(&source.path, &format!("{expected}more")));
    }

    #[test]
    fn ocr_text_and_dimensions_setters() {
        let mut idx = HistoryIndex::default();
        let mut a = item("/c/a.png", ItemKind::Screenshot, 1);
        a.document = Some("/c/a.lumora".into());
        idx.upsert(a);
        assert!(idx.set_ocr_text(Path::new("/c/a.lumora"), "  hi  "));
        assert_eq!(idx.items[0].ocr_text.as_deref(), Some("hi"));
        assert!(!idx.set_ocr_text(Path::new("/c/a.png"), "hi"), "unchanged");
        assert!(!idx.set_ocr_text(Path::new("/c/zzz.png"), "hi"));
        let long = "字".repeat(OCR_TEXT_MAX_CHARS + 10);
        assert!(idx.set_ocr_text(Path::new("/c/a.png"), &long));
        assert_eq!(idx.items[0].ocr_text.as_ref().unwrap().chars().count(), OCR_TEXT_MAX_CHARS);
        assert!(idx.set_dimensions(Path::new("/c/a.png"), 3, 4));
        assert!(!idx.set_dimensions(Path::new("/c/a.png"), 3, 4));
        assert_eq!(idx.missing_dimensions(), vec![]);
        assert_eq!(idx.wanting_ocr(5), Vec::<PathBuf>::new());
        idx.upsert(item("/c/b.png", ItemKind::Screenshot, 2));
        idx.upsert(item("/c/m.mp4", ItemKind::Recording, 3));
        assert_eq!(idx.missing_dimensions(), vec![(PathBuf::from("/c/b.png"), ItemKind::Screenshot)]);
        assert_eq!(idx.wanting_ocr(5), vec![PathBuf::from("/c/b.png")]);
        assert!(idx.remove(Path::new("/c/b.png")));
        assert!(!idx.remove(Path::new("/c/b.png")));
    }

    #[cfg(unix)]
    fn replaced_screenshot(tag: &str) -> (PathBuf, HistoryItem, HistoryItem) {
        use std::os::unix::fs::MetadataExt;

        let dir = temp_dir(tag);
        let path = dir.join("same.png");
        let replacement = dir.join("replacement.png");
        let capture = |name: &str| {
            let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
            row.source = CaptureSource::from_window(name.into(), String::new()).unwrap().for_image(&path);
            row
        };
        std::fs::write(&path, b"image-A").unwrap();
        let original = std::fs::metadata(&path).unwrap();
        let a = capture("App A");
        std::fs::write(&replacement, b"image-B").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(original.modified().unwrap())
            .unwrap();
        std::fs::rename(replacement, &path).unwrap();
        let current = std::fs::metadata(&path).unwrap();
        assert_eq!(original.dev(), current.dev());
        assert_ne!(original.ino(), current.ino());
        assert_eq!(original.len(), current.len());
        assert_eq!(original.modified().unwrap(), current.modified().unwrap());
        let mut b = capture("App B");
        b.created_at = a.created_at;
        (dir, a, b)
    }

    #[cfg(unix)]
    #[test]
    fn no_text_matches_replaced_files_after_index_identity_refresh() {
        let (dir, mut old, replacement) = replaced_screenshot("no-text");
        old.ocr_text = Some("obsolete".into());
        let mut index = HistoryIndex { items: vec![old.clone()], ..Default::default() };
        let mut search = HistorySearch::new(std::rc::Rc::new(index.items.clone()), Filter::All, "");
        search.set_no_text(true);
        assert!(search.is_empty());
        index.refresh(vec![replacement], FileMeta::of);
        assert!(!index.backfill_ocr(0, &old, "late".into()));
        assert!(search.replace_items(std::rc::Rc::new(index.items.clone()), 120));
        assert_eq!(search.get(0).unwrap().path, old.path);
        assert!(search.get(0).unwrap().wants_ocr());
        search.set_text_only(true);
        assert!(search.is_empty());
        assert!(index.set_ocr_text(&old.path, "current"));
        search.replace_items(std::rc::Rc::new(index.items), 120);
        assert_eq!(search.len(), 1);
        search.set_no_text(true);
        assert!(search.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn equal_size_replacement_drops_cached_ocr_and_skips_stale_exports() {
        let (dir, mut a, b) = replaced_screenshot("ocr-replacement");
        a.ocr_text = Some("text from A".into());
        a.favorite = true;
        a.tags.insert("keep".into());
        let selected = HashSet::from([a.path.clone()]);
        let saved = HistoryIndex { items: vec![a.clone()], ..Default::default() }.to_json();
        for route in ["upsert", "bound", "scan", "stat", "snapshot"] {
            let mut index = HistoryIndex::parse(&saved).unwrap();
            match route {
                "upsert" => index.upsert(b.clone()),
                "bound" => index.upsert(HistoryItem { source: b.source.clone(), ..a.clone() }),
                "scan" => index.refresh(vec![HistoryItem { source: None, ..b.clone() }], FileMeta::of),
                "stat" => index.refresh(vec![], FileMeta::of),
                _ => (),
            }
            let row = &index.items[0];
            assert!(row.favorite && row.tags == a.tags);
            if route != "snapshot" {
                assert!(row.wants_ocr(), "{route} inherited the old OCR");
            }
            let copy = ocr_markdown_copy(&index.items, &selected).unwrap();
            assert_eq!((copy.exported, copy.skipped), (0, 1), "{route}");
            assert!(copy.markdown.is_empty(), "{route} copied stale text");
            for lang in crate::i18n::Language::ALL {
                let report = ocr_markdown_export(&index.items, &selected, lang).unwrap();
                assert_eq!((report.exported, report.skipped), (0, 1), "{route}");
                assert!(!report.markdown.contains("text from A") && !report.markdown.contains("App A"));
                assert_eq!(report.markdown.contains("App B"), matches!(route, "upsert" | "bound"));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn equal_size_replacement_rejects_late_ocr_even_without_window_metadata() {
        let (dir, mut a, mut b) = replaced_screenshot("ocr-late");
        a.source = None;
        b.source = None;
        let mut stale = HistoryIndex { items: vec![a.clone()], ..Default::default() };
        assert!(!stale.backfill_ocr(0, &a, "late before rescan".into()));
        assert!(!stale.set_ocr_text(&a.path, "late before rescan"));
        let mut index = HistoryIndex::default();
        index.upsert(b.clone());
        let mut index = HistoryIndex::parse(&index.to_json()).unwrap();
        let (changed, patch) = index.backfill_ocr_batch(vec![(0, a.clone(), "late A".into())], true);
        assert!(!changed && patch.is_none());
        assert!(!index.cache_copy_text(&a, "late A"));
        assert!(!index.matches_text_copy(&a, None));
        assert_eq!(a.text_for_copy(|| panic!("stale image")), Err(Msg::HistoryTextChanged));
        assert!(index.backfill_ocr(0, &b, "current B".into()));
        index.refresh(vec![b.clone()], FileMeta::of);
        assert_eq!(index.items[0].ocr_text.as_deref(), Some("current B"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn equal_size_replacement_late_registration_preserves_new_window_and_ocr() {
        let (dir, a, mut b) = replaced_screenshot("registration-order");
        b.ocr_text = Some("current B".into());
        let mut index = HistoryIndex::default();
        index.upsert(b.clone());
        // The worker can stat the path before or after B replaces A.
        for mut delayed in [a.clone(), b.clone()] {
            delayed.source = a.source.clone();
            delayed.ocr_text = None;
            delayed.width_px = Some(999);
            assert!(!index.upsert_if_current(delayed));
            assert_eq!(index.items, [b.clone()]);
        }
        let mut early_scan = a;
        early_scan.source = None;
        early_scan.created_at = b.created_at.saturating_sub(1);
        index.refresh(vec![early_scan], FileMeta::of);
        assert_eq!(index.items, [b]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn subsecond_edit_invalidates_ocr_with_unchanged_file_number_and_length() {
        use std::time::{Duration, UNIX_EPOCH};

        let dir = temp_dir("ocr-subsecond");
        let path = dir.join("same.png");
        let write = |bytes: &[u8], nanos| {
            std::fs::write(&path, bytes).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::new(1_700_000_000, nanos)).unwrap();
            HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap())
        };
        let a = write(b"image-A", 100_000_000);
        let mut index = HistoryIndex::default();
        index.upsert(a.clone());
        assert!(index.set_ocr_text(&path, "first"));
        let b = write(b"image-B", 900_000_000);
        assert_eq!((a.size_bytes, a.modified_at), (b.size_bytes, b.modified_at));
        let (old, new) = (a.file_identity.unwrap(), b.file_identity.unwrap());
        assert_ne!(old.modified, new.modified);
        assert_eq!(SourceFile { modified: new.modified, ..old }, new);
        index.upsert(b.clone());
        assert!(index.items[0].wants_ocr());
        assert!(!index.backfill_ocr(0, &a, "late".into()));
        assert!(index.backfill_ocr(0, &b, "second".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_ocr_without_a_file_identity_is_not_bound_to_the_next_file() {
        let dir = temp_dir("ocr-legacy");
        let path = dir.join("old.png");
        std::fs::write(&path, b"current").unwrap();
        let current = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        let mut old = HistoryItem { favorite: true, ocr_text: Some("unverified".into()), ..current.clone() };
        old.file_identity = None;
        let json = HistoryIndex { items: vec![old.clone()], ..Default::default() }.to_json();
        assert!(!json.contains("file_identity"));
        let mut index = HistoryIndex::parse(&json).unwrap();
        let selected = HashSet::from([path]);
        let report = ocr_markdown_export(&index.items, &selected, crate::i18n::Language::En).unwrap();
        assert_eq!((report.exported, report.skipped), (0, 1));
        assert!(!report.markdown.contains("unverified"));
        index.refresh(vec![], FileMeta::of);
        assert!(index.items[0].favorite && index.items[0].wants_ocr());
        assert!(!index.backfill_ocr(0, &old, "late".into()));
        assert!(index.backfill_ocr(0, &current, "verified".into()));
        index.refresh(vec![current], FileMeta::of);
        assert_eq!(index.items[0].ocr_text.as_deref(), Some("verified"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn source_rejects_equal_size_and_time_replacements_including_delayed_notes() {
        use std::os::unix::fs::MetadataExt;

        let dir = temp_dir("source-identity");
        let path = dir.join("same.png");
        let sibling = dir.join("same.lumora");
        let replacement = dir.join("other.png");
        std::fs::write(&path, b"image-A").unwrap();
        std::fs::write(&sibling, b"paired-doc").unwrap();
        let original = std::fs::metadata(&path).unwrap();
        let meta = FileMeta::of(&path).unwrap();
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, meta);
        row.document = Some(sibling.clone());
        let source = CaptureSource::from_window("Virtual App".into(), "Old Window".into()).unwrap();
        let noted = HistoryItem { source: source.for_image(&path), ..row.clone() };
        let mut index = HistoryIndex::default();
        index.upsert(noted.clone());
        let saved = index.to_json();
        let reload = || HistoryIndex::parse(&saved).unwrap();
        let mut unchanged = reload();
        unchanged.refresh(vec![row.clone()], FileMeta::of);
        assert_eq!(unchanged.items[0].source.as_ref().unwrap().window_title, "Old Window");

        // Hold coarse timestamps fixed even if the test crosses a second boundary.
        std::fs::write(&replacement, b"image-B").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(original.modified().unwrap())
            .unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        assert_ne!(original.ino(), std::fs::metadata(&path).unwrap().ino());
        let selected = HashSet::from([path.clone()]);
        let stale = ocr_markdown(&unchanged.items, &selected, crate::i18n::Language::En).unwrap();
        assert!(!stale.contains("Old Window") && !stale.contains("Virtual App"));
        for route in ["upsert", "scan", "stat", "delayed", "counterpart"] {
            let mut index = reload();
            match route {
                "upsert" => index.upsert(row.clone()),
                "scan" => index.refresh(vec![row.clone()], FileMeta::of),
                "stat" => index.refresh(vec![], |p| if p == path { Some(meta) } else { FileMeta::of(p) }),
                "delayed" => index.upsert(noted.clone()),
                _ => {
                    let doc = HistoryItem::new(sibling.clone(), ItemKind::Document, FileMeta::of(&sibling).unwrap());
                    index.refresh(vec![doc], |_| None);
                    assert!(index.items[0].source.is_some());
                    index.upsert(row.clone());
                }
            }
            assert_eq!(index.items[0].source, None, "{route}");
            assert!(!index.to_json().contains("Old Window"));
            let md = ocr_markdown(&index.items, &selected, crate::i18n::Language::En).unwrap();
            assert!(!md.contains("Virtual App") && !md.contains("Old Window"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn upsert_keeps_cache_for_unchanged_files() {
        let mut idx = HistoryIndex::default();
        let mut a = item("/c/a.png", ItemKind::Screenshot, 10);
        a.ocr_text = Some("t".into());
        idx.upsert(a);
        idx.upsert(HistoryItem::new(
            "/c/a.png".into(),
            ItemKind::Screenshot,
            FileMeta { len: 100, modified: 10, created: 99 },
        ));
        assert_eq!(idx.items.len(), 1);
        assert_eq!(idx.items[0].ocr_text.as_deref(), Some("t"));
        assert_eq!(idx.items[0].created_at, 10);
    }

    #[test]
    fn thumbnail_stems_match_the_original_disk_format() {
        let paths = [
            PathBuf::new(),
            "Pictures/Capture 01.png".into(),
            "截圖/历史 📷.lumora".into(),
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                std::ffi::OsStr::from_bytes(b"bad-\xff.png").into()
            },
        ];
        for path in paths {
            for (len, modified) in [(0_u64, 0_u64), (42, 123), (u64::MAX, u64::MAX - 1)] {
                let bytes = path.to_string_lossy();
                let input = bytes.bytes().chain([0]).chain(len.to_le_bytes()).chain(modified.to_le_bytes());
                let hash =
                    input.fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
                assert_eq!(thumb_key(&path, len, modified), format!("{hash:016x}"));
            }
        }
    }

    #[test]
    fn thumb_keys_change_with_the_file() {
        let p = Path::new("/c/a.png");
        let k = thumb_key(p, 10, 20);
        assert_eq!(k.len(), 16);
        assert_eq!(k, thumb_key(p, 10, 20));
        assert_ne!(k, thumb_key(p, 11, 20));
        assert_ne!(k, thumb_key(p, 10, 21));
        assert_ne!(k, thumb_key(Path::new("/c/b.png"), 10, 20));
    }

    #[test]
    fn stale_thumbnails_are_pruned() {
        let d = temp_dir("thumbs");
        let live = thumb_key(Path::new("/a.png"), 1, 2);
        let dead = thumb_key(Path::new("/b.png"), 1, 2);
        for name in [format!("{live}.png"), format!("{dead}.png"), "notes.png".into(), format!("{dead}.txt")] {
            std::fs::write(d.join(name), b"x").unwrap();
        }
        let keep: HashSet<String> = [live.clone()].into_iter().collect();
        assert_eq!(prune_thumbnails(&d, &keep), 1);
        assert!(d.join(format!("{live}.png")).exists());
        assert!(!d.join(format!("{dead}.png")).exists());
        assert!(d.join("notes.png").exists() && d.join(format!("{dead}.txt")).exists());
        assert_eq!(prune_thumbnails(&d.join("missing"), &keep), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn grid_fits_columns_to_width() {
        let g = Grid::new(860.0);
        assert_eq!(g.columns, 4);
        assert!(g.cell_width >= CELL_MIN_W);
        let right = g.origin(3).0 + g.cell_width;
        assert!((right - (860.0 - g.margin)).abs() < 1e-9, "fills the width");
        assert_eq!(g.origin(4), (g.margin, g.margin + g.cell_height + g.gap));
        assert!((g.thumb_height() - g.cell_width * 0.625).abs() < 1e-9);
        let narrow = Grid::new(100.0);
        assert_eq!(narrow.columns, 1);
        assert_eq!(g.content_height(0, 0.0), 2.0 * g.margin);
        assert_eq!(g.content_height(5, 10.0), 2.0 * g.margin + 2.0 * g.cell_height + g.gap + 10.0);
    }

    #[test]
    fn filters_and_retention_are_localised() {
        use crate::i18n::Language;
        for f in Filter::ALL {
            assert!(!f.msg().text(Language::ZhHans).is_empty());
        }
        for r in Retention::ALL {
            assert_ne!(r.msg().text(Language::En), r.msg().text(Language::ZhHans));
        }
    }
}
