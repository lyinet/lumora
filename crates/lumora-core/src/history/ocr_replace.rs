//! Literal edits to the indexed text of checked captures. A reverse plan
//! expects the exact committed rows and restores their original strings.

use std::path::Path;

use super::checked_edit::{persist, positions, CommitError};
use super::{browse::indexed_text, CheckedOcr, HistoryIndex, HistoryItem, OCR_TEXT_MAX_CHARS};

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

impl From<CommitError> for ReplaceError {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Conflict => Self::Conflict,
            CommitError::Write => Self::Write,
        }
    }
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
    /// The review queue has already validated the individual edits and the
    /// final length. Reuse the same conflict checks and one-step undo.
    pub(super) fn corrections(source: HistoryItem, result: String, hits: usize) -> Self {
        Self { rows: vec![Replacement { source, hits, result: Some(result) }] }
    }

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
        self.commit(index, |current, next| persist(current, next, path, || self.sources_current()).map_err(Into::into))
    }

    fn commit(
        &self,
        index: &mut HistoryIndex,
        persist: impl FnOnce(&HistoryIndex, &HistoryIndex) -> Result<(), ReplaceError>,
    ) -> Result<Self, ReplaceError> {
        if self.changed() == 0 {
            return Err(ReplaceError::NoChanges);
        }
        let positions = positions(index, self.rows.iter().map(|row| &row.source))?;
        if !self.sources_current() {
            return Err(ReplaceError::Conflict);
        }
        let mut next = index.clone();
        let mut undo = Vec::with_capacity(self.changed());
        for (row, position) in self.rows.iter().zip(positions) {
            if let Some(text) = &row.result {
                let item = &mut next.items[position];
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
}

#[cfg(test)]
mod tests;
