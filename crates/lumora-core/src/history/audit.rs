//! A scan is read-only. Each reviewed queue step publishes one checked
//! index edit. No PNG or editable document is moved or rewritten.
use super::{classify, duplicates, integrity, regular_file_identity, FileClass, HistoryItem, ItemKind, SourceFile};
use crate::lumora_doc::doc_path_for;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

mod edit;
pub use edit::{Error, Receipt};

#[cfg(test)]
mod tests;

pub const LARGE_MIB: u64 = 10;
pub const LARGE_BYTES: u64 = LARGE_MIB * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Broken,
    Untagged,
    Duplicate,
    Large,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Broken, Self::Untagged, Self::Duplicate, Self::Large];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ForgetMissing,
    UnlinkDocument,
    AddTag,
    Archive,
    /// Inaccessible or ambiguous references cannot establish a safe edit.
    Unavailable,
    Protected,
}

impl Action {
    pub fn selectable(self) -> bool {
        !matches!(self, Self::Unavailable | Self::Protected)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum File {
    Regular(SourceFile),
    Missing,
    Unknown,
}

impl File {
    fn observe(path: &Path) -> Self {
        if let Some(id) = regular_file_identity(path) {
            Self::Regular(id)
        } else if integrity::missing(path) {
            Self::Missing
        } else {
            Self::Unknown
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Files {
    png: File,
    document: File,
}

impl Files {
    fn read(row: &HistoryItem) -> Self {
        Self { png: File::observe(&row.path), document: File::observe(&doc_path_for(&row.path)) }
    }

    fn problem(self, row: &HistoryItem) -> Option<Action> {
        if row.document.as_ref().is_some_and(|p| *p != doc_path_for(&row.path)) {
            return Some(Action::Unavailable);
        }
        match (self.png, self.document) {
            (File::Missing, File::Missing) if !row.favorite => Some(Action::ForgetMissing),
            // An indexed empty PNG still has a matching file identity. It is
            // neither a usable screenshot nor evidence that the file is absent.
            (File::Regular(id), doc) if id.len > 0 && row.file_identity == Some(id) => {
                match (row.document.is_some(), doc) {
                    (true, File::Missing) => Some(Action::UnlinkDocument),
                    (false, File::Missing) | (true, File::Regular(_)) => None,
                    _ => Some(Action::Unavailable),
                }
            }
            _ => Some(Action::Unavailable),
        }
    }
}

#[derive(Clone)]
pub struct Issue {
    row: Arc<HistoryItem>,
    files: Files,
    kind: Kind,
    action: Action,
    keeper: Option<Arc<HistoryItem>>,
    queued: bool,
}

impl Issue {
    pub fn item(&self) -> &HistoryItem {
        &self.row
    }

    pub fn keeper(&self) -> Option<&HistoryItem> {
        self.keeper.as_deref()
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn action(&self) -> Action {
        self.action
    }

    pub fn queued(&self) -> bool {
        self.queued
    }

    pub fn size(&self) -> Option<u64> {
        match self.files.png {
            File::Regular(file) => Some(file.len),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Report {
    pub scanned: usize,
    pub duplicate_sets: usize,
    pub large_bytes: u64,
    counts: [usize; 4],
    rows: Vec<Issue>,
}

impl Report {
    pub const PAGE: usize = 6;

    /// Work from the full active snapshot, even when the grid is filtered.
    /// One keeper per exact group is protected from all archive actions.
    pub fn scan(items: &[HistoryItem]) -> Self {
        let mut report = Self::default();
        let mut keepers = HashMap::new();
        let mut protected = HashSet::new();
        for group in duplicates::exact_buckets(items).into_iter().filter(|g| g.members().len() > 1) {
            let keeper = group
                .members()
                .iter()
                .min_by(|a, b| {
                    let (a, b) = (a.item(), b.item());
                    b.favorite
                        .cmp(&a.favorite)
                        .then_with(|| a.tags.is_empty().cmp(&b.tags.is_empty()))
                        .then_with(|| a.cmp_newest_first(b))
                })
                .unwrap();
            let keep = Arc::new(keeper.item().clone());
            protected.insert(keep.path.clone());
            for member in group.members().iter().filter(|m| m.item().path != keep.path) {
                keepers.insert(member.item().path.clone(), keep.clone());
            }
            report.duplicate_sets += 1;
        }

        let mut owners = HashSet::new();
        let mut ambiguous = HashSet::new();
        for path in items.iter().flat_map(|row| std::iter::once(&row.path).chain(&row.document)) {
            if !owners.insert(path) {
                ambiguous.insert(path);
            }
        }
        for row in items.iter().filter(|r| r.kind == ItemKind::Screenshot && !r.archived) {
            report.scanned += 1;
            let files = Files::read(row);
            let mut shared = None;
            let mut add = |kind: Kind, action, keeper| {
                let row = shared.get_or_insert_with(|| Arc::new(row.clone())).clone();
                report.counts[kind as usize] += 1;
                report.rows.push(Issue { row, files, kind, action, keeper, queued: false });
            };
            if classify(&row.path) != Some(FileClass::Image)
                || ambiguous.contains(&row.path)
                || row.document.as_ref().is_some_and(|d| ambiguous.contains(d))
            {
                add(Kind::Broken, Action::Unavailable, None);
                continue;
            }
            if let Some(action) = files.problem(row) {
                add(Kind::Broken, action, None);
                if action != Action::UnlinkDocument {
                    continue;
                }
            }
            if row.tags.is_empty() {
                add(Kind::Untagged, Action::AddTag, None);
            }
            let archive =
                if row.favorite || protected.contains(&row.path) { Action::Protected } else { Action::Archive };
            if let Some(keep) = keepers.remove(&row.path) {
                add(Kind::Duplicate, archive, Some(keep));
            }
            if let File::Regular(id) = files.png {
                if id.len >= LARGE_BYTES {
                    report.large_bytes = report.large_bytes.saturating_add(id.len);
                    add(Kind::Large, archive, None);
                }
            }
        }
        report.rows.sort_by_key(|issue| issue.kind as usize);
        report
    }

    pub fn rows(&self) -> &[Issue] {
        &self.rows
    }

    pub fn count(&self, kind: Kind) -> usize {
        self.counts[kind as usize]
    }

    pub fn set_queued(&mut self, index: usize, checked: bool) {
        if let Some(row) = self.rows.get_mut(index) {
            row.queued = checked && row.action.selectable();
        }
    }

    /// A duplicate may also be large. Keep the stronger duplicate check
    /// when both archive boxes were selected for the same PNG.
    fn selected(&self) -> impl Iterator<Item = &Issue> {
        let mut archived = HashSet::new();
        self.rows.iter().filter(move |r| r.queued && (r.action != Action::Archive || archived.insert(&r.row.path)))
    }

    pub fn queued_count(&self) -> usize {
        self.selected().count()
    }

    pub fn queue(&self) -> Queue {
        Queue { pending: self.selected().cloned().collect(), applied: 0, skipped: 0 }
    }
}

pub struct Queue {
    pending: VecDeque<Issue>,
    applied: usize,
    skipped: usize,
}

impl Queue {
    pub fn next_issue(&self) -> Option<&Issue> {
        self.pending.front()
    }

    pub fn remaining(&self) -> usize {
        self.pending.len()
    }

    pub fn applied(&self) -> usize {
        self.applied
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn skip(&mut self) {
        if self.pending.pop_front().is_some() {
            self.skipped += 1;
        }
    }
}
