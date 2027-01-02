//! Projects are manual, many-to-many collections. Only IDs live on the rows,
//! so renaming or archiving a project never changes a capture or its files.
use super::{checked_edit, HistoryIndex, HistoryItem, ItemKind, SourceFile};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Name,
    Duplicate,
    Archived,
    Conflict,
    Write,
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.trim() == name && !name.chars().any(char::is_control) && name.chars().count() <= 64
}

pub(super) fn valid(index: &HistoryIndex) -> bool {
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    index
        .projects
        .iter()
        .all(|p| p.id != 0 && ids.insert(p.id) && valid_name(&p.name) && names.insert(p.name.to_lowercase()))
        && index.items.iter().all(|row| {
            row.project_ids.is_empty()
                || (row.kind != ItemKind::Recording && row.project_ids.iter().all(|id| ids.contains(id)))
        })
}

pub(super) fn last_id(index: &HistoryIndex) -> u64 {
    index.projects.iter().map(|p| p.id).chain(index.last_project_id).max().unwrap_or(0)
}

/// Backup IDs are local to the source library. Merge by name, keeping local
/// pin/archive preferences, and remap links before extracting any media.
pub(super) fn merge_catalog(local: &mut HistoryIndex, incoming: &mut HistoryIndex) -> Result<(), Error> {
    if !valid(local) {
        return Err(Error::Conflict);
    }
    let mut names: HashMap<_, _> = local.projects.iter().map(|p| (p.name.to_lowercase(), p.id)).collect();
    let mut mapping = HashMap::new();
    let mut last = last_id(local);
    for mut project in incoming.projects.drain(..) {
        let source = project.id;
        let name = project.name.to_lowercase();
        let target = if let Some(&id) = names.get(&name) {
            id
        } else {
            last = last.checked_add(1).ok_or(Error::Conflict)?;
            local.last_project_id = Some(last);
            project.id = last;
            local.projects.push(project);
            names.insert(name, last);
            last
        };
        mapping.insert(source, target);
    }
    for row in &mut incoming.items {
        row.project_ids = row
            .project_ids
            .iter()
            .map(|id| mapping.get(id).copied().ok_or(Error::Conflict))
            .collect::<Result<_, _>>()?;
    }
    Ok(())
}

/// A compact, editable projection. Keep OCR text and annotations out of the
/// dialog. Check the original links at publication without rejecting OCR updates.
pub struct Member {
    pub path: PathBuf,
    pub created_at: u64,
    pub size_bytes: u64,
    pub checked: bool,
    kind: ItemKind,
    identity: Option<SourceFile>,
    original: BTreeSet<u64>,
    ids: BTreeSet<u64>,
}

impl Member {
    fn matches(&self, row: &HistoryItem) -> bool {
        self.path == row.path
            && self.kind == row.kind
            && self.created_at == row.created_at
            && self.size_bytes == row.size_bytes
            && self.identity == row.file_identity
            && self.original == row.project_ids
    }
}

pub struct View<'a> {
    pub members: Vec<&'a Member>,
    pub total_bytes: u64,
    pub can_add: bool,
    pub can_remove: bool,
}

pub struct Workspace {
    original: Vec<Project>,
    original_last: u64,
    last: u64,
    projects: Vec<Project>,
    rows: Vec<Member>,
    checked: usize,
}

impl Workspace {
    /// Checked paths come from the filtered grid, members from the entire
    /// library. A document can hold links for a temporarily missing PNG.
    pub fn new(index: &HistoryIndex, checked: &[PathBuf]) -> Result<Self, Error> {
        let mut paths = HashSet::new();
        let mut selection: HashSet<_> = checked.iter().collect();
        if !valid(index) || selection.len() != checked.len() {
            return Err(Error::Conflict);
        }
        let mut rows = Vec::with_capacity(index.items.len());
        for item in &index.items {
            let selected = selection.remove(&item.path);
            if !paths.insert(&item.path) || (selected && item.kind != ItemKind::Screenshot) {
                return Err(Error::Conflict);
            }
            rows.push(Member {
                path: item.path.clone(),
                created_at: item.created_at,
                size_bytes: item.size_bytes,
                checked: selected,
                kind: item.kind,
                identity: item.file_identity,
                original: item.project_ids.clone(),
                ids: item.project_ids.clone(),
            });
        }
        if !selection.is_empty() {
            return Err(Error::Conflict);
        }
        let last = last_id(index);
        Ok(Self {
            original: index.projects.clone(),
            original_last: last,
            last,
            projects: index.projects.clone(),
            rows,
            checked: checked.len(),
        })
    }

    pub fn checked(&self) -> usize {
        self.checked
    }

    pub fn changed(&self) -> bool {
        self.original != self.projects || self.rows.iter().any(|row| row.original != row.ids)
    }

    pub fn ordered(&self) -> Vec<&Project> {
        let mut list: Vec<_> = self.projects.iter().collect();
        list.sort_by_cached_key(|p| (p.archived, !p.pinned, p.name.to_lowercase()));
        list
    }

    pub fn view(&self, id: u64) -> Result<View<'_>, Error> {
        let project = self.projects.iter().find(|p| p.id == id).ok_or(Error::Conflict)?;
        let mut members: Vec<_> =
            self.rows.iter().filter(|row| row.kind == ItemKind::Screenshot && row.ids.contains(&id)).collect();
        members.sort_unstable_by_key(|row| (std::cmp::Reverse(row.created_at), &row.path));
        let total_bytes = members.iter().fold(0u64, |sum, row| sum.saturating_add(row.size_bytes));
        let selected = members.iter().filter(|row| row.checked).count();
        Ok(View {
            members,
            total_bytes,
            can_add: !project.archived && selected < self.checked,
            can_remove: !project.archived && selected > 0,
        })
    }

    fn project(&mut self, id: u64) -> Result<&mut Project, Error> {
        self.projects.iter_mut().find(|p| p.id == id).ok_or(Error::Conflict)
    }

    pub fn name(&mut self, id: Option<u64>, input: &str) -> Result<u64, Error> {
        let name = input.trim();
        if !valid_name(name) {
            return Err(Error::Name);
        }
        let folded = name.to_lowercase();
        if self.projects.iter().any(|p| Some(p.id) != id && p.name.to_lowercase() == folded) {
            return Err(Error::Duplicate);
        }
        if let Some(id) = id {
            self.project(id)?.name = name.to_owned();
            return Ok(id);
        }
        let id = self.last.checked_add(1).ok_or(Error::Conflict)?;
        self.last = id;
        self.projects.push(Project { id, name: name.to_owned(), pinned: false, archived: false });
        Ok(id)
    }

    pub fn pin(&mut self, id: u64, pinned: bool) -> Result<(), Error> {
        self.project(id)?.pinned = pinned;
        Ok(())
    }

    pub fn archive(&mut self, id: u64, archived: bool) -> Result<(), Error> {
        self.project(id)?.archived = archived;
        Ok(())
    }

    pub fn set_membership(&mut self, id: u64, present: bool) -> Result<(), Error> {
        if self.project(id)?.archived {
            return Err(Error::Archived);
        }
        for row in self.rows.iter_mut().filter(|row| row.checked) {
            if present {
                row.ids.insert(id);
            } else {
                row.ids.remove(&id);
            }
        }
        Ok(())
    }

    pub fn delete(&mut self, id: u64) -> Result<(), Error> {
        let at = self.projects.iter().position(|p| p.id == id).ok_or(Error::Conflict)?;
        self.projects.remove(at);
        for row in &mut self.rows {
            row.ids.remove(&id);
        }
        Ok(())
    }

    /// Save catalog and links as one atomic edit, under the shared index lock.
    pub fn save(self, index: &mut HistoryIndex, file: &Path) -> Result<(), Error> {
        if last_id(index) != self.original_last
            || index.projects != self.original
            || index.items.len() != self.rows.len()
            || !self.rows.iter().zip(&index.items).all(|(source, row)| source.matches(row))
        {
            return Err(Error::Conflict);
        }
        if !self.changed() {
            return Ok(());
        }
        let mut next = index.clone();
        next.projects = self.projects;
        next.last_project_id = Some(self.last);
        let mut added = Vec::new();
        for (draft, item) in self.rows.into_iter().zip(&mut next.items) {
            if !draft.ids.is_subset(&draft.original) {
                added.push((draft.path, draft.identity));
            }
            item.project_ids = draft.ids;
        }
        // Loading history normalizes row order. Write that same order so a
        // second edit after reopening compares against an identical index.
        next.sort();
        checked_edit::persist(index, &next, file, || {
            added.iter().all(|(path, identity)| SourceFile::of(path) == *identity)
        })
        .map_err(|e| match e {
            checked_edit::CommitError::Conflict => Error::Conflict,
            checked_edit::CommitError::Write => Error::Write,
        })?;
        *index = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
