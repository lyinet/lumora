//! Local, preview-only tag rules. A batch can only add the reviewed delta.
use super::checked_edit::{persist, CommitError};
use super::{classify, tag_name, FileClass, HistoryIndex, HistoryItem, HistoryTagStatus, ItemKind, SourceFile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub const RULES_FILE: &str = "history-tag-rules.json";
pub const MAX_RULES: usize = 32;
pub const MAX_TEXT: usize = 128;
pub const MAX_TAG: usize = 64;
const MAX_BYTES: u64 = 128 * 1024;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub ocr: String,
    pub title: String,
    pub status: HistoryTagStatus,
    pub tag: String,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Rules(Vec<Rule>);

#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    Limit,
    Fields,
    Duplicate,
}

impl Rules {
    pub fn entries(&self) -> &[Rule] {
        &self.0
    }

    /// The editor and the file reader share validation. Reject controls and
    /// overlong input before trimming, including whitespace-only padding.
    pub fn put(&mut self, slot: usize, mut rule: Rule) -> Result<(), Invalid> {
        if slot >= MAX_RULES {
            return Err(Invalid::Limit);
        }
        for (field, limit) in [(&mut rule.ocr, MAX_TEXT), (&mut rule.title, MAX_TEXT), (&mut rule.tag, MAX_TAG)] {
            if field.chars().take(limit + 1).count() > limit
                || field.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
            {
                return Err(Invalid::Fields);
            }
            *field = field.trim().to_owned();
        }
        if slot > self.0.len()
            || tag_name(&rule.tag).is_err()
            || (rule.ocr.is_empty() && rule.title.is_empty() && rule.status.is_all())
        {
            return Err(Invalid::Fields);
        }
        if self.0.iter().enumerate().any(|(i, saved)| i != slot && saved == &rule) {
            return Err(Invalid::Duplicate);
        }
        if slot == self.0.len() {
            self.0.push(rule);
        } else {
            self.0[slot] = rule;
        }
        Ok(())
    }

    pub fn remove(&mut self, slot: usize) {
        if slot < self.0.len() {
            self.0.remove(slot);
        }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
            Ok(meta) if !meta.is_file() || meta.len() > MAX_BYTES => return Err(io::ErrorKind::InvalidData.into()),
            _ => {}
        }
        let mut bytes = Vec::new();
        fs::File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let entries: Vec<Rule> = serde_json::from_slice(&bytes)?;
        let mut rules = Self::default();
        for (i, rule) in entries.into_iter().enumerate() {
            rules.put(i, rule).map_err(|_| io::ErrorKind::InvalidData)?;
        }
        Ok(rules)
    }

    pub fn save(&self, path: &Path, previous: &Self) -> io::Result<()> {
        crate::lumora_doc::write_atomic_with(path, |_, file| {
            file.write_all(&serde_json::to_vec_pretty(&self.0)?)?;
            if &Self::load(path)? != previous {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        })
    }

    /// Match every rule against the original tags so one hit cannot trigger
    /// another rule in the same batch. Keep OCR out of the preview and undo.
    pub fn preview(&self, items: &[HistoryItem]) -> Plan {
        let mut folded = self.clone();
        for rule in &mut folded.0 {
            rule.ocr = rule.ocr.to_lowercase();
            rule.title = rule.title.to_lowercase();
        }
        let mut rows = Vec::new();
        for item in items.iter().filter(|item| item.kind == ItemKind::Screenshot && !item.archived) {
            let Some(added) = folded.additions(item) else { continue };
            let state = if item.favorite {
                State::Favorite
            } else if added.is_empty() {
                State::Unchanged
            } else if !item.tags.is_empty() {
                State::Tagged
            } else {
                State::Ready
            };
            rows.push(Row {
                path: item.path.clone(),
                created: item.created_at,
                file: item.file_identity,
                before: item.tags.clone(),
                added,
                state,
                included: state == State::Ready,
            });
        }
        Plan { rows, folded }
    }

    fn additions(&self, item: &HistoryItem) -> Option<BTreeSet<String>> {
        let mut ocr = None;
        let mut title = None;
        let mut tags = None;
        for rule in &self.0 {
            if !rule.status.accepts(item) {
                continue;
            }
            if !rule.title.is_empty()
                && !title
                    .get_or_insert_with(|| {
                        item.current_source(item.file_identity)
                            .map(|s| s.window_title.to_lowercase())
                            .unwrap_or_default()
                    })
                    .contains(&rule.title)
            {
                continue;
            }
            if !rule.ocr.is_empty()
                && !ocr
                    .get_or_insert_with(|| item.ocr_text.as_deref().unwrap_or_default().to_lowercase())
                    .contains(&rule.ocr)
            {
                continue;
            }
            let tags = tags.get_or_insert_with(BTreeSet::new);
            if !item.tags.contains(&rule.tag) {
                tags.insert(rule.tag.clone());
            }
        }
        tags
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    Tagged,
    Favorite,
    Unchanged,
    Unavailable,
}

#[derive(Clone)]
pub struct Row {
    path: PathBuf,
    created: u64,
    file: Option<SourceFile>,
    before: BTreeSet<String>,
    added: BTreeSet<String>,
    state: State,
    included: bool,
}

impl Row {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn included(&self) -> bool {
        self.included
    }
    pub fn added(&self) -> &BTreeSet<String> {
        &self.added
    }
    pub fn selectable(&self) -> bool {
        matches!(self.state, State::Ready | State::Tagged)
    }

    fn readable(&self) -> bool {
        classify(&self.path) == Some(FileClass::Image)
            && fs::symlink_metadata(&self.path)
                .ok()
                .and_then(|m| SourceFile::from_metadata(&m))
                .is_some_and(|file| file.len > 0 && self.file == Some(file))
    }
}

pub struct Plan {
    rows: Vec<Row>,
    folded: Rules,
}

impl Plan {
    pub const PAGE: usize = 8;
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn set_included(&mut self, i: usize, included: bool) {
        if let Some(row) = self.rows.get_mut(i) {
            row.included = included && row.selectable();
        }
    }

    pub fn review_page<T>(&mut self, start: usize, mut decode: impl FnMut(&Path) -> Option<T>) -> Vec<Option<T>> {
        self.rows
            .iter_mut()
            .skip(start)
            .take(Self::PAGE)
            .map(|row| {
                let image = row.readable().then(|| decode(&row.path)).flatten();
                if image.is_none() && row.selectable() {
                    row.included = false;
                    row.state = State::Unavailable;
                }
                image
            })
            .collect()
    }

    pub fn finish(self) -> Option<Batch> {
        let rows: Vec<_> = self.rows.into_iter().filter(|r| r.included).collect();
        (!rows.is_empty()).then_some(Batch { rows, forward: Some(self.folded) })
    }
}

/// A successful write returns its inverse. Undo owns only the changed rows,
/// including the exact original tag sets, never a copy of the whole index.
pub struct Batch {
    rows: Vec<Row>,
    forward: Option<Rules>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Conflict,
    Write,
}

impl Batch {
    pub fn undoing(&self) -> bool {
        self.forward.is_none()
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn apply(&self, index: &mut HistoryIndex, path: &Path) -> Result<Option<Self>, Error> {
        let mut positions = HashMap::new();
        for (i, item) in index.items.iter().enumerate() {
            positions.entry(&item.path).and_modify(|slot| *slot = None).or_insert(Some(i));
        }
        let mut next = index.clone();
        for row in &self.rows {
            let i = positions.remove(&row.path).flatten().ok_or(Error::Conflict)?;
            let item = &mut next.items[i];
            if item.archived
                || item.favorite
                || item.kind != ItemKind::Screenshot
                || item.created_at != row.created
                || item.file_identity != row.file
                || !row.readable()
            {
                return Err(Error::Conflict);
            }
            if let Some(rules) = &self.forward {
                if item.tags != row.before || rules.additions(item).as_ref() != Some(&row.added) {
                    return Err(Error::Conflict);
                }
                item.tags.extend(row.added.iter().cloned());
            } else {
                if !item.tags.iter().eq(row.before.union(&row.added)) {
                    return Err(Error::Conflict);
                }
                item.tags.clone_from(&row.before);
            }
        }
        // The history scan persists its index before the manager opens.
        // A missing file here may have been moved after the preview.
        persist(index, &next, path, || self.rows.iter().all(Row::readable)).map_err(|e| match e {
            CommitError::Conflict => Error::Conflict,
            CommitError::Write => Error::Write,
        })?;
        *index = next;
        Ok((!self.undoing()).then(|| Self { rows: self.rows.clone(), forward: None }))
    }
}

#[cfg(test)]
mod tests;
