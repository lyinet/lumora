use super::{identity, Composition, Error, Selection};
use crate::export::{stage, Staging};
use crate::history::{
    checked_edit, classify, read_dimensions, FileClass, FileMeta, HistoryIndex, HistoryItem, ItemKind, SourceFile,
};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// Encoding and fsync run before taking the index lock. Dropping a
/// cancelled or stale job removes the private temporary file.
pub struct Staged {
    selection: Selection,
    temp: Staging,
    identity: SourceFile,
    path: PathBuf,
    size: (u32, u32),
}

fn vacant(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

impl Composition {
    pub fn stage(
        self,
        path: PathBuf,
        encode: impl FnOnce(&Self, &mut File) -> io::Result<()>,
    ) -> Result<Staged, Error> {
        self.preview.selection.stage_png(path, self.dimensions(), |file| encode(&self, file))
    }
}

impl Selection {
    pub(in crate::history) fn stage_png(
        &self,
        path: PathBuf,
        size: (u32, u32),
        encode: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<Staged, Error> {
        let folder = path.parent().ok_or(Error::Destination)?;
        if classify(&path) != Some(FileClass::Image)
            || !vacant(&path)
            || !vacant(&crate::lumora_doc::doc_path_for(&path))
        {
            return Err(Error::Destination);
        }
        if !self.current() {
            return Err(Error::Changed);
        }
        let (temp, mut file) = stage(folder).map_err(|_| Error::Write)?;
        encode(&mut file).and_then(|_| file.sync_all()).map_err(|_| Error::Write)?;
        let id = file.metadata().ok().as_ref().and_then(SourceFile::from_metadata).ok_or(Error::Write)?;
        if read_dimensions(&temp.0, ItemKind::Screenshot) != Some(size) {
            return Err(Error::Write);
        }
        Ok(Staged { selection: self.clone(), temp, identity: id, path, size })
    }
}

impl Staged {
    /// A standalone export uses the same source and destination checks as a
    /// composition, but never registers a capture or writes the index.
    pub fn publish_copy(self, index: &HistoryIndex) -> Result<(), Error> {
        self.publish(index, &crate::lumora_doc::doc_path_for(&self.path))
    }

    /// Publish exclusively, then atomically register the new file. A failed
    /// index update must never discard a replacement written by someone else.
    pub fn commit(self, index: &mut HistoryIndex, index_path: &Path) -> Result<(), Error> {
        let document = crate::lumora_doc::doc_path_for(&self.path);
        self.publish(index, &document)?;
        let result = self.register(index, index_path, &document);
        if result.is_err()
            && !vacant(&self.path)
            && (identity(&self.path) != Some(self.identity) || fs::remove_file(&self.path).is_err())
        {
            return Err(Error::Rollback);
        }
        result
    }

    fn publish(&self, index: &HistoryIndex, document: &Path) -> Result<(), Error> {
        if index.get(&self.path).is_some() || index.get(document).is_some() || !vacant(document) {
            return Err(Error::Destination);
        }
        for (path, id) in &self.selection.0 {
            let mut rows = index.items.iter().filter(|row| row.path == *path);
            if !rows.next().is_some_and(|row| row.kind == ItemKind::Screenshot && row.file_identity == Some(*id))
                || rows.next().is_some()
            {
                return Err(Error::Changed);
            }
        }
        if !self.selection.current() || identity(&self.temp.0) != Some(self.identity) {
            return Err(Error::Changed);
        }
        fs::hard_link(&self.temp.0, &self.path).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => Error::Destination,
            _ => Error::Write,
        })
    }

    fn register(&self, index: &mut HistoryIndex, index_path: &Path, document: &Path) -> Result<(), Error> {
        let meta = FileMeta::of(&self.path).ok_or(Error::Write)?;
        let mut item = HistoryItem::new(self.path.clone(), ItemKind::Screenshot, meta);
        if item.file_identity != Some(self.identity) {
            return Err(Error::Changed);
        }
        (item.width_px, item.height_px) = (Some(self.size.0), Some(self.size.1));
        let mut next = index.clone();
        next.items.push(item);
        next.sort();
        checked_edit::persist(index, &next, index_path, || {
            self.selection.current() && identity(&self.path) == Some(self.identity) && vacant(document)
        })
        .map_err(|e| match e {
            checked_edit::CommitError::Conflict => Error::Changed,
            checked_edit::CommitError::Write => Error::Write,
        })?;
        *index = next;
        Ok(())
    }
}
