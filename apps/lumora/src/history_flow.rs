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
use lumora_core::history::{self, FileClass, FileMeta, HistoryIndex, HistoryItem, ItemKind, NameMatcher, OcrPatch};
use lumora_core::i18n::{language, tr, trf, Msg};
use lumora_core::lumora_doc;
use lumora_ui::events::{HistoryAction, ThumbRequest};
use lumora_ui::history_window::{HistoryThumbnails, HistoryWindow};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;

use crate::app::{on_main, App, CaptureRecord, Editable, Notice};
use crate::system;

mod trash;

/// Images OCR'd per backfill batch before the window is updated.
const OCR_BATCH: usize = 12;

/// Revisions are local to this process and advance under the index lock,
/// including for writes that don't immediately update the window.
#[derive(Default)]
struct VersionedIndex {
    index: Option<HistoryIndex>,
    revision: u64,
}

type SharedIndex = Arc<Mutex<VersionedIndex>>;

impl VersionedIndex {
    /// Called under the same lock as scans and OCR. Unlike a cache update,
    /// a favorite must reach disk before its revision becomes visible.
    fn save_favorite(
        &mut self,
        index_path: &Path,
        path: &Path,
        favorite: bool,
    ) -> std::io::Result<(Vec<HistoryItem>, u64)> {
        // A tile can only exist after the first index load.
        let index = self.index.as_mut().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        if index.save_favorite(index_path, path, favorite)? {
            self.revision += 1;
        }
        Ok((index.items.clone(), self.revision))
    }

    fn save_favorites(
        &mut self,
        index_path: &Path,
        paths: &[PathBuf],
        favorite: bool,
    ) -> std::io::Result<(Vec<HistoryItem>, u64)> {
        let index = self.index.as_mut().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        if index.save_favorites(index_path, paths, favorite)? {
            self.revision += 1;
        }
        Ok((index.items.clone(), self.revision))
    }
}

enum OcrUpdate {
    Patch(OcrPatch),
    Full(Vec<HistoryItem>),
}

#[derive(Default)]
pub struct HistoryState {
    window: Option<HistoryWindow>,
    /// What the window shows (newest first).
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
    refresh_running: bool,
    refresh_again: bool,
}

fn utility() -> dispatch2::DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::Utility))
}

fn user_initiated() -> dispatch2::DispatchRetained<DispatchQueue> {
    DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(DispatchQoS::UserInitiated))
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

    /// Status menu / ⌥⇧H: open (or bring forward) the history window.
    pub fn show_history(self: &Rc<Self>) {
        if let Some(w) = self.history.borrow().window.as_ref() {
            w.focus();
            return;
        }
        let cache = self.history.borrow().thumbs.clone();
        let window = HistoryWindow::show_with_cache(self.mtm, self.sink.clone(), cache);
        self.history.borrow_mut().window = Some(window);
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
            let snapshot = with_index(&shared, &path, |idx, _| {
                let mut changed = false;
                for (p, (w, h)) in &dims {
                    changed |= idx.set_dimensions(p, *w, *h);
                }
                (idx.items.clone(), changed)
            });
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
                }
            });
        });
    }

    /// Workers can enqueue their callbacks in a different order from
    /// their writes. Never replace a newer snapshot with an older one.
    fn history_loaded(self: &Rc<Self>, (items, revision): (Vec<HistoryItem>, u64)) {
        {
            let mut h = self.history.borrow_mut();
            if revision < h.snapshot_revision {
                return;
            }
            h.snapshot = Rc::new(items);
            h.snapshot_revision = revision;
        }
        self.show_history_snapshot();
    }

    fn show_history_snapshot(self: &Rc<Self>) {
        let retention = self.settings.borrow().history.retention;
        {
            let h = self.history.borrow();
            if let Some(w) = h.window.as_ref() {
                let expired = history::expired_count_sorted(&h.snapshot, system::unix_now(), retention);
                w.set_snapshot(h.snapshot.clone(), expired, retention.days().unwrap_or(0));
            }
        }
        self.continue_history_ocr();
    }

    /// Lumora wrote `path` (a capture, an editor save, a `.lumora`, a
    /// recording, or a capture moved out of the scratch folder): record it.
    pub fn history_note(self: &Rc<Self>, path: PathBuf) {
        if path.starts_with(system::temp_dir()) {
            return;
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            let Some(item) = item_for(&path) else { return };
            let snapshot = with_index(&shared, &index_path, |idx, _| {
                idx.upsert(item);
                (idx.items.clone(), true)
            });
            on_main(move |app| {
                if app.history.borrow().window.is_some() {
                    app.history_loaded(snapshot);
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
    pub fn history_note_ocr(&self, path: PathBuf, text: String) {
        if path.starts_with(system::temp_dir()) {
            return;
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            let (items, revision) = with_index(&shared, &index_path, |idx, _| {
                let changed = idx.set_ocr_text(&path, &text);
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
                    self.show_history_snapshot();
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
            HistoryAction::Closed => {
                let mut h = self.history.borrow_mut();
                h.copy_request += 1;
                h.generation.fetch_add(1, Ordering::SeqCst);
                let w = h.window.take();
                drop(h);
                drop(w);
            }
            HistoryAction::NeedThumbnails(reqs) => self.history_thumbnails(reqs),
            HistoryAction::Reopen(path) => self.history_reopen(&path),
            HistoryAction::Copy(path) => self.history_copy(&path),
            HistoryAction::CopyText(path) => self.history_copy_text(&path),
            HistoryAction::SetFavorite { path, favorite } => self.history_set_favorite(path, favorite),
            HistoryAction::SetFavorites { paths, favorite } => self.history_set_favorites(paths, favorite),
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
            HistoryAction::ExportMany(paths) => {
                let count = paths.len();
                let sources = lumora_core::export::selected_sources(&self.history.borrow().snapshot, paths);
                self.choose_export_folder(count - sources.len(), sources);
            }
            HistoryAction::ExportOcrMarkdown(paths) => self.history_export_ocr_markdown(paths),
            HistoryAction::DeleteMany(paths) => self.history_delete_many(paths),
            HistoryAction::Trim(path) => {
                if self.history_check_exists(&path) {
                    self.open_trim(path, false, None);
                }
            }
            HistoryAction::TrashExpired => self.history_trash_expired(),
        }
    }

    fn history_set_favorite(self: &Rc<Self>, path: PathBuf, favorite: bool) {
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        user_initiated().exec_async(move || {
            let result = shared.lock().unwrap_or_else(|p| p.into_inner()).save_favorite(&index_path, &path, favorite);
            on_main(move |app| match result {
                Ok(snapshot) if app.history_open() => app.history_loaded(snapshot),
                Ok(_) => {}
                Err(_) => app.notify(Notice::Error(Msg::HistoryFavoriteFailed), None),
            });
        });
    }

    fn history_set_favorites(self: &Rc<Self>, paths: Vec<PathBuf>, favorite: bool) {
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        user_initiated().exec_async(move || {
            let result = shared.lock().unwrap_or_else(|p| p.into_inner()).save_favorites(&index_path, &paths, favorite);
            on_main(move |app| match result {
                Ok(snapshot) if app.history_open() => app.history_loaded(snapshot),
                Ok(_) => {}
                Err(_) => app.notify(Notice::Error(Msg::HistoryFavoriteFailed), None),
            });
        });
    }

    fn history_export_ocr_markdown(self: &Rc<Self>, paths: HashSet<PathBuf>) {
        let snapshot = self.history.borrow().snapshot.clone();
        let Some(markdown) = history::ocr_markdown(&snapshot, &paths, language()) else {
            self.notify(Notice::Warning(Msg::HistoryOcrNone), None);
            return;
        };
        let dir = self.settings.borrow().save_folder(&self.home);
        let Some(path) = lumora_ui::util::choose_save_path(self.mtm, &dir, tr(Msg::HistoryOcrDefaultName), "md") else {
            return;
        };
        utility().exec_async(move || {
            let result = lumora_core::lumora_doc::write_atomic(&path, markdown.as_bytes());
            on_main(move |app| match result {
                Ok(()) => {
                    let name = path.file_name().map(|name| name.to_string_lossy().into_owned());
                    app.notify(Notice::Success(Msg::HistoryOcrExported), name);
                }
                Err(_) => app.notify(Notice::Error(Msg::HistoryOcrExportFailed), None),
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

    fn history_reopen(self: &Rc<Self>, path: &Path) {
        if !self.history_check_exists(path) {
            return;
        }
        let item = self.history_item(path);
        let kind = item.as_ref().map_or(ItemKind::Screenshot, |i| i.kind);
        if kind == ItemKind::Recording {
            lumora_ui::quick_access::open_file(path);
            return;
        }
        // The editable document wins: every annotation stays editable.
        if let Some(doc) = item.as_ref().and_then(|i| i.editable_document()).filter(|d| d.exists()) {
            self.open_documents(vec![doc.to_path_buf()]);
            return;
        }
        self.open_image_in_editor(path.to_path_buf());
    }

    /// Open a plain PNG (no `.lumora`) in the editor; saving writes the PNG
    /// back (and a `.lumora` beside it when that setting is on).
    fn open_image_in_editor(self: &Rc<Self>, path: PathBuf) {
        let open = self.captures.borrow().iter().find_map(|(id, r)| (r.file == path && !r.video).then_some(*id));
        if let Some(id) = open.filter(|id| self.editors.borrow().contains_key(id)) {
            return self.open_editor(id);
        }
        user_initiated().exec_async(move || {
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
                        image: Some(image.clone()),
                        scale,
                        frame: lumora_core::geometry::Rect::new(0.0, 0.0, w as f64 / scale, h as f64 / scale),
                        file: path,
                        temp: false,
                        video: false,
                        editable: Some(Editable::new(image, scale)),
                    },
                );
                app.open_editor(id);
            });
        });
    }

    /// Check on the main thread just before writing. A newer request can
    /// still be in flight even if the pasteboard hasn't changed yet.
    fn history_copy_guard(&self) -> impl Fn(&App) -> bool + Send + 'static {
        let request = {
            let mut h = self.history.borrow_mut();
            h.copy_request += 1;
            h.copy_request
        };
        let clipboard = lumora_capture::clipboard::change_count();
        move |app| {
            app.history.borrow().copy_request == request && lumora_capture::clipboard::change_count() == clipboard
        }
    }

    fn history_copy_text(self: &Rc<Self>, path: &Path) {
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
                Ok(text) if lumora_capture::clipboard::copy_text(&text) => {
                    app.notify(Notice::Success(Msg::ToastTextCopied), None);
                }
                Ok(_) => app.notify(Notice::Warning(Msg::TextCopyFailed), None),
                Err(msg) => {
                    app.notify(Notice::Warning(msg), None);
                    if matches!(msg, Msg::HistoryMissingFile | Msg::HistoryTextChanged) {
                        app.refresh_history();
                    }
                }
            }
        }

        let Some(item) = self.history_item(path) else { return };
        if item.kind == ItemKind::Recording {
            return;
        }
        let can_copy = self.history_copy_guard();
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

    fn history_trash_expired(self: &Rc<Self>) {
        let retention = self.settings.borrow().history.retention;
        let Some(days) = retention.days() else { return };
        let snapshot = self.history.borrow().snapshot.clone();
        let items = history::expired(&snapshot, system::unix_now(), retention);
        if items.is_empty() {
            return;
        }
        let n = items.len();
        let confirmed = lumora_ui::util::confirm_alert(
            self.mtm,
            &trf(Msg::HistoryRetentionConfirmTitle, &[&n, &days]),
            tr(Msg::HistoryRetentionConfirmDetail),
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
        if let Some(name) = batch.first_failure {
            let detail = if batch.moved_any {
                trf(Msg::HistoryTrashPartialDetail, &[&name])
            } else {
                trf(Msg::HistoryTrashFailedDetail, &[&name])
            };
            self.notify(Notice::Error(Msg::HistoryTrashFailed), Some(detail));
        }
        let shared = self.history.borrow().index.clone();
        let index_path = self.history_index_path();
        utility().exec_async(move || {
            with_index(&shared, &index_path, |idx, _| ((), idx.remove_many(&batch.gone)));
            on_main(|app| app.refresh_history());
        });
    }
}
