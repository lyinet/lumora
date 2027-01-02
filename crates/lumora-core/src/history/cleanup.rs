//! Retention is opt-in. A preview freezes the exact groups of files to move,
//! including recording sidecars, without reading image or document contents.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{expired_count_sorted, FileMeta, HistoryItem, HistorySettings, ItemKind};

impl HistorySettings {
    fn protected(self, item: &HistoryItem) -> bool {
        item.archived || (self.protect_favorites && item.favorite) || (self.protect_tagged && !item.tags.is_empty())
    }

    /// Count eligible rows in the history window without doing filesystem I/O.
    pub fn cleanup_count_sorted(self, items: &[HistoryItem], now: u64) -> usize {
        let old = expired_count_sorted(items, now, self.retention);
        items[items.len() - old..].iter().filter(|item| !self.protected(item)).count()
    }

    /// Use the whole index, independent of search, selection and sort order.
    /// Call off the UI thread. A missing primary or an unreadable file makes
    /// the preview unsafe to confirm, so ask for a refresh instead.
    pub fn cleanup_preview(self, items: &[HistoryItem], now: u64) -> io::Result<CleanupPreview> {
        let mut plan = CleanupPreview::default();
        let Some(cutoff) = self.retention.cutoff(now) else { return Ok(plan) };
        let eligible = |item: &HistoryItem| item.created_at < cutoff && !self.protected(item);
        if !items.iter().any(eligible) {
            return Ok(plan);
        }
        // Two movies with the same stem can share a transcript and tutorial.
        // A retained owner always wins, even if one movie is eligible.
        let retained: HashSet<_> = items.iter().filter(|i| !eligible(i)).flat_map(HistoryItem::files).collect();
        for item in items.iter().filter(|i| eligible(i)) {
            if retained.contains(&item.path) || plan.files.contains_key(&item.path) {
                continue;
            }
            let mut group = Vec::new();
            for file in item.files() {
                if retained.contains(&file) || plan.files.contains_key(&file) {
                    continue;
                }
                let meta = match fs::symlink_metadata(&file) {
                    Ok(meta) => meta,
                    Err(e) if file != item.path && e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                if file == item.path {
                    // The path may have been reused since the last scan.
                    let current = FileMeta::from_metadata(&meta).ok_or(io::ErrorKind::InvalidData)?;
                    if (current.len, current.modified) != (item.size_bytes, item.modified_at) {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                } else if meta.is_dir() {
                    // Never trash an unexpected directory in place of a sidecar.
                    if item.kind != ItemKind::Recording || file != crate::tutorial::image_dir(&item.path) {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    // A separately indexed capture inside this folder needs
                    // its own eligibility decision and must not be moved twice.
                    if items.iter().any(|row| row.path.starts_with(&file)) {
                        continue;
                    }
                }
                plan.measure(&file, &meta)?;
                group.push(file);
            }
            plan.groups.push(group);
        }
        Ok(plan)
    }
}

/// Compare file identity and metadata as well as counts and sizes. OCR and
/// other unrelated index updates need not invalidate a confirmation.
#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    bytes: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CleanupPreview {
    groups: Vec<Vec<PathBuf>>,
    files: BTreeMap<PathBuf, FileStamp>,
    bytes: u64,
}

impl CleanupPreview {
    /// Number of captures, not the number of associated files.
    pub fn count(&self) -> usize {
        self.groups.len()
    }

    /// Total logical bytes, including documents and tutorial images.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Only the paths checked in this preview, primary first in each group.
    pub fn into_file_groups(self) -> Vec<Vec<PathBuf>> {
        self.groups
    }

    fn measure(&mut self, path: &Path, meta: &fs::Metadata) -> io::Result<()> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        // symlink_metadata never follows a link out of a tutorial folder.
        if !meta.is_file() && !meta.is_dir() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let stamp = FileStamp {
            bytes: if meta.is_file() { meta.len() } else { 0 },
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino()),
        };
        self.bytes = self.bytes.saturating_add(stamp.bytes);
        self.files.insert(path.to_owned(), stamp);
        if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                let child = entry?.path();
                self.measure(&child, &fs::symlink_metadata(&child)?)?;
            }
        }
        Ok(())
    }
}
