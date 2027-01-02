//! Read-only history integrity reports and narrowly scoped safe repairs.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::{read_dimensions, scan_folder, FileMeta, HistoryIndex, NameMatcher, SourceFile};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IntegrityKind {
    MissingFile,
    OrphanIndex,
    OrphanFile,
    CorruptMetadata,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntegritySeverity {
    Safe,
    Dangerous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairAction {
    RemoveOrphanIndex { path: PathBuf, document: Option<PathBuf> },
    ClearMissingDocument { item_path: PathBuf, document: PathBuf, observed: SourceFile },
    RefreshMetadata { path: PathBuf, expected: Option<SourceFile>, observed: SourceFile },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityIssue {
    pub kind: IntegrityKind,
    pub severity: IntegritySeverity,
    pub path: PathBuf,
    pub detail: String,
    pub repair: Option<RepairAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityReport {
    pub indexed_items: usize,
    pub scanned_files: usize,
    pub issues: Vec<IntegrityIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityPlan {
    actions: Vec<RepairAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntegrityRepairReport {
    pub fixed: usize,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IntegrityError {
    #[error("history changed while the integrity report was open")]
    Changed,
    #[error("could not save repaired history metadata: {0}")]
    Write(String),
}

// An offline folder, broken symlink, directory or permission error does
// not establish that a file has been removed.
pub(super) fn missing(path: &Path) -> bool {
    path.parent().is_some_and(Path::is_dir)
        && matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

impl IntegrityReport {
    /// Scan the saved folder and the complete index without modifying either.
    pub fn scan(index: &HistoryIndex, folder: &Path, names: &NameMatcher) -> Self {
        let mut issues = Vec::new();
        let mut indexed_paths = HashSet::new();
        for item in &index.items {
            indexed_paths.insert(item.path.clone());
            indexed_paths.extend(item.document.iter().cloned());
            let primary = FileMeta::of(&item.path);
            if primary.is_none() {
                issues.push(IntegrityIssue {
                    kind: IntegrityKind::MissingFile,
                    severity: IntegritySeverity::Dangerous,
                    path: item.path.clone(),
                    detail: "The indexed primary file is missing or is no longer a regular file.".into(),
                    repair: None,
                });
                if missing(&item.path) && item.document.as_deref().map_or(true, missing) {
                    issues.push(IntegrityIssue {
                        kind: IntegrityKind::OrphanIndex,
                        severity: IntegritySeverity::Safe,
                        path: item.path.clone(),
                        detail: "The index row has no primary file or linked document left on disk.".into(),
                        repair: Some(RepairAction::RemoveOrphanIndex {
                            path: item.path.clone(),
                            document: item.document.clone(),
                        }),
                    });
                }
                continue;
            }
            let Some(observed) = SourceFile::of(&item.path) else {
                issues.push(IntegrityIssue {
                    kind: IntegrityKind::MissingFile,
                    severity: IntegritySeverity::Dangerous,
                    path: item.path.clone(),
                    detail: "File identity unavailable".into(),
                    repair: None,
                });
                continue;
            };
            if let Some(document) = &item.document {
                if FileMeta::of(document).is_none() {
                    let safe = missing(document);
                    issues.push(IntegrityIssue {
                        kind: IntegrityKind::MissingFile,
                        severity: if safe { IntegritySeverity::Safe } else { IntegritySeverity::Dangerous },
                        path: document.clone(),
                        detail: "The linked editable document is missing. The screenshot can remain in history.".into(),
                        repair: safe.then(|| RepairAction::ClearMissingDocument {
                            item_path: item.path.clone(),
                            document: document.clone(),
                            observed,
                        }),
                    });
                }
            }
            let actual = primary.unwrap();
            let actual_source = (item.kind != super::ItemKind::Recording).then_some(observed);
            let mut refresh = item.file_identity != actual_source
                || item.size_bytes != actual.len
                || item.modified_at != actual.modified;
            let dimensions = read_dimensions(&item.path, item.kind);
            let stored_dimensions = item.width_px.zip(item.height_px);
            if item.kind != super::ItemKind::Recording && stored_dimensions.is_some() && dimensions.is_none() {
                issues.push(IntegrityIssue {
                    kind: IntegrityKind::CorruptMetadata,
                    severity: IntegritySeverity::Dangerous,
                    path: item.path.clone(),
                    detail: "Stored dimensions exist, but the image or document header could not be read.".into(),
                    repair: None,
                });
            } else if stored_dimensions != dimensions && dimensions.is_some() {
                refresh = true;
            }
            if item.source.is_some() && item.current_source(actual_source).is_none() {
                refresh = true;
            }
            if refresh {
                issues.push(IntegrityIssue {
                    kind: IntegrityKind::CorruptMetadata,
                    severity: IntegritySeverity::Safe,
                    path: item.path.clone(),
                    detail: "Cached file identity, size, date, dimensions or source metadata differs from disk.".into(),
                    repair: Some(RepairAction::RefreshMetadata {
                        path: item.path.clone(),
                        expected: item.file_identity,
                        observed,
                    }),
                });
            }
        }

        let scanned = scan_folder(folder, names);
        let files: HashSet<_> =
            scanned.iter().flat_map(|item| std::iter::once(&item.path).chain(&item.document)).collect();
        for path in &files {
            if !indexed_paths.contains(*path) {
                issues.push(IntegrityIssue {
                    kind: IntegrityKind::OrphanFile,
                    severity: IntegritySeverity::Dangerous,
                    path: (*path).clone(),
                    detail: "A Lumora file is present in the save folder but has no history index row.".into(),
                    repair: None,
                });
            }
        }
        issues.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.path.cmp(&b.path)));
        Self { indexed_items: index.items.len(), scanned_files: files.len(), issues }
    }

    pub fn safe_count(&self) -> usize {
        self.issues.iter().filter(|issue| issue.severity == IntegritySeverity::Safe).count()
    }

    pub fn dangerous_count(&self) -> usize {
        self.issues.iter().filter(|issue| issue.severity == IntegritySeverity::Dangerous).count()
    }

    pub fn count(&self, kind: IntegrityKind) -> usize {
        self.issues.iter().filter(|issue| issue.kind == kind).count()
    }

    pub fn safe_plan(&self) -> Option<IntegrityPlan> {
        let mut actions = Vec::new();
        for issue in &self.issues {
            if issue.severity == IntegritySeverity::Safe {
                if let Some(action) = &issue.repair {
                    if !actions.contains(action) {
                        actions.push(action.clone());
                    }
                }
            }
        }
        (!actions.is_empty()).then_some(IntegrityPlan { actions })
    }
}

impl IntegrityPlan {
    pub fn action_count(&self) -> usize {
        self.actions.len()
    }

    pub fn repair(self, index: &mut HistoryIndex, index_path: &Path) -> Result<IntegrityRepairReport, IntegrityError> {
        for action in &self.actions {
            validate_action(index, action)?;
        }
        let mut updated = index.clone();
        let mut fixed = 0;
        for action in &self.actions {
            match action {
                RepairAction::RemoveOrphanIndex { path, .. } => {
                    let before = updated.items.len();
                    updated.items.retain(|item| item.path != *path);
                    fixed += usize::from(before != updated.items.len());
                }
                RepairAction::ClearMissingDocument { item_path, document, .. } => {
                    if let Some(item) = updated.items.iter_mut().find(|item| item.path == *item_path) {
                        if item.document.as_ref() == Some(document) {
                            item.document = None;
                            item.verify_source(item.file_identity);
                            fixed += 1;
                        }
                    }
                }
                RepairAction::RefreshMetadata { path, .. } => {
                    let item =
                        updated.items.iter_mut().find(|item| item.path == *path).ok_or(IntegrityError::Changed)?;
                    let meta = FileMeta::of(path).ok_or(IntegrityError::Changed)?;
                    let source = item.file_on_disk();
                    item.refresh_identity(source);
                    item.size_bytes = meta.len;
                    item.modified_at = meta.modified;
                    if let Some((width, height)) = read_dimensions(path, item.kind) {
                        item.width_px = Some(width);
                        item.height_px = Some(height);
                    }
                    item.verify_source(source);
                    fixed += 1;
                }
            }
        }
        if fixed == 0 {
            return Ok(IntegrityRepairReport { fixed });
        }
        for action in &self.actions {
            validate_action(index, action)?;
        }
        updated.sort();
        updated.save(index_path).map_err(|e| IntegrityError::Write(e.to_string()))?;
        *index = updated;
        Ok(IntegrityRepairReport { fixed })
    }
}

fn validate_action(index: &HistoryIndex, action: &RepairAction) -> Result<(), IntegrityError> {
    match action {
        RepairAction::RemoveOrphanIndex { path, document } => {
            let item = index.items.iter().find(|item| item.path == *path).ok_or(IntegrityError::Changed)?;
            if &item.document != document || !missing(path) || !document.as_deref().map_or(true, missing) {
                return Err(IntegrityError::Changed);
            }
        }
        RepairAction::ClearMissingDocument { item_path, document, observed } => {
            let item = index.items.iter().find(|item| item.path == *item_path).ok_or(IntegrityError::Changed)?;
            if item.document.as_ref() != Some(document)
                || !missing(document)
                || SourceFile::of(item_path) != Some(*observed)
            {
                return Err(IntegrityError::Changed);
            }
        }
        RepairAction::RefreshMetadata { path, expected, observed } => {
            let item = index.items.iter().find(|item| item.path == *path).ok_or(IntegrityError::Changed)?;
            let current = SourceFile::of(path);
            if &item.file_identity != expected || FileMeta::of(path).is_none() || current != Some(*observed) {
                return Err(IntegrityError::Changed);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{FileMeta, HistoryItem, ItemKind};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lumora-integrity-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn report_categories_safe_repairs_and_dangerous_items_are_separate() {
        let dir = temp_dir("report");
        let live = dir.join("Lumora 2024-04-01 at 12.00.00.png");
        let orphan = dir.join("gone.png");
        let unindexed = dir.join("Lumora 2024-04-01 at 13.00.00.png");
        std::fs::write(&live, b"live").unwrap();
        std::fs::write(&unindexed, b"new").unwrap();
        let mut live_item = HistoryItem::new(live.clone(), ItemKind::Screenshot, FileMeta::of(&live).unwrap());
        live_item.document = Some(dir.join("missing.lumora"));
        live_item.size_bytes = 1;
        let missing_item = HistoryItem::new(orphan, ItemKind::Screenshot, FileMeta::default());
        let index = HistoryIndex { items: vec![live_item, missing_item], ..HistoryIndex::default() };
        let report = IntegrityReport::scan(&index, &dir, &NameMatcher::new(crate::filename::DEFAULT_TEMPLATE));
        assert_eq!(report.count(IntegrityKind::MissingFile), 2);
        assert_eq!(report.count(IntegrityKind::OrphanIndex), 1);
        assert_eq!(report.count(IntegrityKind::OrphanFile), 1);
        assert!(report.count(IntegrityKind::CorruptMetadata) >= 1);
        assert!(report.safe_count() >= 3);
        assert!(report.dangerous_count() >= 2);
        assert!(report.safe_plan().is_some_and(|plan| plan.action_count() >= 3));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn repair_clears_missing_links_refreshes_metadata_and_removes_only_orphan_rows() {
        let dir = temp_dir("repair");
        let live = dir.join("live.png");
        std::fs::write(&live, b"live").unwrap();
        let mut row = HistoryItem::new(live.clone(), ItemKind::Screenshot, FileMeta::of(&live).unwrap());
        row.document = Some(dir.join("missing.lumora"));
        row.size_bytes = 1;
        let gone = HistoryItem::new(dir.join("gone.png"), ItemKind::Screenshot, FileMeta::default());
        let mut index = HistoryIndex { items: vec![row, gone], ..HistoryIndex::default() };
        let report = IntegrityReport::scan(&index, &dir, &NameMatcher::new("{kind}"));
        let plan = report.safe_plan().unwrap();
        let result = plan.repair(&mut index, &dir.join("history.json")).unwrap();
        assert!(result.fixed >= 3);
        assert_eq!(index.items.len(), 1);
        assert_eq!(index.items[0].document, None);
        assert_eq!(index.items[0].size_bytes, 4);
        assert!(HistoryIndex::load(&dir.join("history.json")).unwrap().items[0].document.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn repair_rejects_a_changed_safe_item_without_partial_writes() {
        let dir = temp_dir("stale");
        let live = dir.join("live.png");
        std::fs::write(&live, b"before").unwrap();
        let mut row = HistoryItem::new(live.clone(), ItemKind::Screenshot, FileMeta::of(&live).unwrap());
        row.size_bytes = 1;
        let mut index = HistoryIndex { items: vec![row], ..HistoryIndex::default() };
        let report = IntegrityReport::scan(&index, &dir, &NameMatcher::new("{kind}"));
        let expected = index.items[0].file_identity;
        std::fs::write(&live, b"after").unwrap();
        let result = report.safe_plan().unwrap().repair(&mut index, &dir.join("history.json"));
        assert_eq!(result, Err(IntegrityError::Changed));
        assert_eq!(index.items[0].file_identity, expected);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unmounted_folders_non_files_and_recordings_are_never_spurious_safe_repairs() {
        let dir = temp_dir("unavailable");
        let movie = dir.join("recording.mov");
        std::fs::write(&movie, b"movie").unwrap();
        let mut row = HistoryItem::new(movie.clone(), ItemKind::Recording, FileMeta::of(&movie).unwrap());
        row.width_px = Some(800);
        row.height_px = Some(600);
        let missing = HistoryItem::new(dir.join("offline/a.png"), ItemKind::Screenshot, FileMeta::default());
        let folder = HistoryItem::new(dir.clone(), ItemKind::Screenshot, FileMeta::default());
        let index = HistoryIndex { items: vec![row, missing, folder], ..Default::default() };
        let report = IntegrityReport::scan(&index, &dir, &NameMatcher::new("{kind}"));
        assert_eq!(report.count(IntegrityKind::MissingFile), 2);
        assert_eq!(report.count(IntegrityKind::CorruptMetadata), 0);
        assert!(report.safe_plan().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_identity_is_repaired_only_for_the_observed_file_and_purges_old_text() {
        let dir = temp_dir("identity");
        let path = dir.join("a.png");
        std::fs::write(&path, b"old").unwrap();
        let mut row = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        row.ocr_text = Some("old synthetic text".into());
        std::fs::write(&path, b"replacement").unwrap();
        let mut index = HistoryIndex { items: vec![row], ..Default::default() };
        let scan = |index: &HistoryIndex| IntegrityReport::scan(index, &dir, &NameMatcher::new("{kind}"));
        let plan = scan(&index).safe_plan().unwrap();
        let save = dir.join("history.json");
        std::fs::write(&path, b"another replacement").unwrap();
        assert_eq!(plan.repair(&mut index, &save), Err(IntegrityError::Changed));
        let plan = scan(&index).safe_plan().unwrap();
        assert!(matches!(plan.clone().repair(&mut index, &dir), Err(IntegrityError::Write(_))));
        assert!(index.items[0].ocr_text.is_some() && !save.exists());
        assert_eq!(plan.repair(&mut index, &save).unwrap().fixed, 1);
        assert!(HistoryIndex::load(&save).unwrap().items[0].ocr_text.is_none());
        assert!(scan(&index).safe_plan().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reappearing_link_prevents_entire_repair_and_unindexed_document_is_report_only() {
        let dir = temp_dir("link");
        let path = dir.join("live.png");
        let doc = path.with_extension("lumora");
        std::fs::write(&path, b"image").unwrap();
        let mut live = HistoryItem::new(path.clone(), ItemKind::Screenshot, FileMeta::of(&path).unwrap());
        live.document = Some(doc.clone());
        let gone = HistoryItem::new(dir.join("gone.png"), ItemKind::Screenshot, FileMeta::default());
        let mut index = HistoryIndex { items: vec![live, gone], ..Default::default() };
        let names = NameMatcher::new("{kind}");
        let plan = IntegrityReport::scan(&index, &dir, &names).safe_plan().unwrap();
        std::fs::write(&doc, b"recovered").unwrap();
        assert_eq!(plan.repair(&mut index, &dir.join("history.json")), Err(IntegrityError::Changed));
        assert_eq!(index.items.len(), 2);
        assert_eq!(index.items[0].document.as_ref(), Some(&doc));
        index.items[0].document = None;
        let report = IntegrityReport::scan(&index, &dir, &names);
        assert_eq!(report.count(IntegrityKind::OrphanFile), 1);
        assert_eq!(report.scanned_files, 2);
        assert!(report.issues.iter().any(|issue| issue.path == doc && issue.repair.is_none()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
