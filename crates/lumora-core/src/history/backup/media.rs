//! Media entries have typed roles. The only names taken from the manifest
//! are one validated primary leaf and generated tutorial image leaves.
use super::{checksum, BackupError, HistoryItem, ItemKind, SEED};
use crate::history::{recording_sidecars, SourceFile};
use crate::lumora_doc::doc_path_for;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use BackupError::{Changed, Corrupt, Read as Unreadable, Write as Unwritable};

#[derive(Serialize, Deserialize, PartialEq, Eq, Hash)]
enum Role {
    Primary,
    Document,
    Events,
    Steps,
    Transcript,
    Image(String),
}

impl Role {
    fn path(&self, path: &Path, kind: ItemKind) -> Result<PathBuf, BackupError> {
        match (self, kind) {
            (Self::Primary, _) => Ok(path.to_owned()),
            (Self::Document, ItemKind::Screenshot) => Ok(doc_path_for(path)),
            (Self::Events, ItemKind::Recording) => Ok(crate::click_log::sidecar_path(path)),
            (Self::Steps, ItemKind::Recording) => Ok(crate::tutorial::sidecar_path(path)),
            (Self::Transcript, ItemKind::Recording) => Ok(crate::transcript::sidecar_path(path)),
            (Self::Image(name), ItemKind::Recording) if step_image(name) => {
                Ok(crate::tutorial::image_dir(path).join(name))
            }
            _ => Err(Corrupt),
        }
    }
}

fn step_image(name: &str) -> bool {
    name.strip_prefix("step-")
        .and_then(|n| n.strip_suffix(".png"))
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Part {
    role: Role,
    bytes: u64,
    digest: u64,
}

impl Part {
    pub(super) fn skip(&self, file: &mut File) -> Result<(), BackupError> {
        file.seek(SeekFrom::Current(i64::try_from(self.bytes).map_err(|_| Corrupt)?)).map_err(|_| Unreadable)?;
        Ok(())
    }
}

pub(super) fn validate_parts(row: &HistoryItem, parts: &[Part], remaining: &mut u64) -> Result<(), BackupError> {
    let mut roles = HashSet::new();
    for part in parts {
        part.role.path(&row.path, row.kind)?;
        if !roles.insert(&part.role) || (part.role == Role::Primary && part.bytes != row.size_bytes) {
            return Err(Corrupt);
        }
        *remaining = remaining.checked_sub(part.bytes).ok_or(Corrupt)?;
    }
    if !roles.contains(&Role::Primary) || roles.contains(&Role::Document) != row.document.is_some() {
        return Err(Corrupt);
    }
    Ok(())
}

fn identity(path: &Path) -> Option<SourceFile> {
    SourceFile::from_metadata(&fs::symlink_metadata(path).ok()?)
}

pub(super) fn open(path: &Path) -> Result<File, BackupError> {
    let expected = identity(path).ok_or(Unreadable)?;
    let file = File::open(path).map_err(|_| Unreadable)?;
    if stamp(&file)? != expected {
        return Err(Changed);
    }
    Ok(file)
}

fn stamp(file: &File) -> Result<SourceFile, BackupError> {
    SourceFile::from_metadata(&file.metadata().map_err(|_| Unreadable)?).ok_or(Unreadable)
}

fn transfer(input: &mut File, output: &mut File, mut size: u64) -> Result<u64, BackupError> {
    let mut buf = [0; 64 * 1024];
    let mut digest = SEED;
    while size > 0 {
        let n = size.min(buf.len() as u64) as usize;
        input.read_exact(&mut buf[..n]).map_err(|_| Unreadable)?;
        output.write_all(&buf[..n]).map_err(|_| Unwritable)?;
        digest = checksum(digest, &buf[..n]);
        size -= n as u64;
    }
    Ok(digest)
}

fn present(path: &Path, directory: bool) -> Result<bool, BackupError> {
    match fs::symlink_metadata(path) {
        Ok(m) if if directory { m.is_dir() } else { m.is_file() } => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        _ => Err(Unreadable),
    }
}

pub(super) fn pack(row: &HistoryItem, out: &mut File) -> Result<Vec<Part>, BackupError> {
    let mut roles = vec![Role::Primary];
    if row.document.is_some() {
        roles.push(Role::Document);
    }
    if row.kind == ItemKind::Recording {
        let [events, steps, tutorial, transcript] = recording_sidecars(&row.path);
        for (path, role) in [(events, Role::Events), (steps, Role::Steps), (transcript, Role::Transcript)] {
            if present(&path, false)? {
                roles.push(role);
            }
        }
        if present(&tutorial, true)? {
            for entry in fs::read_dir(tutorial).map_err(|_| Unreadable)? {
                let name = entry.map_err(|_| Unreadable)?.file_name();
                if let Some(name) = name.to_str().filter(|n| step_image(n)) {
                    roles.push(Role::Image(name.to_owned()));
                }
            }
        }
    }
    roles
        .into_iter()
        .map(|role| {
            let path = role.path(&row.path, row.kind)?;
            let mut input = open(&path)?;
            let before = stamp(&input)?;
            if role == Role::Primary
                && (row.file_identity.is_some_and(|id| id != before)
                    || (row.size_bytes, row.modified_at) != (before.len, before.modified_seconds()))
            {
                return Err(Changed);
            }
            let digest = transfer(&mut input, out, before.len)?;
            if identity(&path) != Some(before) || stamp(&input)? != before {
                return Err(Changed);
            }
            Ok(Part { role, bytes: before.len, digest })
        })
        .collect()
}

/// A restore owns only files it created. Never recursively erase a folder
/// that another process could have populated during a long copy.
pub(super) struct Output {
    dirs: Vec<PathBuf>,
    files: Vec<(PathBuf, SourceFile)>,
}

impl Output {
    pub(super) fn new(folder: &Path) -> Result<Self, BackupError> {
        if !folder.is_absolute() {
            return Err(Unwritable);
        }
        fs::create_dir_all(folder).map_err(|_| Unwritable)?;
        for n in 1..=10000 {
            let path = folder.join(format!("Lumora Restore {n}"));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { dirs: vec![path], files: Vec::new() }),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(_) => break,
            }
        }
        Err(Unwritable)
    }

    fn mkdir(&mut self, path: PathBuf) -> Result<(), BackupError> {
        fs::create_dir(&path).map_err(|_| Unwritable)?;
        self.dirs.push(path);
        Ok(())
    }

    pub(super) fn extract(
        &mut self,
        input: &mut File,
        number: usize,
        mut item: HistoryItem,
        parts: Vec<Part>,
    ) -> Result<HistoryItem, BackupError> {
        let dir = self.dirs[0].join(number.to_string());
        self.mkdir(dir.clone())?;
        let primary = dir.join(item.path.file_name().ok_or(Corrupt)?);
        let mut tutorial = false;
        for part in parts {
            let path = part.role.path(&primary, item.kind)?;
            if matches!(part.role, Role::Image(_)) && !tutorial {
                self.mkdir(crate::tutorial::image_dir(&primary))?;
                tutorial = true;
            }
            let mut out = File::create_new(&path).map_err(|_| Unwritable)?;
            let copied = transfer(input, &mut out, part.bytes);
            self.files.push((path, stamp(&out).map_err(|_| BackupError::Rollback)?));
            if copied? != part.digest {
                return Err(Corrupt);
            }
            out.sync_all().map_err(|_| Unwritable)?;
        }
        let id = identity(&primary).ok_or(Changed)?;
        item.restored_from.get_or_insert(item.path);
        item.path = primary;
        item.document = item.document.map(|_| doc_path_for(&item.path));
        item.modified_at = id.modified_seconds();
        item.file_identity = (item.kind != ItemKind::Recording).then_some(id);
        let doc = item.editable_document().and_then(identity);
        if let Some(source) = item.source.as_mut() {
            source.image = (item.kind == ItemKind::Screenshot).then_some(id);
            source.document = doc;
        }
        Ok(item)
    }

    pub(super) fn verify(&self) -> Result<(), BackupError> {
        if self.files.iter().all(|(path, stamp)| identity(path) == Some(*stamp)) {
            Ok(())
        } else {
            Err(Changed)
        }
    }

    pub(super) fn rollback(self) -> Result<(), BackupError> {
        let mut clean = true;
        for (path, stamp) in self.files {
            clean &= identity(&path) == Some(stamp) && fs::remove_file(path).is_ok();
        }
        for path in self.dirs.into_iter().rev() {
            clean &= fs::remove_dir(path).is_ok();
        }
        if clean {
            Ok(())
        } else {
            Err(BackupError::Rollback)
        }
    }
}
