//! Shared optimistic checks for edits reviewed against frozen history rows.
//! The caller holds the in-process index lock until the candidate is published.
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use super::{HistoryIndex, HistoryItem, SourceFile};

pub(super) enum CommitError {
    Conflict,
    Write,
}

/// Return index positions in the same order as the preview. Reject missing,
/// modified or ambiguous paths, even for reviewed rows with zero matches.
pub(super) fn positions<'a>(
    index: &HistoryIndex,
    sources: impl ExactSizeIterator<Item = &'a HistoryItem>,
) -> Result<Vec<usize>, CommitError> {
    let mut result = vec![None; sources.len()];
    let lookup: HashMap<_, _> = sources.enumerate().map(|(i, row)| (&row.path, (i, row))).collect();
    for (at, row) in index.items.iter().enumerate() {
        if let Some(&(i, expected)) = lookup.get(&row.path) {
            if row != expected || result[i].replace(at).is_some() {
                return Err(CommitError::Conflict);
            }
        }
    }
    result.into_iter().collect::<Option<_>>().ok_or(CommitError::Conflict)
}

fn check_index(mut file: &File, current: &HistoryIndex) -> Result<(), CommitError> {
    let expected = serde_json::to_vec_pretty(current).map_err(|_| CommitError::Write)?;
    let mut disk = Vec::new();
    file.read_to_end(&mut disk).map_err(|_| CommitError::Write)?;
    if disk == expected {
        return Ok(());
    }
    // HistoryIndex intentionally ignores newer fields on load. Before
    // replacing the entire file, compare the complete JSON as well.
    // Preserve validation of duplicate known keys and allow reformatting.
    let decoded: HistoryIndex = serde_json::from_slice(&disk).map_err(|_| CommitError::Conflict)?;
    if &decoded != current {
        return Err(CommitError::Conflict);
    }
    drop(decoded);
    let actual: serde_json::Value = serde_json::from_slice(&disk).map_err(|_| CommitError::Conflict)?;
    let expected: serde_json::Value = serde_json::from_slice(&expected).map_err(|_| CommitError::Write)?;
    if actual != expected {
        return Err(CommitError::Conflict);
    }
    Ok(())
}

pub(super) fn persist(
    current: &HistoryIndex,
    next: &HistoryIndex,
    path: &Path,
    sources_current: impl FnOnce() -> bool,
) -> Result<(), CommitError> {
    let identity = || fs::symlink_metadata(path).ok().and_then(|m| SourceFile::from_metadata(&m));
    let original = identity().ok_or(CommitError::Conflict)?;
    let file = File::open(path).map_err(|_| CommitError::Write)?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor stays open until publication completes.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(CommitError::Conflict);
        }
    }
    check_index(&file, current)?;
    let bytes = serde_json::to_vec_pretty(next).map_err(|_| CommitError::Write)?;
    let mut conflict = false;
    crate::lumora_doc::write_atomic_with(path, |_, temp| {
        temp.write_all(&bytes)?;
        // A cleanup transaction may move several files while the index
        // lock is held. Detect an external replacement during that work.
        if identity() != Some(original) || !sources_current() || identity() != Some(original) {
            conflict = true;
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(())
    })
    .map_err(|_| if conflict { CommitError::Conflict } else { CommitError::Write })
}
