//! Previewed, reversible batch renames for screenshot history items.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::{classify, FileClass, HistoryIndex, HistoryItem, ItemKind, SourceFile};
use crate::format::format_utc;
use crate::i18n::Msg;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameConflict {
    pub path: PathBuf,
    pub detail: Msg,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameEntry {
    pub old_path: PathBuf,
    pub new_path: PathBuf,
    pub old_document: Option<PathBuf>,
    pub new_document: Option<PathBuf>,
    pub source_identity: Option<SourceFile>,
    pub document_identity: Option<SourceFile>,
}

// Both scan_folder and HistoryIndex::refresh associate a PNG with a
// same-stem document. Even a PNG moving alone must leave that name free.
// This is a conflict check only, never an extra file to move.
fn document_destination(image: &Path, linked: Option<&PathBuf>) -> PathBuf {
    linked.cloned().unwrap_or_else(|| crate::lumora_doc::doc_path_for(image))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlan {
    pub template: String,
    pub entries: Vec<RenameEntry>,
    pub skipped: usize,
    pub conflicts: Vec<RenameConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameUndo {
    entries: Vec<RenameEntry>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RenameError {
    #[error("the rename preview is no longer current")]
    Changed,
    #[error("the rename preview contains conflicts")]
    Conflict,
    #[error("could not move a screenshot: {0}")]
    Io(String),
    #[error("could not save the history index: {0}")]
    Save(String),
    #[error("the rename could not be rolled back")]
    Rollback,
}

impl RenamePlan {
    pub fn valid_template(template: &str) -> bool {
        let literal = template.replace("{date}", "").replace("{seq}", "").replace("{tag}", "");
        !sanitize(template).is_empty() && !literal.contains(['{', '}']) && !template.chars().any(char::is_control)
    }

    /// Build a deterministic plan in the current display order.
    ///
    /// Supported fields are `{date}`, `{tag}` and `{seq}`. The template is a
    /// file stem. Existing extensions are retained, and a linked `.lumora`
    /// document follows the screenshot's new stem.
    pub fn preview<'a>(items: impl IntoIterator<Item = &'a HistoryItem>, template: &str) -> Self {
        let template = template.trim().to_owned();
        let mut entries = Vec::new();
        let mut skipped = 0;
        let mut seen = HashSet::new();
        let mut sequence = 0usize;
        for item in items {
            if !seen.insert(item.path.clone())
                || item.kind != ItemKind::Screenshot
                || classify(&item.path) != Some(FileClass::Image)
            {
                skipped += 1;
                continue;
            }
            sequence += 1;
            let stem = render_stem(&template, item, sequence);
            let extension = item.path.extension().and_then(|s| s.to_str()).unwrap_or("png");
            let new_path = item.path.with_file_name(format!("{stem}.{extension}"));
            let new_document = item.document.as_ref().map(|document| {
                let extension = document.extension().and_then(|s| s.to_str()).unwrap_or("lumora");
                new_path.with_extension(extension)
            });
            if new_path != item.path || new_document.as_ref() != item.document.as_ref() {
                entries.push(RenameEntry {
                    old_path: item.path.clone(),
                    new_path,
                    old_document: item.document.clone(),
                    new_document,
                    source_identity: item.file_identity,
                    document_identity: item.document.as_deref().and_then(SourceFile::of),
                });
            }
        }

        let mut sources = HashSet::new();
        let mut destinations = HashSet::new();
        let mut conflicts = Vec::new();
        for entry in &entries {
            for (source, identity) in std::iter::once((&entry.old_path, entry.source_identity))
                .chain(entry.old_document.iter().map(|path| (path, entry.document_identity)))
            {
                if !sources.insert(source) || !is_current(source, identity) {
                    conflicts.push(RenameConflict { path: source.clone(), detail: Msg::HistoryRenameSource });
                }
            }
        }
        for entry in &entries {
            let document = document_destination(&entry.new_path, entry.new_document.as_ref());
            for path in [&entry.new_path, &document] {
                let detail = if !destinations.insert(path.clone()) {
                    Msg::HistoryRenameDuplicate
                } else if path.file_name().is_some_and(|name| name.len() > 255) {
                    Msg::HistoryRenameTooLong
                } else if !sources.contains(path) && occupied(path) {
                    Msg::HistoryRenameOccupied
                } else {
                    continue;
                };
                conflicts.push(RenameConflict { path: path.clone(), detail });
            }
        }
        conflicts.sort_by(|a, b| a.path.cmp(&b.path));
        conflicts.dedup();
        Self { template, entries, skipped, conflicts }
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn conflicts(&self) -> usize {
        self.conflicts.len()
    }

    pub fn apply(mut self, index: &mut HistoryIndex, index_path: &Path) -> Result<RenameUndo, RenameError> {
        if !self.conflicts.is_empty() || self.entries.is_empty() || !Self::valid_template(&self.template) {
            return Err(RenameError::Conflict);
        }
        let positions = validate_entries(index, &self.entries, false)?;
        move_pairs(&self.file_pairs(), false)?;
        let previous = index.items.clone();
        for (entry, position) in self.entries.iter().zip(positions) {
            let item = &mut index.items[position];
            item.path.clone_from(&entry.new_path);
            item.document.clone_from(&entry.new_document);
        }
        index.sort();
        if let Err(error) = index.save(index_path) {
            index.items = previous;
            if move_pairs(&self.file_pairs(), true).is_err() {
                return Err(RenameError::Rollback);
            }
            return Err(RenameError::Save(error.to_string()));
        }
        Ok(RenameUndo { entries: std::mem::take(&mut self.entries) })
    }

    fn file_pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        self.entries
            .iter()
            .flat_map(|entry| {
                std::iter::once((entry.old_path.clone(), entry.new_path.clone())).chain(
                    entry
                        .old_document
                        .iter()
                        .zip(entry.new_document.iter())
                        .map(|(old, new)| (old.clone(), new.clone())),
                )
            })
            .collect()
    }
}

impl RenameUndo {
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &[RenameEntry] {
        &self.entries
    }

    pub fn undo(&self, index: &mut HistoryIndex, index_path: &Path) -> Result<(), RenameError> {
        let positions = validate_entries(index, &self.entries, true)?;
        let pairs: Vec<_> = self
            .entries
            .iter()
            .flat_map(|entry| {
                std::iter::once((entry.new_path.clone(), entry.old_path.clone())).chain(
                    entry
                        .new_document
                        .iter()
                        .zip(entry.old_document.iter())
                        .map(|(new, old)| (new.clone(), old.clone())),
                )
            })
            .collect();
        move_pairs(&pairs, false)?;
        let previous = index.items.clone();
        for (entry, position) in self.entries.iter().zip(positions) {
            let item = &mut index.items[position];
            item.path.clone_from(&entry.old_path);
            item.document.clone_from(&entry.old_document);
        }
        index.sort();
        if let Err(error) = index.save(index_path) {
            index.items = previous;
            if move_pairs(&pairs, true).is_err() {
                return Err(RenameError::Rollback);
            }
            return Err(RenameError::Save(error.to_string()));
        }
        Ok(())
    }
}

fn occupied(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

fn is_current(path: &Path, expected: Option<SourceFile>) -> bool {
    expected.is_some() && fs::symlink_metadata(path).ok().as_ref().and_then(SourceFile::from_metadata) == expected
}

// Resolve all row positions before changing any name: a target can be a
// later source, including in a two-way swap.
fn validate_entries(index: &HistoryIndex, entries: &[RenameEntry], undo: bool) -> Result<Vec<usize>, RenameError> {
    let rows: HashMap<_, _> = index.items.iter().enumerate().map(|(i, item)| (&item.path, i)).collect();
    let mut positions = Vec::new();
    let mut sources = HashSet::new();
    let mut destinations = HashSet::new();
    for entry in entries {
        let (source, document, target, target_doc) = if undo {
            (&entry.new_path, &entry.new_document, &entry.old_path, &entry.old_document)
        } else {
            (&entry.old_path, &entry.old_document, &entry.new_path, &entry.new_document)
        };
        let position = *rows.get(source).ok_or(RenameError::Changed)?;
        let item = &index.items[position];
        if item.kind != ItemKind::Screenshot
            || item.file_identity != entry.source_identity
            || &item.document != document
            || document.is_some() != target_doc.is_some()
            || source.parent() != target.parent()
            || classify(target) != Some(FileClass::Image)
        {
            return Err(RenameError::Changed);
        }
        positions.push(position);
        for (from, identity) in std::iter::once((source, entry.source_identity))
            .chain(document.iter().map(|path| (path, entry.document_identity)))
        {
            if !is_current(from, identity) {
                return Err(RenameError::Changed);
            }
            if !sources.insert(from) {
                return Err(RenameError::Conflict);
            }
        }
        if !destinations.insert(target.clone())
            || !destinations.insert(document_destination(target, target_doc.as_ref()))
        {
            return Err(RenameError::Conflict);
        }
        if let Some(doc) = target_doc {
            if classify(doc) != Some(FileClass::Document) || doc.parent() != target.parent() {
                return Err(RenameError::Conflict);
            }
        }
    }
    let selected: HashSet<_> = positions.iter().copied().collect();
    for (i, item) in index.items.iter().enumerate() {
        if !selected.contains(&i)
            && std::iter::once(&item.path)
                .chain(&item.document)
                .any(|p| sources.contains(p) || destinations.contains(p))
        {
            return Err(RenameError::Conflict);
        }
    }
    if destinations.iter().any(|p| !sources.contains(p) && occupied(p)) {
        return Err(RenameError::Conflict);
    }
    Ok(positions)
}

// All moves stay on the same volume. Link first so a late destination
// (including a dangling symlink) is never replaced by rename(2).
pub(super) fn move_exclusive(from: &Path, to: &Path) -> Result<(), RenameError> {
    fs::hard_link(from, to).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            RenameError::Conflict
        } else {
            RenameError::Io(e.to_string())
        }
    })?;
    if let Err(e) = fs::remove_file(from) {
        fs::remove_file(to).map_err(|_| RenameError::Rollback)?;
        return Err(RenameError::Io(e.to_string()));
    }
    Ok(())
}

fn move_pairs(pairs: &[(PathBuf, PathBuf)], reverse: bool) -> Result<(), RenameError> {
    let mut staged = Vec::with_capacity(pairs.len());
    for (position, (old, new)) in pairs.iter().enumerate() {
        let (source, target) = if reverse { (new, old) } else { (old, new) };
        let temp = source.with_file_name(format!(".lumora-rename-{}-{position}", std::process::id()));
        if let Err(error) = move_exclusive(source, &temp) {
            rollback_staged(&staged, 0)?;
            return Err(error);
        }
        staged.push((temp, target.clone(), source.clone()));
    }
    for (finished, (temp, target, _)) in staged.iter().enumerate() {
        if let Err(error) = move_exclusive(temp, target) {
            rollback_staged(&staged, finished)?;
            return Err(error);
        }
    }
    Ok(())
}

fn rollback_staged(staged: &[(PathBuf, PathBuf, PathBuf)], finished: usize) -> Result<(), RenameError> {
    // Vacate every published name before restoring any of the sources.
    let mut failed = false;
    for (temp, target, _) in staged[..finished].iter().rev() {
        failed |= move_exclusive(target, temp).is_err();
    }
    for (temp, _, source) in staged.iter().rev() {
        failed |= move_exclusive(temp, source).is_err();
    }
    if failed {
        Err(RenameError::Rollback)
    } else {
        Ok(())
    }
}

fn render_stem(template: &str, item: &HistoryItem, sequence: usize) -> String {
    let formatted = format_utc(item.created_at);
    let date = formatted.split(' ').next().unwrap_or("0000-00-00");
    let tag = if item.tags.is_empty() {
        "untagged".to_owned()
    } else {
        item.tags.iter().map(|tag| sanitize(tag)).collect::<Vec<_>>().join("-")
    };
    let template = if template.is_empty() { "Screenshot {date} {seq}" } else { template };
    let mut stem = template.replace("{date}", date).replace("{seq}", &sequence.to_string()).replace("{tag}", &tag);
    stem = sanitize(&stem);
    if stem.is_empty() {
        "Screenshot".into()
    } else {
        stem
    }
}

fn sanitize(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | ':' | '\\') { '-' } else { c })
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::FileMeta;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lumora-rename-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(path: PathBuf, created_at: u64) -> HistoryItem {
        HistoryItem::new(path, ItemKind::Screenshot, FileMeta { len: 3, modified: created_at, created: created_at })
    }

    #[test]
    fn preview_renders_date_tag_sequence_and_detects_existing_destinations() {
        let dir = temp_dir("preview");
        let first_path = dir.join("old-a.png");
        let second_path = dir.join("old-b.png");
        std::fs::write(&first_path, b"one").unwrap();
        std::fs::write(&second_path, b"two").unwrap();
        std::fs::write(dir.join("shot-2024-04-01-work-1.png"), b"occupied").unwrap();
        let mut first = item(first_path, 1_712_000_000);
        first.tags.insert("work".into());
        let second = item(second_path, 1_712_000_001);
        let plan = RenamePlan::preview([&first, &second], "shot-{date}-{tag}-{seq}");
        assert_eq!(plan.count(), 2);
        assert_eq!(plan.entries[0].new_path.file_name().unwrap(), "shot-2024-04-01-work-1.png");
        assert_eq!(plan.entries[1].new_path.file_name().unwrap(), "shot-2024-04-01-untagged-2.png");
        assert_eq!(plan.conflicts(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_renames_pair_atomically_and_undo_restores_index_and_files() {
        let dir = temp_dir("apply");
        let old = dir.join("old.png");
        let doc = dir.join("old.lumora");
        std::fs::write(&old, b"png").unwrap();
        std::fs::write(&doc, b"doc").unwrap();
        let mut row = item(old.clone(), 1_712_000_000);
        row.document = Some(doc.clone());
        row.file_identity = SourceFile::of(&old);
        let mut index = HistoryIndex { items: vec![row], ..HistoryIndex::default() };
        let index_path = dir.join("history.json");
        let plan = RenamePlan::preview(index.items.iter(), "renamed-{seq}");
        let undo = plan.apply(&mut index, &index_path).unwrap();
        let new = dir.join("renamed-1.png");
        assert!(new.exists() && dir.join("renamed-1.lumora").exists());
        assert_eq!(index.items[0].path, new);
        undo.undo(&mut index, &index_path).unwrap();
        assert!(old.exists() && doc.exists());
        assert_eq!(index.items[0].path, old);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn preview_deduplicates_paths_and_skips_non_screenshots() {
        let dir = temp_dir("selection");
        let old = dir.join("old.png");
        std::fs::write(&old, b"png").unwrap();
        let row = item(old, 1_712_000_000);
        let movie = HistoryItem::new(dir.join("movie.mp4"), ItemKind::Recording, FileMeta::default());
        let plan = RenamePlan::preview([&row, &row, &movie], "x-{seq}");
        assert_eq!(plan.count(), 1);
        assert_eq!(plan.skipped, 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn swaps_preserve_each_rows_preferences_and_undo_from_sorted_index() {
        let dir = temp_dir("swap");
        let a = dir.join("2.png");
        let b = dir.join("1.png");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        let mut first = item(a.clone(), 1);
        first.tags.insert("first".into());
        let mut index = HistoryIndex { items: vec![first, item(b.clone(), 2)], ..Default::default() };
        let path = dir.join("history.json");
        let plan = RenamePlan::preview(&index.items, "{seq}");
        assert_eq!(plan.conflicts(), 0);
        let undo = plan.apply(&mut index, &path).unwrap();
        assert_eq!(fs::read(&b).unwrap(), b"first");
        assert_eq!(fs::read(&a).unwrap(), b"second");
        assert!(index.get(&b).unwrap().tags.contains("first"));
        undo.undo(&mut index, &path).unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"first");
        assert_eq!(fs::read(&b).unwrap(), b"second");
        assert!(HistoryIndex::load(&path).unwrap().get(&a).unwrap().tags.contains("first"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn document_conflicts_after_preview_and_before_undo_never_clobber_files() {
        let dir = temp_dir("late-doc");
        let old = dir.join("old.png");
        let doc = dir.join("old.lumora");
        let target = dir.join("next.lumora");
        fs::write(&old, b"image").unwrap();
        fs::write(&doc, b"doc").unwrap();
        let mut row = item(old.clone(), 1);
        row.document = Some(doc.clone());
        let mut index = HistoryIndex { items: vec![row], ..Default::default() };
        let path = dir.join("history.json");
        let plan = RenamePlan::preview(&index.items, "next");
        fs::write(&target, b"occupied").unwrap();
        assert_eq!(plan.clone().apply(&mut index, &path), Err(RenameError::Conflict));
        assert_eq!(fs::read(&target).unwrap(), b"occupied");
        assert!(old.exists() && doc.exists() && !path.exists());
        fs::remove_file(&target).unwrap();
        let undo = plan.apply(&mut index, &path).unwrap();
        fs::write(&doc, b"another").unwrap();
        assert_eq!(undo.undo(&mut index, &path), Err(RenameError::Conflict));
        assert_eq!(fs::read(&doc).unwrap(), b"another");
        assert_eq!(fs::read(&target).unwrap(), b"doc");
        fs::remove_file(&doc).unwrap();
        undo.undo(&mut index, &path).unwrap();
        assert_eq!(fs::read(&doc).unwrap(), b"doc");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standalone_document_cannot_be_adopted_by_a_renamed_png_on_refresh() {
        use crate::history::{scan_folder, NameMatcher};
        let dir = temp_dir("standalone");
        let old = dir.join("old.png");
        let target = dir.join("notes.png");
        let document = dir.join("notes.lumora");
        let save = dir.join("history.json");
        fs::write(&old, b"image").unwrap();
        fs::write(&document, b"unrelated").unwrap();
        let mut index = HistoryIndex { items: vec![item(old.clone(), 1)], ..Default::default() };
        let plan = RenamePlan::preview(&index.items, "notes");
        let result = plan.clone().apply(&mut index, &save);
        index.refresh(scan_folder(&dir, &NameMatcher::new("{kind}")), FileMeta::of);
        assert!(
            index.get(&target).and_then(|row| row.document.as_ref()).is_none(),
            "refresh paired notes.png with an unrelated standalone notes.lumora"
        );
        assert_eq!(result, Err(RenameError::Conflict));
        assert_eq!(plan.conflicts(), 1);
        assert_eq!(plan.conflicts[0].path, document);
        assert_eq!(plan.conflicts[0].detail, Msg::HistoryRenameOccupied);
        assert_eq!(index.get(&document).unwrap().kind, ItemKind::Document);
        assert!(old.exists() && !target.exists() && !save.exists());
        assert_eq!(fs::read(&document).unwrap(), b"unrelated");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standalone_document_arriving_after_preview_or_before_undo_blocks_the_batch() {
        let dir = temp_dir("standalone-late");
        let old = dir.join("old.png");
        let new = dir.join("next.png");
        let save = dir.join("history.json");
        fs::write(&old, b"image").unwrap();
        let mut index = HistoryIndex { items: vec![item(old.clone(), 1)], ..Default::default() };
        let plan = RenamePlan::preview(&index.items, "next");
        assert_eq!(plan.conflicts(), 0);
        fs::write(new.with_extension("lumora"), b"late").unwrap();
        assert_eq!(plan.clone().apply(&mut index, &save), Err(RenameError::Conflict));
        assert!(old.exists() && !new.exists() && !save.exists());
        fs::remove_file(new.with_extension("lumora")).unwrap();
        let undo = plan.apply(&mut index, &save).unwrap();
        let before = fs::read(&save).unwrap();
        fs::write(old.with_extension("lumora"), b"later").unwrap();
        assert_eq!(undo.undo(&mut index, &save), Err(RenameError::Conflict));
        assert_eq!(fs::read(&save).unwrap(), before);
        assert_eq!(fs::read(old.with_extension("lumora")).unwrap(), b"later");
        assert!(new.exists() && !old.exists() && index.get(&new).is_some());
        fs::remove_file(old.with_extension("lumora")).unwrap();
        undo.undo(&mut index, &save).unwrap();
        assert_eq!(fs::read(old).unwrap(), b"image");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn standalone_document_check_allows_a_linked_document_to_move_away_in_a_swap() {
        let dir = temp_dir("standalone-swap");
        let first = dir.join("2.png");
        let second = dir.join("1.png");
        let doc = second.with_extension("lumora");
        let save = dir.join("history.json");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();
        fs::write(&doc, b"linked to second").unwrap();
        let mut linked = item(second.clone(), 2);
        linked.document = Some(doc.clone());
        let mut index = HistoryIndex { items: vec![item(first.clone(), 1), linked], ..Default::default() };
        let plan = RenamePlan::preview(&index.items, "{seq}");
        assert_eq!(plan.conflicts(), 0);
        let undo = plan.apply(&mut index, &save).unwrap();
        assert!(!doc.exists() && index.get(&second).unwrap().document.is_none());
        assert_eq!(fs::read(first.with_extension("lumora")).unwrap(), b"linked to second");
        undo.undo(&mut index, &save).unwrap();
        assert_eq!(fs::read(&doc).unwrap(), b"linked to second");
        assert!(index.get(&first).unwrap().document.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_save_reverts_both_directions_and_previews_reject_invalid_input() {
        let dir = temp_dir("rollback");
        let old = dir.join("old.png");
        fs::write(&old, b"live").unwrap();
        let mut index = HistoryIndex { items: vec![item(old.clone(), 1)], ..Default::default() };
        for template in ["", " . ", "{unknown}", "{seq", "a\nb"] {
            assert!(!RenamePlan::valid_template(template));
        }
        let plan = RenamePlan::preview(&index.items, "new");
        let new = dir.join("new.png");
        assert!(matches!(plan.clone().apply(&mut index, &dir), Err(RenameError::Save(_))));
        assert!(old.exists() && !new.exists() && index.get(&old).is_some());
        let undo = plan.apply(&mut index, &dir.join("history.json")).unwrap();
        assert!(matches!(undo.undo(&mut index, &dir), Err(RenameError::Save(_))));
        assert!(new.exists() && !old.exists() && index.get(&new).is_some());
        fs::write(&new, b"replaced").unwrap();
        assert_eq!(undo.undo(&mut index, &dir), Err(RenameError::Changed));
        assert_eq!(fs::read(&new).unwrap(), b"replaced");
        fs::remove_dir_all(dir).unwrap();
    }
}
