//! Session-only FIFO for exporting saved captures from History. The owner
//! drives one batch at a time. Only the batch moves to the I/O queue.
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::history::{classify, find_primary, FileClass, HistoryItem, ItemKind, SourceFile};
#[cfg(unix)]
use crate::history::{export_probe, ExportProbe, EXPORT_FOLDER_MIN};

mod copy;
pub(crate) use copy::{stage, Staging};
mod package;
pub(crate) use package::write_notes;
pub use package::{PackageError, PackageReport, ScreenshotPackage};
#[cfg(test)]
mod tests;

/// Snapshot only the selected primary file and its manifest fields. A retry
/// must describe the same revision, even after History closes or changes.
#[derive(Clone, PartialEq, Eq)]
pub struct ExportSource {
    path: PathBuf,
    size: u64,
    modified: u64,
    identity: Option<SourceFile>,
    created_at: u64,
    tags: Vec<String>,
    ocr_text: Option<String>,
}

impl std::fmt::Debug for ExportSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportSource")
            .field("size", &self.size)
            .field("modified", &self.modified)
            .finish_non_exhaustive()
    }
}

/// Only the final basename goes into the JSON, never the local source path.
#[derive(serde::Serialize)]
struct ManifestEntry {
    file_name: String,
    created_at: u64,
    tags: Vec<String>,
    ocr_text: Option<String>,
}

/// One outcome per batch with at least one completed copy. Manifest errors
/// are separate from file counts so Retry Failed never duplicates a copy.
#[derive(Debug, PartialEq, Eq)]
pub enum ManifestOutcome {
    Saved(PathBuf),
    /// The destination folder where the manifest could not be saved.
    Failed(PathBuf),
    Cancelled,
}

impl ExportSource {
    pub fn from_item(item: &HistoryItem) -> Option<Self> {
        Self::snapshot(item, None, classify(&item.path))
    }

    fn snapshot(item: &HistoryItem, selected: Option<PathBuf>, class: Option<FileClass>) -> Option<Self> {
        match (item.kind, class?) {
            (ItemKind::Screenshot, FileClass::Image) | (ItemKind::Recording, FileClass::Movie) => {
                // Path equality ignores some separators and dot components.
                // Preserve the exact spelling from the first history row.
                let path = selected
                    .filter(|path| path.as_os_str() == item.path.as_os_str())
                    .unwrap_or_else(|| item.path.clone());
                Some(Self {
                    path,
                    size: item.size_bytes,
                    modified: item.modified_at,
                    identity: item.file_identity,
                    created_at: item.created_at,
                    tags: item.tags.iter().cloned().collect(),
                    ocr_text: item.ocr_text.clone(),
                })
            }
            _ => None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

// Crowded directory keys can defeat the index even when the filename is
// constant. Require a literal final component, including its separator.
#[cfg(unix)]
fn common_file_class(selected: &HashSet<PathBuf>) -> Option<FileClass> {
    let mut paths = selected.iter();
    let first = paths.next()?;
    let bytes = first.as_os_str().as_encoded_bytes();
    let suffix = &bytes[bytes.iter().rposition(|&b| b == b'/')?..];
    if matches!(suffix, b"/" | b"/." | b"/..") {
        return None;
    }
    let class = classify(first)?;
    paths.all(|p| p.as_os_str().as_encoded_bytes().ends_with(suffix)).then_some(class)
}

/// Resolve a selection once in history order, including rows beyond the
/// first page. Removing matches handles duplicate index rows as well.
pub fn selected_sources(items: &[HistoryItem], mut selected: HashSet<PathBuf>) -> Vec<ExportSource> {
    let mut sources = Vec::with_capacity(selected.len().min(items.len()));
    // A single selection needs only the first matching row, even when
    // that row is ineligible. Avoid hashing every path in the history.
    if selected.len() == 1 {
        let path = selected.into_iter().next().unwrap();
        if let Some(item) = find_primary(items, &path) {
            sources.extend(ExportSource::snapshot(item, Some(path), classify(&item.path)));
        }
        return sources;
    }
    let mut rows = items.iter();
    #[cfg(unix)]
    let mut common = None;
    #[cfg(not(unix))]
    let common: Option<FileClass> = None;
    #[cfg(unix)]
    let mut try_index = selected.len() <= items.len();
    while !selected.is_empty() {
        let Some(item) = rows.next() else { break };
        if let Some(path) = selected.take(&item.path) {
            let class = common.or_else(|| classify(&item.path));
            if let Some(source) = ExportSource::snapshot(item, Some(path), class) {
                sources.push(source);
            }
            // Keep small prefixes on the direct scan. For large selections
            // even a full prefix can amortize the folder index.
            #[cfg(unix)]
            if selected.len() < EXPORT_FOLDER_MIN {
                continue;
            }
        }
        #[cfg(unix)]
        if try_index {
            try_index = false;
            if selected.len() == 1 {
                continue;
            }
            let probe = if selected.len() > rows.len() / 4 { export_probe(&selected) } else { ExportProbe::Index };
            if let Some(hits) = crate::history::drain_indexed_primary(rows.as_slice(), &mut selected, probe) {
                sources.extend(hits.filter_map(|(row, path, class)| ExportSource::snapshot(row, Some(path), class)));
                break;
            }
            if probe != ExportProbe::Index && selected.len() >= EXPORT_FOLDER_MIN {
                common = common_file_class(&selected);
            }
        }
    }
    sources
}

/// A compact reason for each retryable job. Paths and OS messages stay
/// out of progress notifications and logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFailure {
    Source,
    Destination,
}

#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    processed: AtomicUsize,
}

#[derive(Default)]
pub struct ExportQueue {
    waiting: VecDeque<(PathBuf, Vec<ExportSource>)>,
    active: Option<Arc<Progress>>,
    copier: Option<copy::Copier>,
    total: usize,
    saved: usize,
    cancelled: usize,
    failed: Vec<(ExportSource, ExportFailure)>,
    manifests: Vec<ManifestOutcome>,
    last_output: Option<PathBuf>,
}

pub struct ExportBatch {
    sources: Vec<ExportSource>,
    progress: Arc<Progress>,
    copier: copy::Copier,
}

pub struct BatchResult {
    progress: Arc<Progress>,
    copier: copy::Copier,
    saved: usize,
    cancelled: usize,
    failed: Vec<(ExportSource, ExportFailure)>,
    manifest: Option<ManifestOutcome>,
    last_output: Option<PathBuf>,
}

impl ExportQueue {
    /// A new run replaces the previous summary only after a real enqueue.
    pub fn enqueue(&mut self, folder: PathBuf, sources: Vec<ExportSource>) {
        if sources.is_empty() {
            return;
        }
        if self.is_idle() {
            let copier = self.copier.take();
            *self = Self::default();
            self.copier = copier;
        }
        self.total += sources.len();
        self.waiting.push_back((folder, sources));
    }

    pub fn is_idle(&self) -> bool {
        self.active.is_none() && self.waiting.is_empty()
    }

    /// Finished (including failed and cancelled), total. Final counts and
    /// retry sources are available once the worker has returned its result.
    pub fn progress(&self) -> (usize, usize) {
        let current = self.active.as_ref().map_or(0, |p| p.processed.load(Ordering::Relaxed));
        (self.saved + self.failed.len() + self.cancelled + current, self.total)
    }

    pub fn saved(&self) -> usize {
        self.saved
    }

    pub fn cancelled(&self) -> usize {
        self.cancelled
    }

    pub fn failed(&self) -> &[(ExportSource, ExportFailure)] {
        &self.failed
    }

    pub fn manifests(&self) -> &[ManifestOutcome] {
        &self.manifests
    }

    pub fn last_output(&self) -> Option<&Path> {
        self.last_output.as_deref()
    }

    /// Drop waiting work and ask the worker to stop before publishing the
    /// next file. Requests added afterwards get their own cancellation flag.
    pub fn cancel_remaining(&mut self) {
        if let Some(active) = &self.active {
            active.cancel.store(true, Ordering::Relaxed);
        }
        self.cancelled += self.waiting.drain(..).map(|(_, sources)| sources.len()).sum::<usize>();
    }

    pub fn start_next(&mut self) -> Option<ExportBatch> {
        if self.active.is_some() {
            return None;
        }
        let (folder, sources) = self.waiting.pop_front()?;
        let progress = Arc::new(Progress::default());
        let mut copier = self.copier.take().unwrap_or_else(|| copy::Copier::new(folder.clone()));
        copier.use_folder(folder);
        self.active = Some(progress.clone());
        Some(ExportBatch { sources, progress, copier })
    }

    /// A result from another queue must never release this worker's slot.
    pub fn finish(&mut self, result: BatchResult) {
        if !self.active.as_ref().is_some_and(|p| Arc::ptr_eq(p, &result.progress)) {
            return;
        }
        self.active = None;
        self.copier = Some(result.copier);
        self.saved += result.saved;
        self.cancelled += result.cancelled;
        self.failed.extend(result.failed);
        self.manifests.extend(result.manifest);
        if result.last_output.is_some() {
            self.last_output = result.last_output;
        }
    }
}

impl ExportBatch {
    /// Run off the UI thread. A failed source never blocks later items.
    pub fn run(self, mut on_item: impl FnMut()) -> BatchResult {
        let Self { sources, progress, copier } = self;
        let mut result = BatchResult {
            progress,
            copier,
            saved: 0,
            failed: Vec::new(),
            cancelled: 0,
            manifest: None,
            last_output: None,
        };
        let mut entries = Vec::with_capacity(sources.len());
        let mut remaining = sources.into_iter();
        let cancelled = || result.progress.cancel.load(Ordering::Relaxed);
        while let Some(source) = remaining.next() {
            match result.copier.publish(&source, cancelled) {
                Ok(Some(path)) => {
                    // Copier only publishes UTF-8 names with a known extension.
                    entries.push(ManifestEntry {
                        file_name: path
                            .file_name()
                            .expect("published capture has a name")
                            .to_string_lossy()
                            .into_owned(),
                        created_at: source.created_at,
                        tags: source.tags,
                        ocr_text: source.ocr_text,
                    });
                    result.last_output = Some(path);
                }
                Ok(None) => {
                    result.cancelled = remaining.len() + 1;
                    break;
                }
                Err(reason) => result.failed.push((source, reason)),
            }
            result.progress.processed.fetch_add(1, Ordering::Relaxed);
            on_item();
        }
        result.saved = entries.len();
        if !entries.is_empty() {
            result.manifest = Some(result.copier.publish_manifest(&entries, cancelled));
        }
        result
    }
}
