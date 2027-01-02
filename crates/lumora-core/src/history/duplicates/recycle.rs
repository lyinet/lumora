//! Reversible cleanup transactions. Keep the actual Finder destinations
//! in memory, including separate receipts for editable siblings.
use super::super::checked_edit::{persist, CommitError};
use super::super::rename::move_exclusive;
use super::{
    checksum, doc_path_for, fs, io, owners, HashSet, HistoryIndex, HistoryItem, Path, PathBuf, Plan, SourceFile,
    TrashMove,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupError {
    Changed,
    Trash,
    Save,
    /// At least one file may need manual recovery from the system Trash.
    Recovery,
}

impl From<CommitError> for CleanupError {
    fn from(error: CommitError) -> Self {
        match error {
            CommitError::Conflict => Self::Changed,
            CommitError::Write => Self::Save,
        }
    }
}

struct Transfer {
    original: PathBuf,
    trash: PathBuf,
    identity: SourceFile,
    digest: u64,
}

fn vacant(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

impl Transfer {
    fn ready(&self) -> bool {
        vacant(&self.original) && checksum(&self.trash, self.identity) == Some(self.digest)
    }

    fn move_back(&self) -> bool {
        self.ready() && move_exclusive(&self.trash, &self.original).is_ok()
    }

    fn return_to_trash(&self) -> bool {
        checksum(&self.original, self.identity) == Some(self.digest)
            && move_exclusive(&self.original, &self.trash).is_ok()
    }
}

/// Try every compensation even when one original name has become occupied.
fn compensate(files: &[Transfer], reverse: fn(&Transfer) -> bool, error: CleanupError) -> CleanupError {
    let mut result = error;
    for file in files.iter().rev() {
        if !reverse(file) {
            result = CleanupError::Recovery;
        }
    }
    result
}

pub struct CleanupBatch {
    rows: Vec<(usize, HistoryItem)>,
    files: Vec<Transfer>,
    sorted: bool,
}

impl Plan {
    /// Run under the shared index lock, only after reviewing the exact list.
    /// An ordinary failure reverses earlier moves, including half a PNG/doc pair.
    pub fn recycle(
        self,
        index: &mut HistoryIndex,
        path: &Path,
        mut trash: impl FnMut(&Path) -> TrashMove,
    ) -> Result<CleanupBatch, CleanupError> {
        let targets: HashSet<_> = self.targets().map(|item| &item.path).collect();
        if targets.is_empty() || targets.len() != self.targets().count() {
            return Err(CleanupError::Changed);
        }
        let mut next = index.clone();
        let mut rows = Vec::with_capacity(targets.len());
        let mut position = 0;
        next.items.retain(|row| {
            let remove = targets.contains(&row.path);
            if remove {
                rows.push((position, row.clone()));
            }
            position += 1;
            !remove
        });
        if rows.len() != targets.len() {
            return Err(CleanupError::Changed);
        }
        let mut files = Vec::new();
        let mut failure = None;
        let result = persist(index, &next, path, || {
            let counts = owners(&index.items);
            // An OCR edit invalidates the joint comparison even if no bytes
            // on disk changed. Recheck protection and every keeper as well.
            let current = |m: &super::Member, deleting| {
                index.get(&m.item.path) == Some(&m.item) && m.current(index, &counts, deleting) && m.contents_match()
            };
            for (keeper, members) in &self.groups {
                if targets.contains(&keeper.item.path)
                    || !current(keeper, false)
                    || !members.iter().all(|m| current(m, true))
                {
                    return false;
                }
            }
            for (keeper, members) in &self.groups {
                for member in members {
                    if !current(keeper, false) || !current(member, true) {
                        return false;
                    }
                    let Some(contents) = member.contents else { return false };
                    let image = (&member.item.path, member.files.image, contents.image);
                    let doc = member
                        .item
                        .document
                        .as_ref()
                        .zip(member.files.document)
                        .zip(contents.document)
                        .map(|((path, id), digest)| (path, id, digest));
                    for (original, identity, digest) in std::iter::once(image).chain(doc) {
                        if checksum(original, identity) != Some(digest) {
                            return false;
                        }
                        match trash(original) {
                            TrashMove::Moved(Some(destination)) => {
                                files.push(Transfer {
                                    original: original.clone(),
                                    trash: destination,
                                    identity,
                                    digest,
                                });
                            }
                            other => {
                                failure = Some(match other {
                                    TrashMove::Failed => CleanupError::Trash,
                                    TrashMove::Moved(_) => CleanupError::Recovery,
                                });
                                return false;
                            }
                        }
                    }
                }
            }
            files.iter().all(Transfer::ready)
                && self.groups.iter().all(|(keeper, _)| current(keeper, false))
                // A newly saved sibling has no Trash receipt. Recheck both
                // original names after the last move and all checksum reads,
                // before publishing a batch that would already fail undo.
                && self.targets().all(|row| vacant(&row.path) && vacant(&doc_path_for(&row.path)))
        });
        if let Err(error) = result {
            return Err(compensate(&files, Transfer::move_back, failure.unwrap_or_else(|| error.into())));
        }
        let sorted = index.items.windows(2).all(|pair| !pair[0].cmp_newest_first(&pair[1]).is_gt());
        *index = next;
        Ok(CleanupBatch { rows, files, sorted })
    }
}

impl CleanupBatch {
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    pub fn items(&self) -> impl Iterator<Item = &HistoryItem> {
        self.rows.iter().map(|(_, row)| row)
    }

    /// Refuse the entire undo before moving anything if even one destination
    /// is occupied. The receipt stays usable after a recoverable conflict.
    pub fn restore(&self, index: &mut HistoryIndex, path: &Path) -> Result<(), CleanupError> {
        let mut next = index.clone();
        let claimed: HashSet<_> =
            index.items.iter().flat_map(|item| std::iter::once(&item.path).chain(&item.document)).collect();
        let projects: HashSet<_> = index.projects.iter().map(|p| p.id).collect();
        for (position, row) in &self.rows {
            if claimed.contains(&row.path) || claimed.contains(&doc_path_for(&row.path)) {
                return Err(CleanupError::Changed);
            }
            // A project may have been deleted while the capture was in Trash.
            let mut row = row.clone();
            row.project_ids.retain(|id| projects.contains(id));
            if self.sorted {
                next.items.push(row);
            } else {
                // An imported or manually ordered index must round-trip in
                // its own order, even when that differs from display order.
                next.items.insert((*position).min(next.items.len()), row);
            }
        }
        // Preserve independent new captures, stars and edits added since cleanup.
        if self.sorted {
            next.sort();
        }
        let mut restored = 0;
        let result = persist(index, &next, path, || {
            if !self.files.iter().all(Transfer::ready) || !self.items().all(|row| vacant(&doc_path_for(&row.path))) {
                return false;
            }
            for file in &self.files {
                if !file.move_back() {
                    return false;
                }
                restored += 1;
            }
            self.files.iter().all(|f| checksum(&f.original, f.identity) == Some(f.digest))
                && self.items().all(|row| row.document.is_some() || vacant(&doc_path_for(&row.path)))
        });
        if let Err(error) = result {
            return Err(compensate(&self.files[..restored], Transfer::return_to_trash, error.into()));
        }
        *index = next;
        Ok(())
    }
}
