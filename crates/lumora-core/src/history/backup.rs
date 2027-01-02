//! Whole-index transfers. Never use the startup recovery path for an import:
//! missing fields and unsupported versions must not produce an empty library.
use super::{classify, FileClass, HistoryIndex, HistoryItem, ItemKind, SCHEMA_VERSION};
use crate::lumora_doc::{doc_path_for, write_atomic_with};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
mod media;
use media::{Output, Part};
use std::path::{Component, Path};

const FORMAT: &str = "lumora-history";
pub const BACKUP_VERSION: u32 = 2;
pub const EXTENSION: &str = "lumorabackup";
const MAGIC: &[u8; 8] = b"LUMORABK";
const MAX_MANIFEST: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupError {
    Empty,
    Version,
    Corrupt,
    Read,
    Write,
    LiveIndex,
    Changed,
    Rollback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    pub current: usize,
    pub incoming: usize,
    pub conflicts: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    format: String,
    backup_version: u32,
    index: T,
    files: Vec<Vec<Part>>,
}

// FNV-1a detects accidental damage, not authenticity. Payloads are streamed
// independently of the bounded index, including for multi-GB recordings.
const SEED: u64 = 0xcbf29ce484222325;
fn checksum(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

fn names(item: &HistoryItem) -> impl Iterator<Item = &Path> {
    std::iter::once(item.path.as_path()).chain(item.document.as_deref())
}

fn validate(index: &HistoryIndex) -> Result<(), BackupError> {
    if index.schema_version != SCHEMA_VERSION {
        return Err(BackupError::Version);
    }
    if !index.archive_rules.valid() || !super::projects::valid(index) {
        return Err(BackupError::Corrupt);
    }
    if index.items.is_empty() {
        return Err(BackupError::Empty);
    }
    let mut claimed = HashSet::new();
    for item in &index.items {
        let class = match item.kind {
            ItemKind::Screenshot => FileClass::Image,
            ItemKind::Document => FileClass::Document,
            ItemKind::Recording => FileClass::Movie,
        };
        if classify(&item.path) != Some(class)
            || item
                .restored_from
                .as_ref()
                .is_some_and(|p| !p.is_absolute() || p.components().any(|c| c == Component::ParentDir))
            || item
                .document
                .as_ref()
                .is_some_and(|doc| item.kind != ItemKind::Screenshot || *doc != doc_path_for(&item.path))
            || !matches!((item.width_px, item.height_px), (None, None) | (Some(1..), Some(1..)))
            || item.tags.iter().any(|name| super::tag_name(name).is_err())
            || item.ocr_text.as_ref().is_some_and(|s| s.chars().count() > super::OCR_TEXT_MAX_CHARS)
        {
            return Err(BackupError::Corrupt);
        }
        for path in names(item) {
            if !path.is_absolute()
                || path.to_string_lossy().contains('\0')
                || path.components().any(|c| c == Component::ParentDir)
                || !claimed.insert(path)
            {
                return Err(BackupError::Corrupt);
            }
        }
    }
    Ok(())
}

fn check_path(path: &Path, live: &Path) -> Result<(), BackupError> {
    if path == live || fs::canonicalize(path).ok().is_some_and(|p| fs::canonicalize(live).ok().as_ref() == Some(&p)) {
        return Err(BackupError::LiveIndex);
    }
    Ok(())
}

impl HistoryIndex {
    /// Write every indexed row, independent of selection, filters and paging.
    pub fn save_backup(&self, path: &Path, live: &Path) -> Result<usize, BackupError> {
        check_path(path, live)?;
        validate(self)?;
        if path.extension().and_then(|e| e.to_str()) != Some(EXTENSION) {
            return Err(BackupError::Write);
        }
        let mut reason = BackupError::Write;
        write_atomic_with(path, |_, out| {
            out.write_all(MAGIC)?;
            let files =
                self.items.iter().map(|item| media::pack(item, out)).collect::<Result<_, _>>().map_err(|e| {
                    reason = e;
                    std::io::Error::other("backup incomplete")
                })?;
            let envelope = Envelope { format: FORMAT.into(), backup_version: BACKUP_VERSION, index: self, files };
            let bytes = serde_json::to_vec(&envelope)?;
            if bytes.len() as u64 > MAX_MANIFEST {
                return Err(std::io::Error::other("manifest too large"));
            }
            out.write_all(&bytes)?;
            out.write_all(&checksum(SEED, &bytes).to_le_bytes())?;
            out.write_all(&(bytes.len() as u64).to_le_bytes())
        })
        .map_err(|_| reason)?;
        Ok(self.items.len())
    }
}

/// Keep the open handle and the validated manifest through confirmation.
/// Never use an archived directory as a destination or reopen the chosen path.
pub struct Backup {
    file: fs::File,
    manifest: Envelope<HistoryIndex>,
}

fn keys(row: &HistoryItem) -> impl Iterator<Item = std::path::PathBuf> + '_ {
    let origin = row.restored_from.as_deref().unwrap_or(&row.path);
    names(row)
        .map(Path::to_path_buf)
        .chain(std::iter::once(origin.to_owned()))
        .chain(row.document.as_ref().map(|_| doc_path_for(origin)))
}

impl Backup {
    pub fn read(path: &Path, live: &Path) -> Result<Self, BackupError> {
        check_path(path, live)?;
        let mut file = media::open(path)?;
        let size = file.metadata().map_err(|_| BackupError::Read)?.len();
        let mut word = [0; 8];
        file.read_exact(&mut word).map_err(|_| BackupError::Corrupt)?;
        if &word != MAGIC || size < 24 {
            return Err(BackupError::Corrupt);
        }
        file.seek(SeekFrom::End(-16)).map_err(|_| BackupError::Read)?;
        file.read_exact(&mut word).map_err(|_| BackupError::Read)?;
        let expected = u64::from_le_bytes(word);
        file.read_exact(&mut word).map_err(|_| BackupError::Read)?;
        let len = u64::from_le_bytes(word);
        if len > MAX_MANIFEST || len > size - 24 {
            return Err(BackupError::Corrupt);
        }
        file.seek(SeekFrom::Start(size - 16 - len)).map_err(|_| BackupError::Read)?;
        let mut bytes = vec![0; len as usize];
        file.read_exact(&mut bytes).map_err(|_| BackupError::Read)?;
        if checksum(SEED, &bytes) != expected {
            return Err(BackupError::Corrupt);
        }
        let raw: Envelope<serde_json::Value> = serde_json::from_slice(&bytes).map_err(|_| BackupError::Corrupt)?;
        if raw.format != FORMAT {
            return Err(BackupError::Corrupt);
        }
        if raw.backup_version != BACKUP_VERSION
            || raw.index.get("schema_version").and_then(|v| v.as_u64()).is_some_and(|v| v != u64::from(SCHEMA_VERSION))
        {
            return Err(BackupError::Version);
        }
        let index = HistoryIndex::deserialize(&raw.index).map_err(|_| BackupError::Corrupt)?;
        if serde_json::to_value(&index).map_err(|_| BackupError::Corrupt)? != raw.index {
            return Err(BackupError::Corrupt);
        }
        validate(&index)?;
        if index.items.len() != raw.files.len() {
            return Err(BackupError::Corrupt);
        }
        let mut remaining = size - len - 24;
        for (item, parts) in index.items.iter().zip(&raw.files) {
            media::validate_parts(item, parts, &mut remaining)?;
        }
        if remaining != 0 {
            return Err(BackupError::Corrupt);
        }
        file.seek(SeekFrom::Start(8)).map_err(|_| BackupError::Read)?;
        Ok(Self {
            file,
            manifest: Envelope { index, files: raw.files, format: raw.format, backup_version: raw.backup_version },
        })
    }

    fn conflicts(&self, current: &HistoryIndex) -> Vec<bool> {
        let existing: HashSet<_> = current.items.iter().flat_map(keys).collect();
        self.manifest.index.items.iter().map(|row| keys(row).any(|p| existing.contains(&p))).collect()
    }

    pub fn preview(&self, current: &HistoryIndex) -> Preview {
        let conflicts = self.conflicts(current).into_iter().filter(|v| *v).count();
        Preview { current: current.items.len(), incoming: self.manifest.index.items.len(), conflicts }
    }

    pub fn restore(
        mut self,
        current: &mut HistoryIndex,
        path: &Path,
        folder: &Path,
        strategy: Strategy,
    ) -> Result<usize, BackupError> {
        let merge = strategy == Strategy::Merge;
        let conflicts = self.conflicts(current);
        if merge && conflicts.iter().all(|v| *v) {
            return Ok(0);
        }
        let mut candidate = if merge { current.clone() } else { HistoryIndex::default() };
        if merge {
            super::projects::merge_catalog(&mut candidate, &mut self.manifest.index)
                .map_err(|_| BackupError::Corrupt)?;
        } else {
            candidate.archive_rules = self.manifest.index.archive_rules;
            candidate.projects = self.manifest.index.projects;
            candidate.last_project_id = self.manifest.index.last_project_id;
        }
        let before = candidate.items.len();
        let mut output = Output::new(folder)?;
        let result = (|| {
            for (i, (item, parts)) in self.manifest.index.items.into_iter().zip(self.manifest.files).enumerate() {
                if merge && conflicts[i] {
                    for part in parts {
                        part.skip(&mut self.file)?;
                    }
                } else {
                    candidate.items.push(output.extract(&mut self.file, i, item, parts)?);
                }
            }
            candidate.sort();
            output.verify()?;
            candidate.save(path).map_err(|_| BackupError::Write)
        })();
        if let Err(error) = result {
            output.rollback()?;
            return Err(error);
        }
        let added = candidate.items.len() - before;
        *current = candidate;
        Ok(added)
    }
}

#[cfg(test)]
mod tests;
