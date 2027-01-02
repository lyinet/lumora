//! Literal edits to the indexed text of checked captures. A reverse plan
//! expects the exact committed rows and restores their original strings.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use super::{browse::indexed_text, CheckedOcr, HistoryIndex, HistoryItem, SourceFile, OCR_TEXT_MAX_CHARS};

const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;
const MAX_FIELD_CHARS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceError {
    Invalid,
    TooLarge,
    NoChanges,
    Conflict,
    Write,
}

pub struct Replacement {
    pub source: HistoryItem,
    pub hits: usize,
    /// None for a skipped row, Some("") for an intentional deletion.
    pub result: Option<String>,
}

pub struct ReplacePlan {
    rows: Vec<Replacement>,
}

impl std::fmt::Debug for ReplacePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplacePlan").field("checked", &self.rows.len()).field("changed", &self.changed()).finish()
    }
}

impl ReplacePlan {
    pub fn preview(checked: CheckedOcr, find: &str, replace: &str) -> Result<Self, ReplaceError> {
        if find.is_empty()
            || find == replace
            || [find, replace].iter().any(|s| s.chars().count() > MAX_FIELD_CHARS || s.contains(['\r', '\n', '\0']))
        {
            return Err(ReplaceError::Invalid);
        }
        let mut rows = Vec::with_capacity(checked.0.len());
        let mut remaining = MAX_PREVIEW_BYTES;
        for source in checked.0 {
            let text = indexed_text(&source).unwrap_or_default();
            let hits = text.matches(find).count();
            let result = if hits == 0 {
                None
            } else {
                // Reject expansion before allocating it. Never silently truncate
                // a reviewed result, even when the replacement is multibyte.
                let chars = text.chars().count() - hits * find.chars().count() + hits * replace.chars().count();
                let bytes = text.len() - hits * find.len() + hits * replace.len();
                if chars > OCR_TEXT_MAX_CHARS || bytes > remaining {
                    return Err(ReplaceError::TooLarge);
                }
                remaining -= bytes;
                Some(text.replace(find, replace))
            };
            remaining =
                remaining.checked_sub(text.len() + source.path.as_os_str().len()).ok_or(ReplaceError::TooLarge)?;
            rows.push(Replacement { source, hits, result });
        }
        Ok(Self { rows })
    }

    pub fn rows(&self) -> &[Replacement] {
        &self.rows
    }

    pub fn changed(&self) -> usize {
        self.rows.iter().filter(|row| row.result.is_some()).count()
    }

    pub fn hits(&self) -> usize {
        self.rows.iter().map(|row| row.hits).sum()
    }

    /// Only a successful atomic publication yields an undo plan. The app
    /// holds its shared index lock throughout this operation in either direction.
    pub fn apply(&self, index: &mut HistoryIndex, path: &Path) -> Result<Self, ReplaceError> {
        self.commit(index, |current, next| self.persist(current, next, path))
    }

    fn commit(
        &self,
        index: &mut HistoryIndex,
        persist: impl FnOnce(&HistoryIndex, &HistoryIndex) -> Result<(), ReplaceError>,
    ) -> Result<Self, ReplaceError> {
        if self.changed() == 0 {
            return Err(ReplaceError::NoChanges);
        }
        // Reject ambiguous primary paths. Check even a previously unmatched
        // row so a newly arrived OCR result cannot change the reviewed batch.
        let mut targets: HashMap<_, _> = self.rows.iter().map(|row| (&row.source.path, row)).collect();
        let mut positions = HashMap::new();
        for (i, item) in index.items.iter().enumerate() {
            if let Some(row) = targets.remove(&item.path) {
                if item != &row.source {
                    return Err(ReplaceError::Conflict);
                }
                positions.insert(&item.path, i);
            } else if positions.contains_key(&item.path) {
                return Err(ReplaceError::Conflict);
            }
        }
        if !targets.is_empty() || positions.len() != self.rows.len() || !self.sources_current() {
            return Err(ReplaceError::Conflict);
        }
        let mut next = index.clone();
        let mut undo = Vec::with_capacity(self.changed());
        for row in &self.rows {
            if let Some(text) = &row.result {
                let item = &mut next.items[positions[&row.source.path]];
                let original = item.ocr_text.replace(text.clone());
                undo.push(Replacement { source: item.clone(), hits: row.hits, result: original });
            }
        }
        persist(index, &next)?;
        *index = next;
        Ok(Self { rows: undo })
    }

    fn sources_current(&self) -> bool {
        self.rows.iter().all(|row| row.result.is_none() || row.source.check_source().is_ok())
    }

    fn check_index(mut file: &File, current: &HistoryIndex) -> Result<(), ReplaceError> {
        let expected = serde_json::to_vec_pretty(current).map_err(|_| ReplaceError::Write)?;
        let mut disk = Vec::new();
        file.read_to_end(&mut disk).map_err(|_| ReplaceError::Write)?;
        if disk == expected {
            return Ok(());
        }
        // HistoryIndex intentionally ignores newer fields on load. Before
        // replacing the entire file, compare the complete JSON as well.
        // Preserve validation of duplicate known keys and allow reformatting.
        let decoded: HistoryIndex = serde_json::from_slice(&disk).map_err(|_| ReplaceError::Conflict)?;
        if &decoded != current {
            return Err(ReplaceError::Conflict);
        }
        drop(decoded);
        let actual: serde_json::Value = serde_json::from_slice(&disk).map_err(|_| ReplaceError::Conflict)?;
        let expected: serde_json::Value = serde_json::from_slice(&expected).map_err(|_| ReplaceError::Write)?;
        if actual != expected {
            return Err(ReplaceError::Conflict);
        }
        Ok(())
    }

    fn persist(&self, current: &HistoryIndex, next: &HistoryIndex, path: &Path) -> Result<(), ReplaceError> {
        let identity = || fs::symlink_metadata(path).ok().and_then(|m| SourceFile::from_metadata(&m));
        let original = identity().ok_or(ReplaceError::Conflict)?;
        let file = File::open(path).map_err(|_| ReplaceError::Write)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: the descriptor stays open until publication completes.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(ReplaceError::Conflict);
            }
        }
        Self::check_index(&file, current)?;
        let bytes = serde_json::to_vec_pretty(next).map_err(|_| ReplaceError::Write)?;
        let mut conflict = false;
        crate::lumora_doc::write_atomic_with(path, |_, temp| {
            temp.write_all(&bytes)?;
            if identity() != Some(original) || !self.sources_current() {
                conflict = true;
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            Ok(())
        })
        .map_err(|_| if conflict { ReplaceError::Conflict } else { ReplaceError::Write })
    }
}

#[cfg(test)]
mod tests;
