//! Non-destructive archiving. A preview fixes the cutoff and exact targets.
//! A later confirmation must never include new matches or a newly starred row.
use super::{tag_name, HistoryIndex, HistoryItem, HistorySearch, ItemKind, SourceFile};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveRules {
    days: Option<u32>,
    tag: Option<String>,
}

impl std::fmt::Debug for ArchiveRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArchiveRules").field("days", &self.days).field("tagged", &self.tag.is_some()).finish()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ArchiveError {
    InvalidDays,
    InvalidTag,
    Changed,
    Write,
}

impl ArchiveRules {
    pub fn parse(days: &str, tag: &str) -> Result<Self, ArchiveError> {
        let days = days.trim();
        let days = if days.is_empty() {
            None
        } else {
            Some(days.parse::<u32>().ok().filter(|&n| n > 0).ok_or(ArchiveError::InvalidDays)?)
        };
        let tag = if tag.trim().is_empty() {
            None
        } else {
            Some(tag_name(tag).map_err(|_| ArchiveError::InvalidTag)?.to_owned())
        };
        Ok(Self { days, tag })
    }

    pub fn days(&self) -> Option<u32> {
        self.days
    }
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }
    pub fn disabled(&self) -> bool {
        self.days.is_none() && self.tag.is_none()
    }

    pub(super) fn valid(&self) -> bool {
        self.days != Some(0) && self.tag().map_or(true, |tag| tag_name(tag).ok() == Some(tag))
    }

    fn matches(&self, row: &HistoryItem, now: u64) -> bool {
        self.tag().is_some_and(|name| row.tags.contains(name))
            || self
                .days
                .is_some_and(|days| row.created_at != 0 && now.saturating_sub(row.created_at) > u64::from(days) * 86400)
    }

    /// Always review the whole active library, independent of filters or paging.
    pub fn preview(&self, rows: &[HistoryItem], now: u64) -> ArchivePlan {
        let mut targets = Vec::new();
        let mut protected = 0;
        if self.valid() && !self.disabled() {
            for row in rows.iter().filter(|row| !row.archived && self.matches(row, now)) {
                if row.favorite {
                    protected += 1;
                } else {
                    targets.push(Target::from(row));
                }
            }
        }
        ArchivePlan { action: Action::Archive { rules: self.clone(), now }, targets, protected }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Target {
    path: PathBuf,
    document: Option<PathBuf>,
    kind: ItemKind,
    created: u64,
    modified: u64,
    size: u64,
    identity: Option<SourceFile>,
}

impl From<&HistoryItem> for Target {
    fn from(row: &HistoryItem) -> Self {
        Self {
            path: row.path.clone(),
            document: row.document.clone(),
            kind: row.kind,
            created: row.created_at,
            modified: row.modified_at,
            size: row.size_bytes,
            identity: row.file_identity,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Action {
    Archive { rules: ArchiveRules, now: u64 },
    SaveOnly(ArchiveRules),
    Restore,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ArchivePlan {
    action: Action,
    targets: Vec<Target>,
    protected: usize,
}

impl std::fmt::Debug for ArchivePlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArchivePlan").field("count", &self.count()).finish()
    }
}

impl HistorySearch {
    pub fn restore_checked(&self) -> ArchivePlan {
        ArchivePlan {
            action: Action::Restore,
            targets: self.checked_items().filter(|row| row.archived).map(Target::from).collect(),
            protected: 0,
        }
    }
}

impl ArchivePlan {
    pub fn count(&self) -> usize {
        self.targets.len()
    }
    pub fn protected(&self) -> usize {
        self.protected
    }
    pub fn save_only(rules: ArchiveRules) -> Self {
        Self { action: Action::SaveOnly(rules), targets: Vec::new(), protected: 0 }
    }

    /// Caller serializes writes with the history preference queue. Recheck the
    /// actual rows so a concurrent OCR update alone doesn't invalidate review.
    pub fn commit(
        self,
        index: &mut HistoryIndex,
        file: &Path,
        expected: Option<&ArchiveRules>,
    ) -> Result<usize, ArchiveError> {
        let rules = match &self.action {
            Action::Archive { rules, now } => {
                if rules.preview(&index.items, *now).targets != self.targets {
                    return Err(ArchiveError::Changed);
                }
                Some(rules)
            }
            Action::SaveOnly(rules) => Some(rules),
            Action::Restore => None,
        };
        if let Some(rules) = rules {
            if !rules.valid() || expected != Some(&index.archive_rules) {
                return Err(ArchiveError::Changed);
            }
        } else if self.targets.is_empty() {
            return Err(ArchiveError::Changed);
        }
        // Each checked identity must resolve exactly once. Two rows at one
        // path must not compensate for another path disappearing after review.
        let mut paths: HashMap<&Path, Option<&Target>> =
            self.targets.iter().map(|t| (t.path.as_path(), Some(t))).collect();
        let mut slots = Vec::new();
        let archive = rules.is_some();
        for (slot, row) in index.items.iter().enumerate() {
            let Some(entry) = paths.get_mut(row.path.as_path()) else { continue };
            let target = entry.take().ok_or(ArchiveError::Changed)?;
            if row.archived == archive || (archive && row.favorite) || Target::from(row) != *target {
                return Err(ArchiveError::Changed);
            }
            slots.push(slot);
        }
        if slots.len() != self.count() || paths.len() != self.count() {
            return Err(ArchiveError::Changed);
        }
        let previous = index.archive_rules.clone();
        if let Some(rules) = rules {
            index.archive_rules.clone_from(rules);
        }
        for &slot in &slots {
            index.items[slot].archived = archive;
        }
        if index.save(file).is_err() {
            index.archive_rules = previous;
            for slot in slots {
                index.items[slot].archived = !archive;
            }
            return Err(ArchiveError::Write);
        }
        Ok(self.count())
    }
}

#[cfg(test)]
mod tests;
