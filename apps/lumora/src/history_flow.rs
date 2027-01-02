//! Capture history (⌥⇧H): the index, the window and its actions.
//!
//! The [`HistoryIndex`] lives behind a mutex and is only touched on
//! background queues: loading, scanning the save folder, reading
//! dimensions, OCR backfill and saving `history.json` never block the main
//! thread. Main keeps the last snapshot the window shows. Thumbnails are
//! rendered off main (ImageIO thumbnails for PNGs, the embedded PNG for
//! `.lumora`, the first frame for movies), cached on disk under
//! `Application Support/Lumora/Thumbnails/<key>.png` and in memory.
//!
//! Deleting only ever moves files to the Trash, after a confirmation.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier};
use lumora_capture::image::Thumbnailer;
use lumora_core::annotate::template::AnnotationTemplate;
use lumora_core::history::{
    self, CaptureSource, FileClass, FileMeta, HistoryIndex, HistoryItem, ItemKind, NameMatcher, OcrPatch,
};
use lumora_core::i18n::{language, tr, trf, Language, Msg};
use lumora_core::lumora_doc;
use lumora_ui::events::{HistoryAction, ThumbRequest};
use lumora_ui::history_window::{HistoryThumbnails, HistoryWindow};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;

use crate::app::{on_main, App, CaptureRecord, Editable, Notice};
use crate::system;

mod archive;
mod backup;
mod audit;
mod cleanup;
mod duplicates;
mod inbox;
mod integrity;
mod long_image;
mod mask;
mod metadata;
mod notes;
mod ocr_entities;
mod ocr_replace;
mod ocr_translation;
mod ocr_workbench;
mod palette;
mod projects;
mod retention;
mod tag_rules;
mod trash;
mod watermark;

/// Images OCR'd per backfill batch before the window is updated.
const OCR_BATCH: usize = 12;

/// File exports reuse the clipboard serializers, but have their own panel
/// defaults and feedback. A render failure must never report a clipboard error.
struct ListExport {
    extension: &'static str,
    default_name: Msg,
    unchecked: Msg,
    no_matches: Msg,
    render: fn(&history::SelectedOcrList, Language) -> Result<String, Msg>,
    saved: Msg,
    failed: Msg,
}

impl ListExport {
    const MARKDOWN: Self = Self {
        extension: "md",
        default_name: Msg::HistorySelectedMarkdownDefaultName,
        unchecked: Msg::HistoryExportSelectedMarkdownNone,
        no_matches: Msg::HistoryExportSelectedMarkdownNoMatches,
        render: render_markdown,
        saved: Msg::HistorySelectedMarkdownExported,
        failed: Msg::HistorySelectedMarkdownExportFailed,
    };
    const TSV: Self = Self {
        extension: "tsv",
        default_name: Msg::HistorySelectedTsvDefaultName,
        unchecked: Msg::HistoryExportSelectedTsvNone,
        no_matches: Msg::HistoryExportSelectedTsvNoMatches,
        render: render_tsv,
        saved: Msg::HistorySelectedTsvExported,
        failed: Msg::HistorySelectedTsvExportFailed,
    };
    const CSV: Self = Self {
        extension: "csv",
        default_name: Msg::HistorySelectedCsvDefaultName,
        unchecked: Msg::HistoryExportSelectedCsvNone,
        no_matches: Msg::HistoryExportSelectedCsvNoMatches,
        render: render_csv,
        saved: Msg::HistorySelectedCsvExported,
        failed: Msg::HistorySelectedCsvExportFailed,
    };
    const JSON: Self = Self {
        extension: "json",
        default_name: Msg::HistorySelectedJsonDefaultName,
        unchecked: Msg::HistoryExportSelectedJsonNone,
        no_matches: Msg::HistoryExportSelectedJsonNoMatches,
        render: render_json,
        saved: Msg::HistorySelectedJsonExported,
        failed: Msg::HistorySelectedJsonExportFailed,
    };
}

fn render_markdown(list: &history::SelectedOcrList, lang: Language) -> Result<String, Msg> {
    list.markdown(lang)
}

fn render_csv(list: &history::SelectedOcrList, _lang: Language) -> Result<String, Msg> {
    list.csv()
}

fn render_json(list: &history::SelectedOcrList, _lang: Language) -> Result<String, Msg> {
    list.json()
}

fn render_tsv(list: &history::SelectedOcrList, _lang: Language) -> Result<String, Msg> {
    list.tsv()
}

/// Revisions are local to this process and advance under the index lock,
/// including for writes that don't immediately update the window.
#[derive(Default)]
struct VersionedIndex {
    index: Option<HistoryIndex>,
    revision: u64,
}

type SharedIndex = Arc<Mutex<VersionedIndex>>;

/// Use the history window's local calendar convention for each instant,
/// including captures on the other side of a daylight saving transition.
fn local_capture_dates() -> impl Fn(u64) -> String {
    use objc2_foundation::{NSCalendar, NSCalendarUnit, NSDate};

    let calendar = NSCalendar::currentCalendar();
    move |instant| {
        let date = NSDate::dateWithTimeIntervalSince1970(instant as f64);
        let component = |unit| calendar.component_fromDate(unit, &date);
        let year = component(NSCalendarUnit::Year);
        let month = component(NSCalendarUnit::Month);
        let day = component(NSCalendarUnit::Day);
        format!("{year:04}-{month:02}-{day:02}")
    }
}

impl VersionedIndex {
    /// Stars and tags must reach disk before their revision becomes visible.
    /// Run the atomic update under the same lock as scans and OCR. Zero
    /// means no change. Batch stars and tags count distinct changed paths.
    fn save_preferences(
        &mut self,
        update: impl FnOnce(&mut HistoryIndex) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        // A tile can only exist after the first index load.
        let index = self.index.as_mut().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let changed = update(index)?;
        if changed != 0 {
            self.revision += 1;
        }
        Ok(changed)
    }
}

enum PreferenceEdit {
    Projects,
    Inbox,
    Details,
    Favorite,
    BatchFavorites { favorite: bool },
    BatchTag { success: Msg, unchanged: Msg },
    LibraryTag(history::TagChange, Msg),
}

enum OcrUpdate {
    Patch(OcrPatch),
    Full(Vec<HistoryItem>),
}

#[derive(Default)]
pub struct HistoryState {
    window: Option<HistoryWindow>,
    /// Shared index snapshot, always newest first regardless of the window sort.
    snapshot: Rc<Vec<HistoryItem>>,
    snapshot_revision: u64,
    index: SharedIndex,
    /// Bumped whenever the window closes, so late thumbnails / OCR batches
    /// for a closed window are dropped.
    generation: Arc<AtomicU64>,
    thumbs: HistoryThumbnails,
    ocr_running: bool,
    /// Shared by image and text copies, which can finish in either order.
    copy_request: u64,
    /// Closing the window invalidates feedback, but the pending write still
    /// owns its slot until the main queue receives its completion.
    ocr_export_request: u64,
    /// A later open must supersede an unfinished OCR location request.
    ocr_open_request: u64,
    pending_ocr_export: Option<u64>,
    refresh_running: bool,
    refresh_again: bool,
    archive_on_open: bool,
    cleanup_running: bool,
    pending_preferences: usize,
    /// Only actual star edits supersede earlier snapshots.
    favorite_request: u64,
    /// The most recent confirmed screenshot rename can be undone once.
    last_rename: Option<history::RenameUndo>,
    /// A confirmed OCR batch has its own undo slot, independent of file renames.
    last_ocr_replace: Option<Arc<history::ocr_replace::ReplacePlan>>,
    last_templates: Option<history::annotation::TemplatePlan>,
    reviewing_templates: bool,
    last_auto_tags: Option<Arc<history::tag_rules::Batch>>,
    /// Finder destinations for the latest confirmed cleanup in this process.
    last_cleanup: Option<Arc<history::duplicates::CleanupBatch>>,
    reviewing_auto_tags: bool,
    reviewing_inbox: bool,
    reviewing_audit: bool,
    audit_undo: Vec<Arc<history::audit::Receipt>>,
    integrity_running: bool,
    palette_running: bool,
    long_image_running: bool,
    mask_running: bool,
    /// A hint supersedes the notification only. A committed save must still
    /// refresh the window even if no later save will publish its snapshot.
    favorite_hint_after: u64,
    /// A later Add/Remove Tag click supersedes feedback, including empty
    /// hints. Committed snapshots are still published in revision order.
    batch_tag_request: u64,
    editing_library_tag: bool,
    deferred_snapshot: Option<(Vec<HistoryItem>, u64)>,
}

impl HistoryState {
    fn close_window(&mut self) -> Option<HistoryWindow> {
        self.copy_request += 1;
        self.ocr_export_request += 1;
        self.reviewing_inbox = false;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.window.take()
    }

    fn begin_ocr_export(&mut self) -> Option<u64> {
        if self.pending_ocr_export.is_some() {
            return None;
        }
        self.ocr_export_request += 1;
        self.pending_ocr_export = Some(self.ocr_export_request);
        if let Some(window) = &self.window {
            window.set_ocr_export_busy(true);
        }
        self.pending_ocr_export
    }

    /// A late callback must never unlock a newer request or post its toast.
    fn finish_ocr_export(&mut self, request: u64) -> bool {
        if self.pending_ocr_export != Some(request) {
            return false;
        }
        self.pending_ocr_export = None;
        if let Some(window) = &self.window {
            window.set_ocr_export_busy(false);
        }
        self.ocr_export_request == request
    }
}

fn utility() -> dispatch2::DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::Utility))
}

fn user_initiated() -> dispatch2::DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated))
}

fn rename_error_message(error: history::RenameError) -> Msg {
    match error {
        history::RenameError::Changed => Msg::HistoryRenameChanged,
        history::RenameError::Conflict => Msg::HistoryRenameConflict,
        history::RenameError::Rollback => Msg::HistoryRenameRollback,
        history::RenameError::Io(_) | history::RenameError::Save(_) => Msg::HistoryRenameFailed,
    }
}

/// Star and tag writes share an index lock. Acquire it in click order too,
/// so a delayed older write can't undo a more recent choice.
fn preference_queue() -> &'static DispatchQueue {
    static QUEUE: std::sync::OnceLock<dispatch2::DispatchRetained<DispatchQueue>> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| DispatchQueue::new("com.lumora.history.preferences", None))
}

/// Run `f` on the loaded index (loading it first), then save it when `f`
/// says it changed. Call off the main thread.
fn with_index<R>(shared: &SharedIndex, path: &Path, f: impl FnOnce(&mut HistoryIndex, u64) -> (R, bool)) -> (R, u64) {
    let mut guard = shared.lock().unwrap_or_else(|p| p.into_inner());
    let VersionedIndex { index, revision } = &mut *guard;
    let index = index.get_or_insert_with(|| HistoryIndex::load_or_default(path));
    let (r, changed) = f(index, *revision);
    if changed {
        *revision += 1;
        if let Err(e) = index.save(path) {
            log::warn!("saving the history index failed: {e}");
        }
    }
    (r, *revision)
}

/// The history item for a file Lumora just wrote, if it is one.
fn item_for(path: &Path) -> Option<HistoryItem> {
    match history::classify(path)? {
        FileClass::Image => {
            let meta = FileMeta::of(path)?;
            let doc = lumora_doc::doc_path_for(path);
            let document = FileMeta::of(&doc).map(|_| doc);
            let mut item = HistoryItem { document, ..HistoryItem::new(path.to_path_buf(), ItemKind::Screenshot, meta) };
            if let Some((w, h)) = history::read_dimensions(path, ItemKind::Screenshot) {
                (item.width_px, item.height_px) = (Some(w), Some(h));
            }
            Some(item)
        }
        FileClass::Document => {
            let png = lumora_doc::export_path_for(path);
            if FileMeta::of(&png).is_some() {
                return item_for(&png);
            }
            let mut item = HistoryItem::new(path.to_path_buf(), ItemKind::Document, FileMeta::of(path)?);
            if let Some((w, h)) = history::read_dimensions(path, ItemKind::Document) {
                (item.width_px, item.height_px) = (Some(w), Some(h));
            }
            Some(item)
        }
        FileClass::Movie => {
            let mut item = HistoryItem::new(path.to_path_buf(), ItemKind::Recording, FileMeta::of(path)?);
            if let Some((w, h)) = lumora_capture::recorder::video_dimensions(path) {
                (item.width_px, item.height_px) = (Some(w), Some(h));
            }
            Some(item)
        }
    }
}

/// Render only on a missing or undecodable disk entry.
fn make_thumbnail(req: &ThumbRequest, decoder: &Thumbnailer) -> Option<CFRetained<CGImage>> {
    match req.kind {
        ItemKind::Screenshot => decoder.file(&req.path),
        ItemKind::Document => lumora_doc::with_png(&req.path, |png| decoder.data(png)).ok()?,
        ItemKind::Recording => lumora_capture::recorder::thumbnail(&req.path, f64::from(history::THUMB_MAX_PX)),
    }
}

fn save_thumbnail(cached: &Path, img: &CGImage) {
    match lumora_capture::image::png_bytes(img, 1.0) {
        Ok(png) => {
            if let Err(e) = history::write_thumbnail(cached, &png) {
                log::debug!("thumbnail cache write failed: {e}");
            }
        }
        Err(e) => log::debug!("thumbnail encode failed: {e}"),
    }
}

/// The full image of a screenshot or document, for OCR.
fn full_image(path: &Path, kind: ItemKind) -> Option<CFRetained<CGImage>> {
    match kind {
        ItemKind::Screenshot => lumora_capture::image::read_file(path).map(|(img, _)| img),
        ItemKind::Document => lumora_doc::with_png(path, lumora_capture::image::decode_image).ok()?,
        ItemKind::Recording => None,
    }
}

impl App {
    fn history_index_path(&self) -> PathBuf {
        history::index_path(&self.home)
    }

    /// Whether the history window is open.
    pub fn history_open(&self) -> bool {
        self.history.borrow().window.is_some()
    }

    pub(crate) fn relabel_history(&self) {
        if let Some(window) = self.history.borrow().window.as_ref() {
            window.relabel();
        }
    }

    /// Status menu / ⌥⇧H: open (or bring forward) the history window.
    pub fn show_history(self: &Rc<Self>) {
        if let Some(w) = self.history.borrow().window.as_ref() {
            w.focus();
            return;
        }
        let cache = self.history.borrow().thumbs.clone();
        let window = HistoryWindow::show_with_cache(self.mtm, self.sink.clone(), cache);
        window.set_album_path(history::support_dir(&self.home).join(history::albums::FILE_NAME));
        window.set_saved_filters(self.settings.borrow().history_filters.clone());
        window.set_ocr_export_busy(self.history.borrow().pending_ocr_export.is_some());
        self.history.borrow_mut().window = Some(window);
        self.history.borrow_mut().archive_on_open = true;
        self.refresh_history();
    }

    /// Rescan the save folder and merge it into the index (background),
    /// then show the result.
    pub fn refresh_history(self: &Rc<Self>) {
        {
            let mut h = self.history.borrow_mut();
            if h.refresh_running {
                h.refresh_again = true;
                return;
            }
            h.refresh_running = true;
        }
        let s = self.settings.borrow();
        let folder = s.save_folder(&self.home);
        let names = NameMatcher::new(&s.general.filename_template);
        drop(s);
        let shared = self.history.borrow().index.clone();
        let path = self.history_index_path();
        let thumbs_dir = history::thumbnail_dir(&self.home);
        utility().exec_async(move || {
            let scanned = history::scan_folder(&folder, &names);
            let (movies, _) = with_index(&shared, &path, |idx, _| {
                idx.refresh(scanned, FileMeta::of);
                for (p, kind) in idx.missing_dimensions() {
                    if let Some((w, h)) = history::read_dimensions(&p, kind) {
                        idx.set_dimensions(&p, w, h);
                    }
                }
                let movies: Vec<PathBuf> = idx
                    .items
                    .iter()
                    .filter(|i| i.kind == ItemKind::Recording && i.dimensions().is_none())
                    .map(|i| i.path.clone())
                    .collect();
                (movies, true)
            });
            // AVFoundation reads happen outside the lock.
            let dims: Vec<(PathBuf, (u32, u32))> = movies
                .into_iter()
                .filter_map(|p| lumora_capture::recorder::video_dimensions(&p).map(|d| (p, d)))
                .collect();
            let ((items, archive_rules), revision) = with_index(&shared, &path, |idx, _| {
                let mut changed = false;
                for (p, (w, h)) in &dims {
                    changed |= idx.set_dimensions(p, *w, *h);
                }
                ((idx.items.clone(), idx.archive_rules.clone()), changed)
            });
            let snapshot = (items, revision);
            let live: HashSet<String> = snapshot.0.iter().map(HistoryItem::thumb_key).collect();
            let pruned = history::prune_thumbnails(&thumbs_dir, &live);
            if pruned > 0 {
                log::info!("removed {pruned} stale history thumbnail(s)");
            }
            on_main(move |app| {
                let again = {
                    let mut h = app.history.borrow_mut();
                    h.refresh_running = false;
                    std::mem::take(&mut h.refresh_again)
                };
                app.history_loaded(snapshot);
                if again {
                    app.refresh_history();
                } else {
                    let review = std::mem::take(&mut app.history.borrow_mut().archive_on_open);
                    if review {
                        app.review_archive(archive_rules, true);
                    }
                }
            });
        });
    }

    /// Workers can enqueue their callbacks in a different order from
    /// their writes. Never replace a newer snapshot with an older one.
    fn history_loaded(self: &Rc<Self>, snapshot: (Vec<HistoryItem>, u64)) {
        self.publish_history(snapshot, None);
    }

    fn publish_history(
        self: &Rc<Self>,
        (items, revision): (Vec<HistoryItem>, u64),
        change: Option<&history::TagChange>,
    ) {
        {
            let mut h = self.history.borrow_mut();
            if revision < h.snapshot_revision {
                return;
            }
            // A scan can publish the edited rows before the write callback.
            // Applying the old filter even once would discard checked paths.
            if h.editing_library_tag {
                if h.deferred_snapshot.as_ref().map_or(true, |(_, rev)| revision >= *rev) {
                    h.deferred_snapshot = Some((items, revision));
                }
                return;
            }
            h.snapshot = Rc::new(items);
            h.snapshot_revision = revision;
        }
        self.show_history_snapshot(change);
    }

    fn show_history_snapshot(self: &Rc<Self>, change: Option<&history::TagChange>) {
        let policy = self.settings.borrow().history;
        {
            let h = self.history.borrow();
            if let Some(w) = h.window.as_ref() {
                let expired = policy.cleanup_count_sorted(&h.snapshot, system::unix_now());
                w.set_snapshot_with_tag_change(
                    h.snapshot.clone(),
                    expired,
                    policy.retention.days().unwrap_or(0),
                    change,
                );
            }
        }
        self.continue_history_ocr();
    }

    /// Lumora wrote `path` (a capture, an editor save, a `.lumora`, a
    /// recording, or a capture moved out of the scratch folder): record it.
    pub fn history_note(self: &Rc<Self>, path: PathBuf) {
        self.history_note_with_source(path, None);
    }

    pub(crate) fn history_note_with_source(self: &Rc<Self>, path: PathBuf, source: Option<CaptureSource>) {
        if path.starts_with(system::temp_dir()) {
            return;
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            let Some(mut item) = item_for(&path) else { return };
            item.source = source;
            let (items, revision) = with_index(&shared, &index_path, |idx, _| {
                let changed = idx.upsert_if_current(item);
                (changed.then(|| idx.items.clone()), changed)
            });
            let Some(items) = items else { return };
            on_main(move |app| {
                if app.history.borrow().window.is_some() {
                    app.history_loaded((items, revision));
                }
            });
        });
    }

    /// Lumora moved `path` to the Trash itself (Quick Access Delete).
    pub fn history_forget(&self, path: PathBuf) {
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            with_index(&shared, &index_path, |idx, _| ((), idx.remove(&path)));
        });
    }

    /// Text was recognised on the capture saved as `path`: keep it for
    /// search.
    pub fn history_note_ocr(&self, path: PathBuf, identity: history::SourceFile, text: String) {
        if path.starts_with(system::temp_dir()) {
            return;
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            let (items, revision) = with_index(&shared, &index_path, |idx, _| {
                let changed = idx.get(&path).is_some_and(|row| row.file_identity == Some(identity))
                    && idx.set_ocr_text(&path, &text);
                (changed.then(|| idx.items.clone()), changed)
            });
            if let Some(items) = items {
                on_main(move |app| {
                    if app.history_open() {
                        app.history_loaded((items, revision));
                    }
                });
            }
        });
    }

    /// While the window is open, recognise text on screenshots that have
    /// none yet, a batch at a time (newest first), so search finds them.
    fn continue_history_ocr(self: &Rc<Self>) {
        let (batch, generation, shared, patch_from) = {
            let h = self.history.borrow();
            if h.ocr_running || h.window.is_none() {
                return;
            }
            let batch: Vec<_> = h
                .snapshot
                .iter()
                .enumerate()
                .filter(|(_, item)| item.wants_ocr())
                .take(OCR_BATCH)
                .map(|(position, item)| (position, item.clone()))
                .collect();
            let patch_from = h.window.as_ref().filter(|w| w.can_patch_ocr(&h.snapshot)).map(|_| h.snapshot_revision);
            (batch, h.generation.clone(), h.index.clone(), patch_from)
        };
        if batch.is_empty() {
            return;
        }
        self.history.borrow_mut().ocr_running = true;
        let gen = generation.load(Ordering::SeqCst);
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            let mut results = Vec::with_capacity(batch.len());
            for (position, item) in batch {
                if generation.load(Ordering::SeqCst) != gen {
                    break;
                }
                // An unreadable image or a Vision error still counts as
                // "looked": it is retried only when the file changes.
                // Drain temporary ImageIO and Vision objects before the next image.
                let text = objc2::rc::autoreleasepool(|_| {
                    full_image(&item.path, item.kind)
                        .and_then(|img| lumora_capture::ocr::recognize_sync(&img).ok())
                        .unwrap_or_default()
                });
                results.push((position, item, text));
            }
            let update = with_index(&shared, &index_path, |idx, revision| {
                let current = || generation.load(Ordering::SeqCst) == gen;
                let (changed, patch) = idx.backfill_ocr_batch(results, current() && patch_from == Some(revision));
                let update = current().then(|| match patch {
                    Some(patch) => OcrUpdate::Patch(patch),
                    None => OcrUpdate::Full(idx.items.clone()),
                });
                (update, changed)
            });
            on_main(move |app| app.finish_history_ocr(gen, update));
        });
    }

    fn finish_history_ocr(self: &Rc<Self>, gen: u64, (update, revision): (Option<OcrUpdate>, u64)) {
        let mut h = self.history.borrow_mut();
        h.ocr_running = false;
        if h.generation.load(Ordering::SeqCst) == gen && revision == h.snapshot_revision && update.is_some() {
            // A whole batch can now be rejected because the files changed
            // on disk before any new index revision. Don't retry that snapshot.
            drop(h);
            self.refresh_history();
            return;
        }
        if h.generation.load(Ordering::SeqCst) != gen || revision <= h.snapshot_revision {
            // A reopened window or a newer snapshot may be waiting for OCR.
            drop(h);
            self.continue_history_ocr();
            return;
        }
        match update {
            Some(OcrUpdate::Full(items)) => {
                drop(h);
                self.history_loaded((items, revision));
            }
            Some(OcrUpdate::Patch(patch)) => {
                let HistoryState { window, snapshot, snapshot_revision, .. } = &mut *h;
                if revision == *snapshot_revision + 1
                    && window.as_ref().is_some_and(|w| w.try_patch_ocr(snapshot, patch))
                {
                    *snapshot_revision = revision;
                    drop(h);
                    self.show_history_snapshot(None);
                    return;
                }
                // A dialog pinned the snapshot or a newer edit intervened. Keep
                // the batch active until the background snapshot arrives.
                h.ocr_running = true;
                let shared = h.index.clone();
                let generation = h.generation.clone();
                drop(h);
                let path = self.history_index_path();
                utility().exec_async(move || {
                    let full = with_index(&shared, &path, |idx, _| {
                        let update =
                            (generation.load(Ordering::SeqCst) == gen).then(|| OcrUpdate::Full(idx.items.clone()));
                        (update, false)
                    });
                    on_main(move |app| app.finish_history_ocr(gen, full));
                });
            }
            None => {
                drop(h);
                self.continue_history_ocr();
            }
        }
    }

    pub fn on_history(self: &Rc<Self>, action: HistoryAction) {
        match action {
            HistoryAction::StoreFilters { previous, updated } => {
                let mut settings = self.settings.borrow_mut();
                let saved = settings.history_filters == previous
                    && self
                        .settings_path
                        .as_deref()
                        .is_some_and(|path| settings.save_history_filters(path, updated).is_ok());
                let current = settings.history_filters.clone();
                drop(settings);
                if let Some(window) = self.history.borrow().window.as_ref() {
                    window.set_saved_filters(current);
                }
                let notice = if saved {
                    Notice::Success(Msg::HistoryFiltersUpdated)
                } else {
                    Notice::Error(Msg::HistoryFiltersSaveFailed)
                };
                self.notify(notice, None);
            }
            HistoryAction::Closed => {
                let w = self.history.borrow_mut().close_window();
                drop(w);
            }
            HistoryAction::NeedThumbnails(reqs) => self.history_thumbnails(reqs),
            HistoryAction::Reopen(path) => self.history_reopen(&path, None),
            HistoryAction::LocateOcr(request) => self.history_locate_ocr(*request),
            HistoryAction::AnnotateWith(path, template) => self.history_reopen(&path, Some(template)),
            HistoryAction::ApplyTemplates(targets, initial) => self.history_apply_templates(Some((targets, initial))),
            HistoryAction::UndoTemplates => self.history_apply_templates(None),
            HistoryAction::AnnotationHint(reason) => self.notify(Notice::Warning(reason), None),
            HistoryAction::RenameScreenshots(plan) => self.history_rename_screenshots(plan),
            HistoryAction::RenameHint(reason) => self.notify(Notice::Warning(reason), None),
            HistoryAction::UndoRename => self.history_undo_rename(),
            HistoryAction::ProjectWorkspace(checked) => self.history_projects(checked),
            HistoryAction::ScreenshotInbox => self.history_inbox(),
            HistoryAction::AuditLibrary => self.history_audit(false),
            HistoryAction::UndoAudit => self.history_audit(true),
            HistoryAction::InspectMetadata(selection) => self.history_metadata(selection),
            HistoryAction::AutoTagRules => self.history_tag_rules(false),
            HistoryAction::UndoAutoTags => self.history_tag_rules(true),
            HistoryAction::WindowTimeline(path) => self.history_window_timeline(path),
            HistoryAction::PickColors(path) => self.history_palette(path),
            HistoryAction::WatermarkScreenshots(selection) => self.history_watermark(selection),
            HistoryAction::CompareScreenshots(selection) => self.history_collage(selection),
            HistoryAction::StitchScreenshots(selection) => self.history_stitch(selection),
            HistoryAction::MaskScreenshots(selection) => self.history_mask(selection),
            HistoryAction::ReviewOcrWords(path) => self.history_review_ocr(path),
            HistoryAction::TranslateOcr(path) => self.history_translate_ocr(path),
            HistoryAction::ReviewOcrTable(path) => self.history_table(path),
            HistoryAction::OcrWorkbench(path) => self.history_workbench(path),
            HistoryAction::FindNearDuplicates => self.history_find_duplicates(true),
            HistoryAction::CleanupSimilar => self.history_cleanup_similar(),
            HistoryAction::UndoSimilarCleanup => self.history_undo_cleanup(),
            HistoryAction::ExtractEntities(checked) => self.history_entities(checked),
            HistoryAction::ReplaceCheckedOcr(None) => self.notify(Notice::Warning(Msg::HistoryOcrReplaceNone), None),
            HistoryAction::ReplaceCheckedOcr(Some(checked)) => self.history_replace_ocr(Some(checked)),
            HistoryAction::UndoOcrReplace => self.history_replace_ocr(None),
            HistoryAction::CheckIntegrity => self.history_integrity_check(),
            HistoryAction::Copy(path) => self.history_copy(&path),
            HistoryAction::CopyText(path, clipboard) => self.history_copy_text(&path, clipboard),
            HistoryAction::SetFavorite { path, favorite } => {
                self.history_save_preferences(
                    Msg::HistoryFavoriteFailed,
                    PreferenceEdit::Favorite,
                    move |index, file| index.save_favorite(file, &path, favorite).map(usize::from),
                );
            }
            HistoryAction::FavoriteHint(message) => self.history_favorite_hint(message),
            HistoryAction::SetFavorites { paths, .. } if paths.is_empty() => {
                self.history_favorite_hint(Msg::HistoryFavoriteNone);
            }
            HistoryAction::SetFavorites { paths, favorite } => {
                self.history_save_preferences(
                    Msg::HistoryFavoriteFailed,
                    PreferenceEdit::BatchFavorites { favorite },
                    move |index, file| index.save_favorites_count(file, &paths, favorite),
                );
            }
            HistoryAction::SetTag { paths, name, present } => {
                let (success, unchanged) = if present {
                    (Msg::HistoryTagAdded, Msg::HistoryTagUnchanged)
                } else {
                    (Msg::HistoryTagRemoved, Msg::HistoryTagNotPresent)
                };
                self.history_save_preferences(
                    Msg::HistoryTagFailed,
                    PreferenceEdit::BatchTag { success, unchanged },
                    move |index, file| {
                        if present {
                            index.save_tag(file, &paths, &name, true)
                        } else {
                            index.edit_checked_tag(file, &paths, &name, None)
                        }
                    },
                );
            }
            HistoryAction::ReplaceTag { paths, from, to } => {
                self.history_save_preferences(
                    Msg::HistoryTagFailed,
                    PreferenceEdit::BatchTag { success: Msg::HistoryTagReplaced, unchanged: Msg::HistoryTagNotPresent },
                    move |index, file| index.edit_checked_tag(file, &paths, &from, Some(&to)),
                );
            }
            HistoryAction::ClearCheckedTags(targets) => {
                self.history_save_preferences(
                    Msg::HistoryTagFailed,
                    PreferenceEdit::BatchTag {
                        success: Msg::HistoryTagsCleared,
                        unchanged: Msg::HistoryClearTagsUnchanged,
                    },
                    move |index, file| index.clear_checked_tags(file, &targets),
                );
            }
            HistoryAction::EditDetails(edit) => {
                self.history_save_preferences(
                    Msg::HistoryDetailsFailed,
                    PreferenceEdit::Details,
                    move |index, file| index.save_details(file, edit),
                );
            }
            HistoryAction::TagHint(message) => self.history_tag_hint(message),
            HistoryAction::RenameTag { from, to, merge } => self.history_edit_tag(from, Some((to, merge))),
            HistoryAction::DeleteTag { name } => self.history_edit_tag(name, None),
            HistoryAction::Share(path) => {
                if self.history_item(&path).is_some_and(|item| item.kind != ItemKind::Document) {
                    self.share_capture(path);
                }
            }
            HistoryAction::Reveal(path) => {
                if self.history_check_exists(&path) {
                    system::reveal_in_finder(&path);
                }
            }
            HistoryAction::Delete(path) => self.history_delete(&path),
            HistoryAction::ExportMany { skipped, sources } => self.choose_export_folder(skipped, sources),
            HistoryAction::CopyFavoriteList(list, lang) => self.history_copy_favorite_list(list, lang),
            HistoryAction::CopyOverview(overview, lang) => self.history_copy_overview(overview, lang),
            HistoryAction::CopyFilteredOcr(list, lang) => self.history_copy_filtered_ocr(list, lang),
            HistoryAction::CopyVisibleText(list, clipboard) => self.history_copy_visible_text(list, clipboard),
            HistoryAction::CopySelectedOcr(list, lang, clipboard) => {
                self.history_copy_selected_ocr(list, lang, clipboard)
            }
            HistoryAction::CopySelectedJson(list, clipboard) => self.history_copy_selected_json(list, clipboard),
            HistoryAction::CopySelectedTsv(list, clipboard) => self.history_copy_selected_tsv(list, clipboard),
            HistoryAction::CopySelectedCsv(list, clipboard) => self.history_copy_selected_csv(list, clipboard),
            HistoryAction::CopySelectedPaths(list, clipboard) => self.history_copy_selected_paths(list, clipboard),
            HistoryAction::CopyOcrMarkdown(rows, clipboard) => self.history_copy_ocr_markdown(rows, clipboard),
            HistoryAction::ExportOcrMarkdown(rows) => self.history_export_ocr_markdown(rows),
            HistoryAction::ExportSelectedCsv(list) => self.history_export_selected(list, ListExport::CSV, language()),
            HistoryAction::ExportSelectedJson(list) => self.history_export_selected(list, ListExport::JSON, language()),
            HistoryAction::ExportSelectedMarkdown(list, lang) => {
                self.history_export_selected(list, ListExport::MARKDOWN, lang)
            }
            HistoryAction::ExportSelectedTsv(list) => self.history_export_selected(list, ListExport::TSV, language()),
            HistoryAction::ExportPackage(package) => self.history_export_package(package),
            HistoryAction::ExportNotes => self.history_export_notes(),
            HistoryAction::LibraryStatistics => self.history_statistics(),
            HistoryAction::BackupIndex => self.history_index_transfer(false),
            HistoryAction::RestoreIndex => self.history_index_transfer(true),
            HistoryAction::ArchiveRules => self.history_archive_rules(),
            HistoryAction::RestoreArchived(plan) => self.history_restore_archived(plan),
            HistoryAction::DeleteMany(paths) => self.history_delete_many(paths),
            HistoryAction::Trim(path) => {
                if self.history_check_exists(&path) {
                    self.open_trim(path, false, None);
                }
            }
            HistoryAction::TrashExpired => self.history_trash_expired(),
            HistoryAction::FindDuplicates => self.history_find_duplicates(false),
        }
    }

    fn history_statistics(&self) {
        // Read the whole snapshot, then release the borrow before opening a modal.
        let snapshot = {
            let h = self.history.borrow();
            if h.window.is_none() {
                return;
            }
            if h.pending_preferences != 0 || h.refresh_running || h.cleanup_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryArchiveBusy), None);
                return;
            }
            h.snapshot.clone()
        };
        match history::LibraryStatistics::collect(&snapshot, local_capture_dates()) {
            Ok(stats) => lumora_ui::history_window::statistics::show(self.mtm, &stats),
            Err(msg) => self.notify(Notice::Error(msg), None),
        }
    }

    fn history_edit_tag(&self, from: String, destination: Option<(String, bool)>) {
        let (failure, success) = match &destination {
            Some((_, true)) => (Msg::HistoryRenameTagFailed, Msg::HistoryTagMerged),
            Some((_, false)) => (Msg::HistoryRenameTagFailed, Msg::HistoryTagRenamed),
            None => (Msg::HistoryDeleteTagFailed, Msg::HistoryTagDeleted),
        };
        // Chained library edits must never redirect the filter in reverse callback order.
        if self.history.borrow().editing_library_tag {
            self.notify(Notice::Error(failure), None);
            return;
        }
        let change = history::TagChange { from: from.clone(), to: destination.as_ref().map(|(to, _)| to.clone()) };
        self.history_save_preferences(failure, PreferenceEdit::LibraryTag(change, success), move |index, file| {
            let changed = match destination {
                Some((to, merge)) => index.rename_tag(file, &from, &to, merge)?,
                None => index.delete_tag(file, &from)?,
            };
            if !changed {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            Ok(1)
        });
    }

    fn history_favorite_hint(&self, message: Msg) {
        let mut h = self.history.borrow_mut();
        h.favorite_hint_after = h.favorite_request;
        drop(h);
        if self.history_open() && !self.pending_history_favorite_or_close(true) {
            self.notify(Notice::Warning(message), None);
        }
    }

    fn history_tag_hint(&self, message: Msg) {
        self.history.borrow_mut().batch_tag_request += 1;
        if self.history_open() && !self.pending_history_batch_tag_or_close() {
            self.notify(Notice::Warning(message), None);
        }
    }

    fn history_rename_screenshots(self: &Rc<Self>, plan: history::RenamePlan) {
        let (generation, shared) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || h.pending_preferences != 0 || h.cleanup_running || h.refresh_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryRenameBusy), None);
                return;
            }
            let generation = h.generation.load(Ordering::SeqCst);
            h.pending_preferences += 1;
            (generation, h.index.clone())
        };
        let index_path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = state
                    .index
                    .as_mut()
                    .ok_or(history::RenameError::Changed)
                    .and_then(|index| plan.apply(index, &index_path).map(|undo| (undo, index.items.clone())));
                result.map(|(undo, rows)| {
                    state.revision += 1;
                    (undo, (rows, state.revision))
                })
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                let current =
                    app.history_open() && app.history.borrow().generation.load(Ordering::SeqCst) == generation;
                match result {
                    Ok((undo, snapshot)) => {
                        app.history.borrow_mut().last_rename = Some(undo);
                        app.history_loaded(snapshot);
                        if current {
                            app.notify(Notice::Success(Msg::HistoryRenameDone), None);
                        }
                    }
                    Err(error) if current => app.notify(Notice::Error(rename_error_message(error)), None),
                    _ => {}
                }
            });
        });
    }

    fn history_undo_rename(self: &Rc<Self>) {
        let (generation, undo) = {
            let h = self.history.borrow();
            let Some(undo) = h.last_rename.clone() else {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryRenameUndoNone), None);
                return;
            };
            if h.window.is_none() || h.pending_preferences != 0 || h.cleanup_running || h.refresh_running {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryRenameBusy), None);
                return;
            }
            (h.generation.load(Ordering::SeqCst), undo)
        };
        if !lumora_ui::history_window::rename::confirm_undo(self.mtm, &undo) {
            return;
        }
        let shared = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if h.last_rename.as_ref() != Some(&undo)
                || h.pending_preferences != 0
                || h.cleanup_running
                || h.refresh_running
            {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryRenameBusy), None);
                return;
            }
            h.pending_preferences += 1;
            h.index.clone()
        };
        let index_path = self.history_index_path();
        preference_queue().exec_async(move || {
            let result = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = state
                    .index
                    .as_mut()
                    .ok_or(history::RenameError::Changed)
                    .and_then(|index| undo.undo(index, &index_path).map(|()| index.items.clone()));
                result.map(|rows| {
                    state.revision += 1;
                    (rows, state.revision)
                })
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                let current =
                    app.history_open() && app.history.borrow().generation.load(Ordering::SeqCst) == generation;
                match result {
                    Ok(snapshot) => {
                        app.history.borrow_mut().last_rename = None;
                        app.history_loaded(snapshot);
                        if current {
                            app.notify(Notice::Success(Msg::HistoryRenameUndone), None);
                        }
                    }
                    Err(error) if current => app.notify(Notice::Error(rename_error_message(error)), None),
                    _ => {}
                }
            });
        });
    }

    fn history_save_preferences(
        &self,
        failure: Msg,
        edit: PreferenceEdit,
        update: impl FnOnce(&mut HistoryIndex, &Path) -> std::io::Result<usize> + Send + 'static,
    ) {
        let (shared, generation, favorite_request, batch_tag_request) = {
            let mut h = self.history.borrow_mut();
            let (favorite_request, batch_tag_request) = match edit {
                PreferenceEdit::Favorite | PreferenceEdit::BatchFavorites { .. } => {
                    if h.window.is_none() {
                        return;
                    }
                    h.favorite_request += 1;
                    (Some((h.favorite_request, h.snapshot_revision)), None)
                }
                PreferenceEdit::LibraryTag(..) => {
                    h.editing_library_tag = true;
                    (None, None)
                }
                PreferenceEdit::Projects | PreferenceEdit::Inbox => (None, None),
                PreferenceEdit::BatchTag { .. } | PreferenceEdit::Details => {
                    if h.window.is_none() {
                        return;
                    }
                    h.batch_tag_request += 1;
                    (None, Some(h.batch_tag_request))
                }
            };
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.load(Ordering::SeqCst), favorite_request, batch_tag_request)
        };
        let index_path = self.history_index_path();
        preference_queue().exec_async(move || {
            let (result, revision, snapshot) = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let result = state.save_preferences(|index| update(index, &index_path));
                let revision = state.revision;
                // A superseded write may already have committed. Even if the
                // latest star request failed or changed nothing, its locked
                // post-rollback view can be newer than the window's snapshot.
                let publish = match favorite_request {
                    Some((_, shown)) => revision > shown,
                    None => result.is_ok(),
                };
                let snapshot = state.index.as_ref().filter(|_| publish).map(|index| (index.items.clone(), revision));
                (result, revision, snapshot)
            };
            on_main(move |app| {
                let (same_window, newest) = {
                    let mut h = app.history.borrow_mut();
                    h.pending_preferences -= 1;
                    let same_window = h.generation.load(Ordering::SeqCst) == generation;
                    let newest = if let Some((request, _)) = favorite_request {
                        // Discard the entire stale callback, including its snapshot.
                        // A click or close may already be queued but not yet handled.
                        if !same_window
                            || h.favorite_request != request
                            || app.pending_history_favorite_or_close(false)
                            || revision < h.snapshot_revision
                            || h.deferred_snapshot.as_ref().is_some_and(|(_, rev)| revision < *rev)
                        {
                            return;
                        }
                        snapshot.filter(|_| revision > h.snapshot_revision)
                    } else if matches!(edit, PreferenceEdit::LibraryTag(..)) {
                        h.editing_library_tag = false;
                        snapshot.into_iter().chain(h.deferred_snapshot.take()).max_by_key(|(_, rev)| *rev)
                    } else {
                        snapshot
                    };
                    (same_window, newest)
                };
                if !app.history_open() {
                    return;
                }
                if let Some(snapshot) = newest {
                    // Release a deferred scan on failure without redirecting its filter.
                    let change = match &edit {
                        PreferenceEdit::LibraryTag(change, _) if same_window && result.is_ok() => Some(change),
                        _ => None,
                    };
                    app.publish_history(snapshot, change);
                }
                if !same_window
                    || favorite_request.is_some_and(|(request, _)| {
                        app.history.borrow().favorite_hint_after == request
                            || app.pending_history_favorite_or_close(true)
                    })
                    || batch_tag_request.is_some_and(|request| {
                        app.history.borrow().batch_tag_request != request || app.pending_history_batch_tag_or_close()
                    })
                {
                    return;
                }
                match (result, edit) {
                    (Err(_), _) => app.notify(Notice::Error(failure), None),
                    (Ok(0), PreferenceEdit::Projects) => app.notify(Notice::Warning(Msg::ProjectConflict), None),
                    (Ok(_), PreferenceEdit::Projects) => app.notify(Notice::Success(Msg::ProjectSaved), None),
                    (Ok(0), PreferenceEdit::Inbox) => app.notify(Notice::Warning(Msg::InboxConflict), None),
                    (Ok(count), PreferenceEdit::Inbox) => {
                        app.notify(Notice::Success(Msg::ToastSaved), Some(trf(Msg::InboxSaved, &[&count])));
                    }
                    (Ok(0), PreferenceEdit::Details) => app.notify(Notice::Warning(Msg::HistoryDetailsStale), None),
                    (Ok(_), PreferenceEdit::Details) => app.notify(Notice::Success(Msg::HistoryDetailsSaved), None),
                    (Ok(_), PreferenceEdit::LibraryTag(_, success)) => app.notify(Notice::Success(success), None),
                    (Ok(changed), PreferenceEdit::BatchFavorites { favorite }) => {
                        let title = match (favorite, changed) {
                            (_, 0) => Msg::HistoryFavoritesUnchanged,
                            (true, _) => Msg::HistoryFavoritesAdded,
                            (false, _) => Msg::HistoryFavoritesRemoved,
                        };
                        let detail = trf(Msg::HistoryFavoritesChangedCount, &[&changed]);
                        app.notify(Notice::Success(title), Some(detail));
                    }
                    (Ok(changed), PreferenceEdit::BatchTag { success, unchanged }) => {
                        let title = if changed == 0 { unchanged } else { success };
                        let detail = trf(Msg::HistoryTagChangedCount, &[&changed]);
                        app.notify(Notice::Success(title), Some(detail));
                    }
                    _ => {}
                }
            });
        });
    }

    fn history_copy_favorite_list(&self, list: history::FavoriteList, lang: Language) {
        // Freeze clipboard text at request time. Resolve both parts of the
        // notification together when the winning write actually succeeds.
        let can_copy = self.history_copy_guard();
        user_initiated().exec_async(move || {
            let markdown = list.markdown(lang);
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                if lumora_capture::clipboard::copy_text(&markdown) {
                    app.notify(Notice::Success(Msg::HistoryListCopied), Some(list.summary(language())));
                } else {
                    app.notify(Notice::Warning(Msg::TextCopyFailed), None);
                }
            });
        });
    }

    fn history_copy_overview(&self, overview: history::HistoryOverview, lang: Language) {
        if !overview.can_copy() {
            self.notify(Notice::Warning(Msg::HistoryOverviewCopyNone), None);
            return;
        }
        let can_copy = self.history_copy_guard();
        user_initiated().exec_async(move || {
            let markdown = overview.markdown(lang);
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                if lumora_capture::clipboard::copy_text(&markdown) {
                    app.notify(Notice::Success(Msg::HistoryOverviewCopied), Some(overview.summary(language())));
                } else {
                    app.notify(Notice::Warning(Msg::TextCopyFailed), None);
                }
            });
        });
    }

    fn history_copy_filtered_ocr(&self, list: history::FilteredOcrList, lang: Language) {
        Self::history_copy_list(Msg::HistoryFilteredOcrCopied, None, self.history_copy_guard(), move || {
            list.markdown(lang, local_capture_dates())
        });
    }

    fn history_copy_visible_text(&self, list: history::FilteredOcrList, clipboard: isize) {
        let can_copy = self.history_copy_guard_at(clipboard);
        user_initiated().exec_async(move || {
            let result = list.plain_text();
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                match result {
                    Ok(text) => app.history_copy_plain_text(&text, Msg::HistoryVisibleTextCopied, can_copy),
                    Err(reason) => app.notify(Notice::Warning(reason), None),
                }
            });
        });
    }

    fn history_copy_plain_text(&self, text: &str, copied: Msg, can_copy: impl FnOnce(&App) -> bool) {
        let Some(chosen) = lumora_ui::ocr_rules::choose(self.mtm, self.settings_path.as_deref(), text) else {
            return;
        };
        // The modal loop can dispatch another request or close History.
        if !can_copy(self) {
            return;
        }
        if lumora_capture::clipboard::copy_text(&chosen) {
            self.notify(Notice::Success(copied), None);
        } else {
            self.notify(Notice::Warning(Msg::TextCopyFailed), None);
        }
    }

    // A modal can outlive the original window or an OCR edit. Consult
    // the committed row without blocking the UI behind an index write.
    fn history_ocr_current(&self, generation: u64, item: &HistoryItem) -> bool {
        let h = self.history.borrow();
        if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation {
            return false;
        }
        let reason = match h.index.try_lock() {
            Ok(state) if state.index.as_ref().and_then(|index| index.get(&item.path)) == Some(item) => return true,
            Ok(_) => Msg::HistoryTextChanged,
            Err(_) => Msg::HistoryOcrReplaceBusy,
        };
        drop(h);
        self.notify(Notice::Warning(reason), None);
        false
    }

    fn history_table(&self, path: Option<PathBuf>) {
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::HistoryTableSelect), None);
        };
        let Some(item) = self.history_item(&path) else {
            return self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
        };
        let generation = self.history.borrow().generation.load(Ordering::SeqCst);
        user_initiated().exec_async(move || {
            let result = item.ocr_table(|| {
                objc2::rc::autoreleasepool(|_| {
                    let image = full_image(&item.path, item.kind)?;
                    lumora_capture::ocr::recognize_boxes_sync(&image).ok()
                })
            });
            on_main(move |app| {
                if !app.history_ocr_current(generation, &item) {
                    return;
                }
                let review = result.and_then(|table| {
                    lumora_ui::history_window::ocr_table::review(app.mtm, &item.file_name_lossy(), table)
                });
                let (table, format) = match review {
                    Ok(Some(confirmed)) => confirmed,
                    Ok(None) => return,
                    Err(reason) => return app.notify(Notice::Warning(reason), None),
                };
                let can_copy = app.history_copy_guard();
                let source = item.clone();
                Self::history_copy_list(
                    Msg::HistoryTableCopied,
                    None,
                    move |app| can_copy(app) && app.history_ocr_current(generation, &item),
                    move || {
                        let text = table.render(format);
                        source.check_source()?;
                        Ok(text)
                    },
                );
            });
        });
    }

    fn history_copy_selected_ocr(&self, list: history::SelectedOcrList, lang: Language, clipboard: isize) {
        Self::history_copy_list(
            Msg::HistorySelectedOcrCopied,
            None,
            self.history_copy_guard_at(clipboard),
            move || list.markdown(lang),
        );
    }

    fn history_copy_selected_json(&self, list: history::SelectedOcrList, clipboard: isize) {
        Self::history_copy_list(
            Msg::HistorySelectedJsonCopied,
            Some(list.item_count()),
            self.history_copy_guard_at(clipboard),
            move || list.json(),
        );
    }

    fn history_copy_selected_tsv(&self, list: history::SelectedOcrList, clipboard: isize) {
        Self::history_copy_list(
            Msg::HistorySelectedTsvCopied,
            Some(list.item_count()),
            self.history_copy_guard_at(clipboard),
            move || list.tsv(),
        );
    }

    fn history_copy_selected_csv(&self, list: history::SelectedOcrList, clipboard: isize) {
        Self::history_copy_list(
            Msg::HistorySelectedCsvCopied,
            Some(list.item_count()),
            self.history_copy_guard_at(clipboard),
            move || list.csv(),
        );
    }

    fn history_copy_selected_paths(&self, list: history::SelectedPaths, clipboard: isize) {
        Self::history_copy_list(
            Msg::HistorySelectedPathsCopied,
            Some(list.item_count()),
            self.history_copy_guard_at(clipboard),
            move || list.text(),
        );
    }

    fn history_copy_list(
        copied: Msg,
        count: Option<usize>,
        can_copy: impl FnOnce(&App) -> bool + Send + 'static,
        render: impl FnOnce() -> Result<String, Msg> + Send + 'static,
    ) {
        user_initiated().exec_async(move || {
            let result = render();
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                match result {
                    Err(reason) => app.notify(Notice::Warning(reason), None),
                    Ok(text) if lumora_capture::clipboard::copy_text(&text) => {
                        let detail = count.map(|n| {
                            let msg = if n == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
                            trf(msg, &[&n])
                        });
                        app.notify(Notice::Success(copied), detail);
                    }
                    Ok(_) => app.notify(Notice::Warning(Msg::TextCopyFailed), None),
                }
            });
        });
    }

    fn history_copy_ocr_markdown(&self, rows: history::CheckedOcr, clipboard: isize) {
        let can_copy = self.history_copy_guard_at(clipboard);
        user_initiated().exec_async(move || {
            let result = rows.copy();
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                let Some(report) = result else {
                    app.notify(Notice::Warning(Msg::HistoryOcrNone), None);
                    return;
                };
                let notice = if report.exported == 0 {
                    Notice::Warning(Msg::HistoryOcrNothingToCopy)
                } else if lumora_capture::clipboard::copy_text(&report.markdown) {
                    Notice::Success(Msg::HistoryOcrCopied)
                } else {
                    app.notify(Notice::Warning(Msg::TextCopyFailed), None);
                    return;
                };
                app.notify(notice, Some(report.summary(language())));
            });
        });
    }

    fn history_export_package(&self, package: lumora_core::export::ScreenshotPackage) {
        use lumora_core::export::PackageError;
        if package.item_count() == 0 {
            let reason =
                if package.skipped() == 0 { Msg::HistoryPackageEmpty } else { Msg::HistoryPackageNoScreenshots };
            self.notify(Notice::Warning(reason), None);
            return;
        }
        // A previous title/note edit may still be queued. Do not export the
        // old details, or borrow the history state across the modal loop.
        if self.history.borrow().pending_preferences != 0 {
            self.notify(Notice::Warning(Msg::HistoryPackagePending), None);
            return;
        }
        let Some(request) = self.history.borrow_mut().begin_ocr_export() else {
            self.notify(Notice::Warning(Msg::HistoryPackageBusy), None);
            return;
        };
        let message = trf(Msg::HistoryPackageChoose, &[&package.item_count(), &package.skipped()]);
        let Some(folder) = lumora_ui::util::choose_export_directory(self.mtm, &message, tr(Msg::ExportPrompt)) else {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        };
        utility().exec_async(move || {
            let result = package.write(&folder);
            on_main(move |app| {
                if !app.history.borrow_mut().finish_ocr_export(request) {
                    return;
                }
                match result {
                    Ok(report) => {
                        let detail = trf(
                            Msg::HistoryPackageSummary,
                            &[&report.folder, &report.saved, &report.renamed, &report.without_text, &report.skipped],
                        );
                        app.notify(Notice::Success(Msg::HistoryPackageSaved), Some(detail));
                    }
                    Err(error) => {
                        let msg = match error {
                            PackageError::Empty => Msg::HistoryPackageEmpty,
                            PackageError::NoScreenshots => Msg::HistoryPackageNoScreenshots,
                            PackageError::Source => Msg::HistoryPackageSource,
                            PackageError::Destination => Msg::HistoryPackageDestination,
                            PackageError::Incomplete => Msg::HistoryPackageIncomplete,
                        };
                        app.notify(Notice::Error(msg), None);
                    }
                }
            });
        });
    }

    fn history_export_selected(&self, list: history::SelectedOcrList, format: ListExport, lang: Language) {
        if list.item_count() == 0 {
            let reason = if list.no_matches() { format.no_matches } else { format.unchecked };
            self.notify(Notice::Warning(reason), None);
            return;
        }
        // Share the Markdown reservation across the modal panel and the writer.
        let Some(request) = self.history.borrow_mut().begin_ocr_export() else { return };
        let dir = self.settings.borrow().save_folder(&self.home);
        let name = tr(format.default_name);
        let Some(path) = lumora_ui::util::choose_save_path(self.mtm, &dir, name, format.extension) else {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        };
        utility().exec_async(move || {
            // Every row is serialized once, including rows without current OCR.
            let written = (format.render)(&list, lang).ok().and_then(|text| {
                lumora_doc::write_atomic(&path, text.as_bytes()).ok()?;
                Some(list.item_count())
            });
            on_main(move |app| {
                if !app.history.borrow_mut().finish_ocr_export(request) {
                    return;
                }
                match written {
                    Some(n) => {
                        let unit = if n == 1 { Msg::HistoryCountOne } else { Msg::HistoryCount };
                        app.notify(Notice::Success(format.saved), Some(trf(unit, &[&n])));
                    }
                    None => app.notify(Notice::Error(format.failed), None),
                }
            });
        });
    }

    fn history_export_ocr_markdown(self: &Rc<Self>, rows: history::CheckedOcr) {
        // Reserve before the modal panel's nested event loop.
        let Some(request) = self.history.borrow_mut().begin_ocr_export() else { return };
        let lang = language();
        let dir = self.settings.borrow().save_folder(&self.home);
        let Some(path) = lumora_ui::util::choose_save_path(self.mtm, &dir, tr(Msg::HistoryOcrDefaultName), "md") else {
            self.history.borrow_mut().finish_ocr_export(request);
            return;
        };
        utility().exec_async(move || {
            // The image may have been replaced while the panel was open.
            // Check its source on the writer queue, just before saving.
            let result = rows.export(lang).and_then(|export| {
                lumora_doc::write_atomic(&path, export.markdown.as_bytes()).ok()?;
                Some(export)
            });
            on_main(move |app| {
                if !app.history.borrow_mut().finish_ocr_export(request) {
                    return;
                }
                match result {
                    Some(export) => {
                        let mut detail = export.summary(language());
                        if let Some(name) = path.file_name() {
                            detail.push_str(" · ");
                            detail.push_str(&name.to_string_lossy());
                        }
                        app.notify_text(
                            lumora_ui::toast::ToastKind::Success,
                            tr(Msg::HistoryOcrExported),
                            Some(&detail),
                        );
                    }
                    None => app.notify(Notice::Error(Msg::HistoryOcrExportFailed), None),
                }
            });
        });
    }

    fn history_item(&self, path: &Path) -> Option<HistoryItem> {
        history::find_primary(&self.history.borrow().snapshot, path).cloned()
    }

    /// `false` (with a toast and a rescan) when the file has gone.
    fn history_check_exists(self: &Rc<Self>, path: &Path) -> bool {
        if path.exists() {
            return true;
        }
        self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
        self.refresh_history();
        false
    }

    fn history_thumbnails(self: &Rc<Self>, reqs: Vec<ThumbRequest>) {
        let generation = {
            let h = self.history.borrow();
            if h.window.is_none() || reqs.is_empty() {
                return;
            }
            h.generation.clone()
        };
        let gen = generation.load(Ordering::SeqCst);
        let cache_dir = history::thumbnail_dir(&self.home);
        user_initiated().exec_async(move || {
            let decoder = Thumbnailer::new(history::THUMB_MAX_PX);
            let requests = reqs.into_iter().map(|req| {
                let path = cache_dir.join(format!("{}.png", req.key));
                (req, path)
            });
            let current = || generation.load(Ordering::SeqCst) == gen;
            history::visit_thumbnails(
                requests,
                current,
                |(_, path)| decoder.file(path),
                |(req, path), cached| {
                    let generated = if cached.is_none() { make_thumbnail(&req, &decoder) } else { None };
                    // Queue display before encoding and publishing a new entry.
                    let image = cached.or_else(|| generated.clone());
                    on_main(move |app| {
                        let h = app.history.borrow();
                        if h.generation.load(Ordering::SeqCst) != gen {
                            return;
                        }
                        if let Some(w) = h.window.as_ref() {
                            match image {
                                Some(img) => w.set_thumbnail(&req.key, &img),
                                None => w.thumbnail_failed(&req.key),
                            }
                        }
                    });
                    if let Some(img) = generated {
                        if current() {
                            save_thumbnail(&path, &img);
                        }
                    }
                },
            );
        });
    }

    fn history_apply_templates(
        self: &Rc<Self>,
        selection: Option<(history::annotation::CheckedAnnotations, Option<AnnotationTemplate>)>,
    ) {
        use lumora_core::annotate::template::{TemplateLibrary, TEMPLATE_FILE};
        use lumora_ui::history_window::batch_templates;
        let generation = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            if h.reviewing_templates
                || h.pending_preferences != 0
                || h.refresh_running
                || h.cleanup_running
                || h.integrity_running
            {
                drop(h);
                self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
                return;
            }
            h.reviewing_templates = true;
            h.generation.load(Ordering::SeqCst)
        };
        let plan = if let Some((targets, initial)) = selection {
            if targets.eligible() == 0 {
                self.history.borrow_mut().reviewing_templates = false;
                let reason = if targets.is_empty() { Msg::HistoryAnnotateOne } else { Msg::HistoryAnnotateRecording };
                return self.notify(Notice::Warning(reason), None);
            }
            let library = self
                .settings_path
                .as_ref()
                .map(|path| TemplateLibrary::load(&path.with_file_name(TEMPLATE_FILE), tr(Msg::TemplateMine)))
                .transpose();
            let library = match library {
                Ok(saved) => saved.unwrap_or_default(),
                Err(_) => {
                    self.notify(Notice::Warning(Msg::HistoryBatchLibraryFailed), None);
                    TemplateLibrary::default()
                }
            };
            let Some(style) = batch_templates::choose(self.mtm, &targets, initial, &library) else {
                self.history.borrow_mut().reviewing_templates = false;
                return;
            };
            targets.plan(style)
        } else {
            let previous = self.history.borrow().last_templates.clone();
            let Some(previous) = previous else {
                self.history.borrow_mut().reviewing_templates = false;
                return self.notify(Notice::Warning(Msg::HistoryBatchUndoNone), None);
            };
            previous
        };
        self.history_template_page(generation, plan, 0);
    }

    /// Like duplicate review, decode one bounded page away from the main queue.
    fn history_template_page(
        self: &Rc<Self>,
        generation: u64,
        mut plan: history::annotation::TemplatePlan,
        start: usize,
    ) {
        use history::annotation::TemplatePlan;
        use lumora_ui::history_window::batch_templates::{review, Choice};
        let live = self.history.borrow().generation.clone();
        user_initiated().exec_async(move || {
            let decoder = Thumbnailer::new(272);
            let images = plan.review_page(start, |path, kind| {
                if live.load(Ordering::SeqCst) != generation {
                    return None;
                }
                make_thumbnail(&ThumbRequest { path: path.to_owned(), kind, key: String::new() }, &decoder)
            });
            on_main(move |app| {
                if live.load(Ordering::SeqCst) != generation || !app.history_open() {
                    app.history.borrow_mut().reviewing_templates = false;
                    return;
                }
                let choice = review(app.mtm, &plan, start, &images);
                if live.load(Ordering::SeqCst) == generation && app.history_open() {
                    match choice {
                        Choice::Previous if start >= TemplatePlan::PAGE => {
                            return app.history_template_page(generation, plan, start - TemplatePlan::PAGE)
                        }
                        Choice::Next if start + images.len() < plan.changes().len() => {
                            return app.history_template_page(generation, plan, start + images.len())
                        }
                        Choice::Confirm if start + images.len() == plan.changes().len() => {
                            return app.history_commit_templates(generation, plan)
                        }
                        _ => {}
                    }
                }
                app.history.borrow_mut().reviewing_templates = false;
            });
        });
    }

    fn history_commit_templates(self: &Rc<Self>, generation: u64, plan: history::annotation::TemplatePlan) {
        use lumora_ui::history_window::batch_templates;
        let (shared, live) = {
            let mut h = self.history.borrow_mut();
            h.reviewing_templates = false;
            if h.pending_preferences != 0 || h.refresh_running || h.cleanup_running || h.integrity_running {
                drop(h);
                return self.notify(Notice::Warning(Msg::HistoryBatchPending), None);
            }
            h.pending_preferences += 1;
            (h.index.clone(), h.generation.clone())
        };
        let path = self.history_index_path();
        preference_queue().exec_async(move || {
            let (mut report, snapshot) = {
                let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
                let mut report = None;
                let saved = state.save_preferences(|index| {
                    if live.load(Ordering::SeqCst) != generation {
                        return Ok(0);
                    }
                    let outcomes = plan.apply(index, &path);
                    let changed = outcomes.count(history::annotation::Outcome::Applied);
                    report = Some(outcomes);
                    Ok(changed)
                });
                let snapshot = saved
                    .ok()
                    .filter(|n| *n != 0)
                    .and_then(|_| state.index.as_ref().map(|index| (index.items.clone(), state.revision)));
                (report, snapshot)
            };
            on_main(move |app| {
                app.history.borrow_mut().pending_preferences -= 1;
                if let Some(snapshot) = snapshot {
                    // Cancellations, conflicts and no-ops keep the last usable undo.
                    app.history.borrow_mut().last_templates = report.as_mut().and_then(|r| r.undo.take());
                    app.history_loaded(snapshot);
                }
                if !app.history_open() || app.history.borrow().generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                if let Some(report) = report {
                    batch_templates::result(app.mtm, &report);
                } else {
                    app.notify(Notice::Error(Msg::HistoryBatchSaveFailed), None);
                }
            });
        });
    }

    fn history_window_timeline(self: &Rc<Self>, path: Option<PathBuf>) {
        use history::timeline::{Error, Timeline};
        use lumora_ui::history_window::timeline;
        let Some(path) = path else {
            return self.notify(Notice::Warning(Msg::TimelineSelect), None);
        };
        // Drop the history borrow before AppKit runs its nested event loop.
        let (items, generation, serial) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            h.ocr_open_request += 1;
            (h.snapshot.clone(), h.generation.load(Ordering::SeqCst), h.ocr_open_request)
        };
        let series = match Timeline::new(items, &path) {
            Ok(series) => series,
            Err(error) => {
                let message = match error {
                    Error::SelectScreenshot => Msg::TimelineSelect,
                    Error::NoSource => Msg::TimelineNoSource,
                    Error::Ambiguous => Msg::TimelineChanged,
                };
                return self.notify(Notice::Warning(message), None);
            }
        };
        let Some(target) = timeline::show(self.mtm, series) else { return };
        // The index and window can change independently during the modal.
        // As in Timeline::new, an alias in either section makes a path ambiguous.
        let unique_target = |items: &[HistoryItem]| {
            let mut matches = items.iter().filter(|row| row.path == target.path);
            matches.next() == Some(&target) && matches.next().is_none()
        };
        let current = {
            let h = self.history.borrow();
            if h.window.is_none() || h.generation.load(Ordering::SeqCst) != generation || h.ocr_open_request != serial {
                return;
            }
            let state = h.index.try_lock();
            match &state {
                Ok(state) => {
                    state.index.as_ref().is_some_and(|index| unique_target(&index.items)) && unique_target(&h.snapshot)
                }
                Err(_) => {
                    drop(state);
                    drop(h);
                    return self.notify(Notice::Warning(Msg::HistoryOcrReplaceBusy), None);
                }
            }
        };
        if !current || target.check_source().is_err() {
            return self.notify(Notice::Warning(Msg::TimelineChanged), None);
        }
        // This is a direct jump to a moment. Use the regular editor path
        // even when a search term is active in the underlying grid.
        self.history_reopen(&target.path, None);
    }

    fn history_locate_ocr(self: &Rc<Self>, request: history::ocr_hits::Request) {
        let (generation, serial) = {
            let mut h = self.history.borrow_mut();
            if h.window.is_none() {
                return;
            }
            h.ocr_open_request += 1;
            (h.generation.load(Ordering::SeqCst), h.ocr_open_request)
        };
        user_initiated().exec_async(move || {
            let item = request.source();
            let preview = objc2::rc::autoreleasepool(|_| {
                item.check_source().ok()?;
                let image = full_image(&item.path, item.kind)?;
                let boxes = lumora_capture::ocr::recognize_boxes_sync(&image).ok()?;
                let (w, h) = lumora_capture::image::pixel_size(&image);
                let hits = request.locate(&boxes, w, h)?;
                Some((image, hits))
            });
            on_main(move |app| {
                let item = request.source();
                let current =
                    || app.history.borrow().ocr_open_request == serial && app.history_ocr_current(generation, item);
                if !current() {
                    return;
                }
                if let Some((image, hits)) = preview {
                    if let Err(reason) = item.check_source() {
                        return app.notify(Notice::Warning(reason), None);
                    }
                    if !lumora_ui::history_window::ocr_hits::show(app.mtm, &image, hits) || !current() {
                        return;
                    }
                }
                // Missing coordinates, changed OCR text and Vision failures
                // keep the standard whole-image / linked-document route.
                app.history_reopen(&item.path, None);
            });
        });
    }

    fn history_reopen(self: &Rc<Self>, path: &Path, template: Option<AnnotationTemplate>) {
        self.history.borrow_mut().ocr_open_request += 1;
        if !self.history_check_exists(path) {
            return;
        }
        let item = self.history_item(path);
        if template.is_some() && item.is_none() {
            self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
            return;
        }
        let kind = item.as_ref().map_or(ItemKind::Screenshot, |i| i.kind);
        if kind == ItemKind::Recording {
            if template.is_some() {
                self.notify(Notice::Warning(Msg::HistoryAnnotateRecording), None);
                return;
            }
            lumora_ui::quick_access::open_file(path);
            return;
        }
        // The editable document wins: every annotation stays editable.
        // An explicit single-use preset takes priority over the saved batch style.
        let template = template.or_else(|| item.as_ref().and_then(|i| i.annotation_template));
        if let Some(doc) = item.as_ref().and_then(|i| i.editable_document()).filter(|d| d.exists()) {
            self.open_document(doc, template);
            return;
        }
        self.open_image_in_editor(path.to_path_buf(), template);
    }

    /// Open a plain PNG (no `.lumora`) in the editor; saving writes the PNG
    /// back (and a `.lumora` beside it when that setting is on).
    fn open_image_in_editor(self: &Rc<Self>, path: PathBuf, template: Option<AnnotationTemplate>) {
        let open = self.captures.borrow().iter().find_map(|(id, r)| (r.file == path && !r.video).then_some(*id));
        if let Some(id) = open.filter(|id| self.editors.borrow().contains_key(id)) {
            return self.open_editor_with_template(id, template);
        }
        user_initiated().exec_async(move || {
            let history_file = history::SourceFile::of(&path);
            let loaded = lumora_capture::image::read_file(&path);
            on_main(move |app| {
                let Some((image, scale)) = loaded else {
                    app.document_error(&path, tr(Msg::ErrDocumentImage));
                    return;
                };
                let (w, h) = lumora_capture::image::pixel_size(&image);
                let id = app.next_id();
                app.captures.borrow_mut().insert(
                    id,
                    CaptureRecord {
                        source: None,
                        image: Some(image.clone()),
                        scale,
                        frame: lumora_core::geometry::Rect::new(0.0, 0.0, w as f64 / scale, h as f64 / scale),
                        file: path,
                        temp: false,
                        video: false,
                        editable: Some(Editable { history_file, ..Editable::new(image, scale) }),
                    },
                );
                app.open_editor_with_template(id, template);
            });
        });
    }

    /// Check on the main thread just before writing. A newer request can
    /// still be in flight even if the pasteboard hasn't changed yet.
    fn history_copy_guard(&self) -> impl Fn(&App) -> bool + Send + 'static {
        self.history_copy_guard_at(lumora_capture::clipboard::change_count())
    }

    fn history_copy_guard_at(&self, clipboard: isize) -> impl Fn(&App) -> bool + Send + 'static {
        // Even an empty selection or empty filter supersedes a pending copy.
        let request = {
            let mut h = self.history.borrow_mut();
            h.copy_request += 1;
            h.copy_request
        };
        move |app| {
            app.history.borrow().copy_request == request
                && !app.pending_history_copy_or_close()
                && lumora_capture::clipboard::change_count() == clipboard
        }
    }

    fn history_copy_text(self: &Rc<Self>, path: &Path, clipboard: isize) {
        fn deliver(
            app: &Rc<App>,
            item: HistoryItem,
            result: Result<String, Msg>,
            can_copy: impl Fn(&App) -> bool + Send + 'static,
        ) {
            if !can_copy(app) {
                return;
            }
            // An editor write may have committed before its window callback.
            // Check the index itself, never waiting for a save on the main thread.
            let shared = app.history.borrow().index.clone();
            let current = {
                let guard = match shared.try_lock() {
                    Ok(guard) => guard,
                    Err(std::sync::TryLockError::Poisoned(err)) => err.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => {
                        let shared = shared.clone();
                        user_initiated().exec_async(move || {
                            drop(shared.lock().unwrap_or_else(|p| p.into_inner()));
                            on_main(move |app| deliver(app, item, result, can_copy));
                        });
                        return;
                    }
                };
                guard.index.as_ref().is_some_and(|idx| idx.matches_text_copy(&item, result.as_deref().ok()))
            };
            // A removed row may have no pending window update. Refresh it
            // through the same error path as a changed file on disk.
            let result = if current { result } else { Err(Msg::HistoryTextChanged) };
            match result {
                Ok(text) => app.history_copy_plain_text(&text, Msg::ToastTextCopied, can_copy),
                Err(msg) => {
                    app.notify(Notice::Warning(msg), None);
                    if matches!(msg, Msg::HistoryMissingFile | Msg::HistoryTextChanged) {
                        app.refresh_history();
                    }
                }
            }
        }

        let can_copy = self.history_copy_guard_at(clipboard);
        let Some(item) = self.history_item(path) else {
            self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
            return;
        };
        if item.kind == ItemKind::Recording {
            self.notify(Notice::Warning(Msg::ToastNoText), None);
            return;
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        user_initiated().exec_async(move || {
            let result = item.text_for_copy(|| {
                objc2::rc::autoreleasepool(|_| {
                    let image = full_image(&item.path, item.kind)?;
                    lumora_capture::ocr::recognize_sync(&image).ok()
                })
            });
            let snapshot = result.as_ref().ok().and_then(|text| {
                if item.ocr_text.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                    return None;
                }
                let (items, revision) = with_index(&shared, &index_path, |idx, _| {
                    let changed = idx.cache_copy_text(&item, text);
                    (changed.then(|| idx.items.clone()), changed)
                });
                items.map(|items| (items, revision))
            });
            on_main(move |app| {
                if let Some(snapshot) = snapshot.filter(|_| app.history_open()) {
                    app.history_loaded(snapshot);
                }
                deliver(app, item, result, can_copy);
            });
        });
    }

    fn history_copy(self: &Rc<Self>, path: &Path) {
        let can_copy = self.history_copy_guard();
        if !self.history_check_exists(path) {
            return;
        }
        let kind = self.history_item(path).map_or(ItemKind::Screenshot, |i| i.kind);
        if kind == ItemKind::Recording {
            lumora_capture::clipboard::copy_file(path);
            self.notify(Notice::Success(Msg::ToastCopied), None);
            return;
        }
        let path = path.to_path_buf();
        user_initiated().exec_async(move || {
            // A screenshot's PNG as it is on disk; an orphaned document's
            // original capture.
            let png = match kind {
                ItemKind::Document => lumora_doc::read(&path).ok().map(|d| (d.png, None)),
                _ => std::fs::read(&path).ok().map(|b| (b, Some(path.clone()))),
            };
            on_main(move |app| {
                if !can_copy(app) {
                    return;
                }
                match png {
                    Some((bytes, file)) => {
                        lumora_capture::clipboard::copy_png(&bytes, file.as_deref());
                        app.notify(Notice::Success(Msg::ToastCopied), None);
                    }
                    None => app.notify(Notice::Warning(Msg::HistoryMissingFile), None),
                }
            });
        });
    }

    fn history_delete(self: &Rc<Self>, path: &Path) {
        let snapshot = self.history.borrow().snapshot.clone();
        let Some(item) = history::find_primary(&snapshot, path) else { return };
        let confirmed = lumora_ui::util::confirm_alert(
            self.mtm,
            &trf(Msg::HistoryDeleteTitle, &[&item.file_name()]),
            tr(Msg::HistoryDeleteDetail),
            tr(Msg::HistoryMoveToTrash),
            tr(Msg::HistoryCancel),
        );
        if !confirmed {
            return;
        }
        self.history_trash([item]);
    }

    fn history_delete_many(self: &Rc<Self>, paths: Vec<PathBuf>) {
        // Keep the confirmed rows alive without holding a RefCell borrow
        // across the modal alert, which can dispatch another snapshot.
        let snapshot = self.history.borrow().snapshot.clone();
        let mut items = history::selected_for_trash(&snapshot, &paths);
        let before = items.len();
        items.retain(|item| item.path.exists());
        if items.len() != before {
            self.notify(Notice::Warning(Msg::HistoryMissingFile), None);
            self.refresh_history();
        }
        if items.is_empty() {
            return;
        }
        let n = items.len();
        let confirmed = lumora_ui::util::confirm_alert(
            self.mtm,
            &trf(Msg::HistoryBatchDeleteTitle, &[&n]),
            tr(Msg::HistoryBatchDeleteDetail),
            tr(Msg::HistoryMoveToTrash),
            tr(Msg::HistoryCancel),
        );
        if confirmed {
            self.history_trash(items);
        }
    }

    /// Trash each item's files (on main: `NSFileManager` is quick for local
    /// files), forget them, and refresh.
    fn history_trash<'a>(self: &Rc<Self>, items: impl IntoIterator<Item = &'a HistoryItem>) {
        use trash::FileMove;

        let batch = trash::run(items, |file| match file.try_exists() {
            Ok(false) => FileMove::Missing,
            Ok(true) if system::move_to_trash(file) => FileMove::Moved,
            _ => {
                log::warn!("could not move a history file to the Trash");
                FileMove::Failed
            }
        });
        self.history_trash_feedback(&batch);
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            with_index(&shared, &index_path, |idx, _| ((), idx.remove_many(&batch.gone)));
            on_main(|app| app.refresh_history());
        });
    }

    fn history_trash_feedback(&self, batch: &trash::Batch) {
        if let Some(name) = &batch.first_failure {
            let detail = if batch.moved_any {
                trf(Msg::HistoryTrashPartialDetail, &[name])
            } else {
                trf(Msg::HistoryTrashFailedDetail, &[name])
            };
            self.notify(Notice::Error(Msg::HistoryTrashFailed), Some(detail));
        }
    }
}

#[cfg(test)]
mod ocr_export_tests {
    use super::HistoryState;

    #[test]
    fn repeated_actions_queue_one_write_and_stale_completions_cannot_unlock_the_next() {
        let mut history = HistoryState::default();
        let queued: Vec<_> = (0..3).filter_map(|_| history.begin_ocr_export()).collect();
        assert_eq!(queued.len(), 1);
        assert!(history.finish_ocr_export(queued[0]));
        let next = history.begin_ocr_export().unwrap();
        assert!(!history.finish_ocr_export(queued[0]));
        assert!(history.begin_ocr_export().is_none());
        assert!(history.finish_ocr_export(next));
        assert!(!history.finish_ocr_export(next));
    }

    #[test]
    fn closing_history_suppresses_feedback_but_waits_for_the_writer() {
        let mut history = HistoryState::default();
        let request = history.begin_ocr_export().unwrap();
        history.close_window();
        assert!(history.begin_ocr_export().is_none());
        assert!(!history.finish_ocr_export(request));
        assert!(history.begin_ocr_export().is_some());
    }
}
