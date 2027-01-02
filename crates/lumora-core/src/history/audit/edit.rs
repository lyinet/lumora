use super::{Action, File, Files, HistoryItem, Issue, Queue};
use crate::history::checked_edit::{persist, positions, CommitError};
use crate::history::{duplicates, regular_file_identity, tag_name, HistoryIndex};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Conflict,
    Write,
    InvalidTag,
}

impl From<CommitError> for Error {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Conflict => Self::Conflict,
            CommitError::Write => Self::Write,
        }
    }
}

/// The same optimistic write protocol as tag-rule undo. Keep the reviewed
/// row and its exact committed replacement, never a copy of the entire index.
pub struct Receipt {
    issue: Issue,
    after: Option<Arc<HistoryItem>>,
}

fn unique(index: &HistoryIndex, row: &HistoryItem, present: bool) -> bool {
    let mut found = 0;
    for other in &index.items {
        if other.path == row.path {
            found += 1;
        } else if other.document.as_ref() == Some(&row.path)
            || row.document.as_ref().is_some_and(|d| other.path == *d || other.document.as_ref() == Some(d))
        {
            return false;
        }
    }
    found == usize::from(present)
}

impl Issue {
    fn current(&self) -> bool {
        Files::read(&self.row) == self.files
    }

    fn duplicate_matches(&self, index: &HistoryIndex) -> bool {
        let Some(keep) = self.keeper() else { return true };
        let Some(id) = keep.file_identity else { return false };
        if !unique(index, keep, true)
            || !index.get(&keep.path).is_some_and(|r| {
                !r.archived && r.file_identity == Some(id) && r.kind == keep.kind && r.created_at == keep.created_at
            })
            || self.size() != Some(id.len)
            || regular_file_identity(&keep.path) != Some(id)
        {
            return false;
        }
        duplicates::equal_bytes(&self.row.path, &keep.path, id.len).unwrap_or(false)
            && regular_file_identity(&keep.path) == Some(id)
    }
}

impl Queue {
    /// On failure the front stays available for a retry or an explicit skip.
    pub fn apply_next(&mut self, index: &mut HistoryIndex, path: &Path, tag: &str) -> Result<Receipt, Error> {
        let issue = self.pending.front().ok_or(Error::Conflict)?;
        let row = issue.item();
        let position = positions(index, std::iter::once(row))?[0];
        if !unique(index, row, true) || !issue.current() {
            return Err(Error::Conflict);
        }
        let mut next = index.clone();
        let updated = &mut next.items[position];
        let after = match issue.action {
            Action::ForgetMissing if issue.files.png == File::Missing && issue.files.document == File::Missing => {
                next.items.remove(position);
                None
            }
            Action::UnlinkDocument if issue.files.document == File::Missing => {
                updated.document = None;
                updated.verify_source(updated.file_identity);
                Some(Arc::new(updated.clone()))
            }
            Action::AddTag if updated.tags.is_empty() => {
                let tag = tag_name(tag).map_err(|_| Error::InvalidTag)?;
                updated.set_tag(tag, true);
                Some(Arc::new(updated.clone()))
            }
            Action::Archive if !updated.favorite => {
                updated.archived = true;
                Some(Arc::new(updated.clone()))
            }
            _ => return Err(Error::Conflict),
        };
        persist(index, &next, path, || issue.current() && issue.duplicate_matches(index) && issue.current())?;
        *index = next;
        let issue = self.pending.pop_front().unwrap();
        self.applied += 1;
        // Unlink, tag and archive are distinct steps for the same screenshot.
        // Only advance snapshots that shared this exact reviewed row.
        if let Some(new) = &after {
            for later in &mut self.pending {
                if Arc::ptr_eq(&later.row, &issue.row) {
                    later.row = new.clone();
                }
            }
        }
        Ok(Receipt { issue, after })
    }
}

impl Receipt {
    pub fn issue(&self) -> &Issue {
        &self.issue
    }

    pub fn undo(&self, index: &mut HistoryIndex, path: &Path) -> Result<(), Error> {
        let original = self.issue.item();
        if !unique(index, original, self.after.is_some()) || !self.issue.current() {
            return Err(Error::Conflict);
        }
        let mut next = index.clone();
        if let Some(after) = &self.after {
            let position = positions(index, std::iter::once(after.as_ref()))?[0];
            next.items[position] = original.clone();
        } else {
            if !original.project_ids.iter().all(|id| index.projects.iter().any(|p| p.id == *id)) {
                return Err(Error::Conflict);
            }
            next.items.push(original.clone());
            next.sort();
        }
        persist(index, &next, path, || self.issue.current())?;
        *index = next;
        Ok(())
    }
}
