//! Extract literal candidates from checked indexed OCR. Only a confirmed
//! subset may reach the clipboard or an atomic note update.
mod scan;
mod workbench;
pub use workbench::Workbench;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::Path;

use super::checked_edit::{persist, positions, CommitError};
use super::{browse::indexed_text, CheckedOcr, HistoryIndex, HistoryItem};
use crate::i18n::Msg;

pub const MAX_ENTITIES: usize = 512;
const MAX_INPUT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Link,
    Email,
    Date,
    Amount,
    Code,
    TableRow,
}

impl Kind {
    pub fn label(self) -> Msg {
        match self {
            Self::Link => Msg::HistoryEntitiesLink,
            Self::Email => Msg::HistoryEntitiesEmail,
            Self::Date => Msg::HistoryEntitiesDate,
            Self::Amount => Msg::HistoryEntitiesAmount,
            Self::Code => Msg::WorkbenchCode,
            Self::TableRow => Msg::WorkbenchTableRow,
        }
    }
}

struct Candidate {
    source: usize,
    kind: Kind,
    value: String,
}

pub struct EntityPlan {
    checked: CheckedOcr,
    rows: Vec<Candidate>,
}

impl EntityPlan {
    pub fn preview(checked: CheckedOcr) -> Result<Self, Msg> {
        let mut rows = Vec::new();
        let mut remaining = MAX_INPUT;
        for (source, item) in checked.0.iter().enumerate() {
            let Some(text) = indexed_text(item) else { continue };
            remaining = remaining.checked_sub(text.len()).ok_or(Msg::HistoryEntitiesLarge)?;
            // Retain the first exact occurrence per capture. Identical values
            // on different captures must stay independently selectable.
            let mut seen = HashSet::new();
            for (kind, value) in scan::entities(text) {
                if seen.insert((kind, value)) {
                    if rows.len() == MAX_ENTITIES {
                        return Err(Msg::HistoryEntitiesLarge);
                    }
                    rows.push(Candidate { source, kind, value: value.to_owned() });
                }
            }
        }
        if rows.is_empty() {
            return Err(Msg::HistoryEntitiesNoMatches);
        }
        Ok(Self { checked, rows })
    }

    pub fn checked_count(&self) -> usize {
        self.checked.0.len()
    }

    /// Source position disambiguates same-named captures on different pages.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = (usize, &HistoryItem, Kind, &str)> {
        self.rows.iter().map(|row| (row.source + 1, &self.checked.0[row.source], row.kind, row.value.as_str()))
    }

    pub fn confirm(self, included: &[bool]) -> Result<Confirmed, Msg> {
        if included.len() != self.rows.len() {
            return Err(Msg::HistoryEntitiesConflict);
        }
        let mut groups = Vec::new();
        let mut rows = self.rows.into_iter().zip(included).peekable();
        for (i, item) in self.checked.0.into_iter().enumerate() {
            let mut values = Vec::new();
            while let Some((row, &keep)) = rows.next_if(|(row, _)| row.source == i) {
                if keep {
                    values.push(row.value);
                }
            }
            if !values.is_empty() {
                groups.push((item, values));
            }
        }
        if groups.is_empty() {
            return Err(Msg::HistoryEntitiesExcluded);
        }
        Ok(Confirmed(groups))
    }
}

/// Deliberately no Debug implementation for OCR values or source paths.
pub struct Confirmed(Vec<(HistoryItem, Vec<String>)>);

impl Confirmed {
    fn sources_current(&self) -> bool {
        self.0.iter().all(|(item, _)| item.check_source().is_ok())
    }

    fn validate(&self, index: &HistoryIndex) -> Result<Vec<usize>, Msg> {
        let positions =
            positions(index, self.0.iter().map(|(item, _)| item)).map_err(|_| Msg::HistoryEntitiesConflict)?;
        if !self.sources_current() {
            return Err(Msg::HistoryEntitiesConflict);
        }
        Ok(positions)
    }

    pub fn copy_text(&self, index: &HistoryIndex) -> Result<String, Msg> {
        self.validate(index)?;
        Ok(self.0.iter().flat_map(|(_, values)| values.iter().map(String::as_str)).collect::<Vec<_>>().join("\n"))
    }

    /// Keep existing note bytes intact. Appending the same set twice is a no-op.
    pub fn append_notes(&self, index: &mut HistoryIndex, path: &Path) -> Result<usize, Msg> {
        let positions = self.validate(index)?;
        let mut next = index.clone();
        let mut changed = 0;
        for ((_, values), position) in self.0.iter().zip(positions) {
            let note = &mut next.items[position].details.note;
            let before = note.len();
            let existing: HashSet<_> = index.items[position].details.note.lines().map(str::trim).collect();
            for value in values {
                // A structured note is one block. Match complete lines and
                // preserve repeated table rows and indentation inside it.
                let present = if value.contains('\n') {
                    format!("\n{note}\n").contains(&format!("\n{value}\n"))
                } else {
                    existing.contains(value.as_str())
                };
                if present {
                    continue;
                }
                if !note.is_empty() && !note.ends_with('\n') {
                    note.push('\n');
                }
                note.push_str(value);
            }
            changed += usize::from(note.len() != before);
        }
        if changed == 0 {
            return Ok(0);
        }
        persist(index, &next, path, || self.sources_current()).map_err(|error| match error {
            CommitError::Conflict => Msg::HistoryEntitiesConflict,
            CommitError::Write => Msg::HistoryEntitiesFailed,
        })?;
        *index = next;
        Ok(changed)
    }
}
