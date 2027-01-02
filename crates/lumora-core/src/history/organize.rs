//! Confirmed removal of all tags from checked captures in the active view.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{HistoryIndex, HistoryItem, HistorySearch, ItemKind, SourceFile};

/// Freeze only the fields needed to recognize confirmed rows on the writer
/// queue. OCR backfill and favorite changes do not invalidate a tag edit.
#[derive(Clone, PartialEq, Eq)]
struct TaggedCapture {
    kind: ItemKind,
    identity: Option<SourceFile>,
    created: u64,
    modified: u64,
    size: u64,
    tags: BTreeSet<String>,
}

impl TaggedCapture {
    fn unchanged(&self, item: &HistoryItem) -> bool {
        self.kind == item.kind
            && self.identity == item.file_identity
            && self.created == item.created_at
            && self.modified == item.modified_at
            && self.size == item.size_bytes
            && self.tags == item.tags
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CheckedTagRemoval(HashMap<PathBuf, Vec<TaggedCapture>>);

impl std::fmt::Debug for CheckedTagRemoval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckedTagRemoval").field("count", &self.item_count()).finish_non_exhaustive()
    }
}

impl CheckedTagRemoval {
    pub fn item_count(&self) -> usize {
        self.0.len()
    }
}

impl HistorySearch {
    pub fn checked_tag_removal(&self) -> CheckedTagRemoval {
        let mut targets = HashMap::<_, Vec<_>>::new();
        for item in self.iter().filter(|i| !i.tags.is_empty() && self.selected().contains(&i.path)) {
            targets.entry(item.path.clone()).or_default().push(TaggedCapture {
                kind: item.kind,
                identity: item.file_identity,
                created: item.created_at,
                modified: item.modified_at,
                size: item.size_bytes,
                tags: item.tags.clone(),
            });
        }
        CheckedTagRemoval(targets)
    }
}

impl HistoryIndex {
    /// One atomic save. A newer edit, replacement or hidden alias cannot
    /// inherit approval just because its path was in the original selection.
    pub fn clear_checked_tags(&mut self, index_path: &Path, targets: &CheckedTagRemoval) -> std::io::Result<usize> {
        let mut changed = HashSet::new();
        let mut previous = Vec::new();
        for (index, item) in self.items.iter_mut().enumerate() {
            let Some((path, versions)) = targets.0.get_key_value(&item.path) else { continue };
            if versions.iter().any(|v| v.unchanged(item)) {
                previous.push((index, std::mem::take(&mut item.tags)));
                changed.insert(path);
            }
        }
        if previous.is_empty() {
            return Ok(0);
        }
        if let Err(error) = self.save(index_path) {
            for (index, tags) in previous {
                self.items[index].tags = tags;
            }
            return Err(error);
        }
        Ok(changed.len())
    }
}
