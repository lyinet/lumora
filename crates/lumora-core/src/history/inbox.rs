//! One decision per screenshot. The prefix of reviewed shots doubles as
//! the undo stack. Only Save publishes the prefix, including new projects.
use super::projects::{self, Project};
use super::{checked_edit, regular_file_identity, tag_name, HistoryIndex, HistoryItem, ItemKind, SourceFile};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    ProjectName,
    ArchivedProject,
    Tag,
    Conflict,
    Write,
}

pub enum Choice<'a> {
    Project(&'a str),
    Tag(&'a str),
    Favorite,
    Archive,
    Skip,
}

enum Step {
    Project { id: u64, created: bool },
    Tag(String),
    Favorite,
    Archive,
    Skip,
}

fn eligible(row: &HistoryItem) -> bool {
    row.kind == ItemKind::Screenshot
        && !row.archived
        && !row.favorite
        && row.tags.is_empty()
        && row.project_ids.is_empty()
}

/// Keep only what the card displays and what identifies the file. OCR
/// backfill and notes can change independently while the inbox is open.
pub struct Shot {
    pub path: PathBuf,
    pub created_at: u64,
    pub size_bytes: u64,
    modified_at: u64,
    identity: Option<SourceFile>,
}

impl Shot {
    fn matches(&self, row: &HistoryItem) -> bool {
        eligible(row)
            && self.created_at == row.created_at
            && self.modified_at == row.modified_at
            && self.size_bytes == row.size_bytes
            && self.identity == row.file_identity
    }

    fn current(&self) -> bool {
        self.identity.is_some() && self.identity == regular_file_identity(&self.path)
    }

    /// Never display a replacement under the previous file's caption.
    pub fn preview<T>(&self, decode: impl FnOnce(&Path) -> Option<T>) -> Option<T> {
        if !self.current() {
            return None;
        }
        decode(&self.path).filter(|_| self.current())
    }
}

pub struct Inbox {
    shots: Vec<Shot>,
    steps: Vec<Step>,
    skipped: usize,
    projects: Vec<Project>,
    original_count: usize,
    original_last: u64,
    tags: BTreeSet<String>,
}

impl Inbox {
    pub fn new(index: &HistoryIndex) -> Result<Self, Error> {
        if !projects::valid(index) {
            return Err(Error::Conflict);
        }
        let mut paths = HashSet::new();
        let mut shots = Vec::new();
        let mut tags = BTreeSet::new();
        for row in &index.items {
            if !paths.insert(&row.path) {
                return Err(Error::Conflict);
            }
            tags.extend(row.tags.iter().cloned());
            if eligible(row) {
                shots.push(Shot {
                    path: row.path.clone(),
                    created_at: row.created_at,
                    size_bytes: row.size_bytes,
                    modified_at: row.modified_at,
                    identity: row.file_identity,
                });
            }
        }
        shots.sort_unstable_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.path.cmp(&b.path)));
        Ok(Self {
            shots,
            steps: Vec::new(),
            skipped: 0,
            projects: index.projects.clone(),
            original_count: index.projects.len(),
            original_last: projects::last_id(index),
            tags,
        })
    }

    pub fn total(&self) -> usize {
        self.shots.len()
    }

    pub fn reviewed(&self) -> usize {
        self.steps.len()
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn changed(&self) -> usize {
        self.reviewed() - self.skipped
    }

    pub fn current(&self) -> Option<&Shot> {
        self.shots.get(self.reviewed())
    }

    pub fn project_names(&self) -> Vec<&str> {
        let mut active: Vec<_> = self.projects.iter().filter(|p| !p.archived).collect();
        active.sort_by_cached_key(|p| (!p.pinned, p.name.to_lowercase()));
        active.into_iter().map(|p| p.name.as_str()).collect()
    }

    pub fn tag_names(&self) -> Vec<&str> {
        let mut names: BTreeSet<_> = self.tags.iter().map(String::as_str).collect();
        for step in &self.steps {
            if let Step::Tag(tag) = step {
                names.insert(tag);
            }
        }
        names.into_iter().collect()
    }

    fn project(&mut self, name: &str) -> Result<Step, Error> {
        if !projects::valid_name(name) {
            return Err(Error::ProjectName);
        }
        let folded = name.to_lowercase();
        if let Some(p) = self.projects.iter().find(|p| p.name.to_lowercase() == folded) {
            if p.archived {
                return Err(Error::ArchivedProject);
            }
            return Ok(Step::Project { id: p.id, created: false });
        }
        let id = self
            .original_last
            .checked_add((self.projects.len() - self.original_count) as u64 + 1)
            .ok_or(Error::Conflict)?;
        self.projects.push(Project { id, name: name.to_owned(), pinned: false, archived: false });
        Ok(Step::Project { id, created: true })
    }

    pub fn advance(&mut self, choice: Choice<'_>) -> Result<(), Error> {
        if self.current().is_none() {
            return Err(Error::Conflict);
        }
        let step = match choice {
            Choice::Project(name) => self.project(name.trim())?,
            Choice::Tag(input) => Step::Tag(tag_name(input).map_err(|_| Error::Tag)?.to_owned()),
            Choice::Favorite => Step::Favorite,
            Choice::Archive => Step::Archive,
            Choice::Skip => {
                self.skipped += 1;
                Step::Skip
            }
        };
        self.steps.push(step);
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        match self.steps.pop() {
            None => return false,
            Some(Step::Skip) => self.skipped -= 1,
            // All later references have already been undone.
            Some(Step::Project { created: true, .. }) => {
                self.projects.pop();
            }
            _ => {}
        }
        true
    }

    /// Resolve only changed paths against the live index. New arrivals and
    /// skipped rows must neither be touched nor invalidate unrelated decisions.
    pub fn save(self, index: &mut HistoryIndex, file: &Path) -> Result<usize, Error> {
        let count = self.changed();
        if count == 0 {
            return Ok(0);
        }
        let edits: HashMap<_, _> = self
            .shots
            .iter()
            .zip(&self.steps)
            .filter(|(_, step)| !matches!(step, Step::Skip))
            .map(|(shot, step)| (&shot.path, (shot, step)))
            .collect();
        let mut next = index.clone();
        if self.steps.iter().any(|s| matches!(s, Step::Project { .. })) {
            if index.projects != self.projects[..self.original_count] || projects::last_id(index) != self.original_last
            {
                return Err(Error::Conflict);
            }
            if self.projects.len() > self.original_count {
                next.last_project_id = self.projects.last().map(|p| p.id);
                next.projects = self.projects;
            }
        }
        let mut found = HashSet::new();
        for row in &mut next.items {
            let Some(&(shot, step)) = edits.get(&row.path) else { continue };
            if !shot.matches(row) || !found.insert(&shot.path) {
                return Err(Error::Conflict);
            }
            match step {
                Step::Project { id, .. } => {
                    row.project_ids.insert(*id);
                }
                Step::Tag(name) => {
                    row.set_tag(name, true);
                }
                Step::Favorite => row.favorite = true,
                Step::Archive => row.archived = true,
                Step::Skip => unreachable!(),
            }
        }
        if found.len() != count {
            return Err(Error::Conflict);
        }
        next.sort();
        checked_edit::persist(index, &next, file, || edits.values().all(|(shot, _)| shot.current())).map_err(
            |error| match error {
                checked_edit::CommitError::Conflict => Error::Conflict,
                checked_edit::CommitError::Write => Error::Write,
            },
        )?;
        *index = next;
        Ok(count)
    }
}

#[cfg(test)]
mod tests;
