use super::{identity, Error, Preview};
use crate::export::{stage, Staging};
use crate::history::{checked_edit, read_dimensions, FileMeta, HistoryIndex, HistoryItem, ItemKind, SourceFile};
use crate::i18n::{tr, Msg};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

struct Pending {
    original: PathBuf,
    source: SourceFile,
    temp: Staging,
    encoded: SourceFile,
    destination: PathBuf,
    size: (u32, u32),
}

/// Outputs live in a separate directory. Neither original file names,
/// documents, titles, tags nor recognized text travel with the PNGs.
pub struct Staged {
    folder: PathBuf,
    files: Vec<Pending>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.files.clear();
        // Remove an empty cancelled staging directory only.
        let _ = fs::remove_dir(&self.folder);
    }
}

fn create_folder(parent: &Path) -> Result<PathBuf, Error> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let name = tr(Msg::HistoryMaskFolder);
    for suffix in 1..=10_000 {
        let path = if suffix == 1 { parent.join(name) } else { parent.join(format!("{name} ({suffix})")) };
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(Error::Write),
        }
    }
    Err(Error::Write)
}

impl Preview {
    pub fn stage(
        self,
        parent: &Path,
        checked: &[bool],
        mut encode: impl FnMut(usize, usize, &[u8]) -> Option<Vec<u8>>,
    ) -> Result<Staged, Error> {
        if checked.len() != self.photos.len()
            || !checked.contains(&true)
            || self.photos.iter().zip(checked).any(|(p, &yes)| yes && p.active.is_empty())
        {
            return Err(Error::Changed);
        }
        let mut staged = Staged { folder: create_folder(parent)?, files: Vec::new() };
        for (i, (mut photo, &yes)) in self.photos.into_iter().zip(checked).enumerate() {
            if !yes {
                continue;
            }
            if identity(&photo.path) != Some(photo.id) {
                return Err(Error::Changed);
            }
            photo.mask();
            let bytes = encode(photo.width, photo.height, &photo.pixels).ok_or(Error::Write)?;
            let (temp, mut file) = stage(&staged.folder).map_err(|_| Error::Write)?;
            file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|_| Error::Write)?;
            let encoded = file.metadata().ok().as_ref().and_then(SourceFile::from_metadata).ok_or(Error::Write)?;
            let size = (photo.width as u32, photo.height as u32);
            if read_dimensions(&temp.0, ItemKind::Screenshot) != Some(size) {
                return Err(Error::Write);
            }
            staged.files.push(Pending {
                original: photo.path,
                source: photo.id,
                temp,
                encoded,
                size,
                destination: staged.folder.join(format!("{:03}.png", i + 1)),
            });
        }
        Ok(staged)
    }
}

impl Pending {
    fn current(&self, path: &Path) -> bool {
        let doc = crate::lumora_doc::doc_path_for(&self.destination);
        identity(&self.original) == Some(self.source)
            && identity(path) == Some(self.encoded)
            && matches!(fs::symlink_metadata(doc), Err(e) if e.kind() == io::ErrorKind::NotFound)
    }
}

impl Staged {
    /// Caller holds the same lock as scans, OCR updates and archive restore.
    /// Register copies and optionally archive originals in one index revision.
    pub fn commit(self, index: &mut HistoryIndex, file: &Path, archive: bool) -> Result<usize, Error> {
        let mut next = index.clone();
        for entry in &self.files {
            let mut rows = next.items.iter_mut().filter(|r| r.path == entry.original);
            let row = rows.next().ok_or(Error::Changed)?;
            if rows.next().is_some()
                || row.archived
                || row.kind != ItemKind::Screenshot
                || row.file_identity != Some(entry.source)
                || !entry.current(&entry.temp.0)
                || index.get(&entry.destination).is_some()
                || index.get(&crate::lumora_doc::doc_path_for(&entry.destination)).is_some()
            {
                return Err(Error::Changed);
            }
            row.archived = archive;
        }
        let mut linked = 0;
        let publish = (|| {
            for entry in &self.files {
                fs::hard_link(&entry.temp.0, &entry.destination).map_err(|_| Error::Write)?;
                linked += 1;
                let meta = FileMeta::of(&entry.destination).ok_or(Error::Write)?;
                let mut row = HistoryItem::new(entry.destination.clone(), ItemKind::Screenshot, meta);
                if row.file_identity != Some(entry.encoded) {
                    return Err(Error::Changed);
                }
                (row.width_px, row.height_px) = (Some(entry.size.0), Some(entry.size.1));
                next.items.push(row);
            }
            next.sort();
            checked_edit::persist(index, &next, file, || self.files.iter().all(|e| e.current(&e.destination))).map_err(
                |e| match e {
                    checked_edit::CommitError::Conflict => Error::Changed,
                    checked_edit::CommitError::Write => Error::Write,
                },
            )
        })();
        if let Err(mut error) = publish {
            for entry in &self.files[..linked] {
                if identity(&entry.destination) != Some(entry.encoded) || fs::remove_file(&entry.destination).is_err() {
                    error = Error::Rollback;
                }
            }
            return Err(error);
        }
        *index = next;
        Ok(linked)
    }
}
