//! A bounded, cancellable copy. The only public name is created by a
//! no-clobber link to a completed, independent staging file in that folder.
use super::{ExportFailure, ExportSource, ManifestEntry, ManifestOutcome};
use serde::ser::{SerializeSeq, Serializer};
use std::collections::HashMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const CHUNK: usize = 256 * 1024;
const MANIFEST_NAME: &str = "Lumora Export.json";
const MAX_NAME_BYTES: usize = 255;

pub(crate) struct Staging(pub(crate) PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn stage(folder: &Path) -> io::Result<(Staging, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!(".lumora-export-{}-{id}.tmp", std::process::id()));
        match options.open(&path) {
            Ok(file) => return Ok((Staging(path), file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn stage_manifest(
    folder: &Path,
    entries: &[ManifestEntry],
    cancelled: &mut impl FnMut() -> bool,
) -> io::Result<Option<Staging>> {
    if cancelled() {
        return Ok(None);
    }
    let (temp, file) = stage(folder)?;
    let mut output = BufWriter::new(file);
    let mut json = serde_json::Serializer::pretty(&mut output);
    let mut rows = json.serialize_seq(Some(entries.len()))?;
    for entry in entries {
        if cancelled() {
            return Ok(None);
        }
        rows.serialize_element(entry)?;
    }
    rows.end()?;
    output.flush()?;
    output.get_ref().sync_all()?;
    Ok(Some(temp))
}

fn open_source(source: &ExportSource) -> io::Result<(File, Metadata)> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Do not follow a replacement symlink or block on a named pipe.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    // Unix opens already reject symlinks and the handle metadata check below
    // rejects non-regular files, so a second path metadata call is redundant.
    #[cfg(not(unix))]
    if !fs::symlink_metadata(&source.path)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let file = options.open(&source.path)?;
    let meta = file.metadata()?;
    let modified = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if !meta.is_file()
        || meta.len() == 0
        || meta.len() != source.size
        || modified != source.modified
        || source.identity.is_some_and(|id| Some(id) != crate::history::SourceFile::from_metadata(&meta))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((file, meta))
}

pub(super) struct Copier {
    folder: PathBuf,
    buffer: Vec<u8>,
    /// Only remember colliding names. A large set of captures with the
    /// same basename should not retry every previously occupied suffix.
    next_suffix: HashMap<String, u64>,
}

impl Copier {
    pub(super) fn new(folder: PathBuf) -> Self {
        Self { folder, buffer: Vec::new(), next_suffix: HashMap::new() }
    }

    pub(super) fn use_folder(&mut self, folder: PathBuf) {
        if self.folder != folder {
            self.folder = folder;
            self.next_suffix.clear();
        }
    }

    pub(super) fn publish(
        &mut self,
        source: &ExportSource,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Option<PathBuf>, ExportFailure> {
        use ExportFailure::{Destination, Source};
        if cancelled() {
            return Ok(None);
        }
        let (mut input, before) = open_source(source).map_err(|_| Source)?;
        let (temp, mut output) = stage(&self.folder).map_err(|_| Destination)?;
        let mut left = source.size;
        while left > 0 {
            if cancelled() {
                return Ok(None);
            }
            let size = left.min(CHUNK as u64) as usize;
            if self.buffer.len() < size {
                self.buffer.resize(size, 0);
            }
            let bytes = &mut self.buffer[..size];
            input.read_exact(bytes).map_err(|_| Source)?;
            output.write_all(bytes).map_err(|_| Destination)?;
            left -= bytes.len() as u64;
        }
        if cancelled() {
            return Ok(None);
        }
        output.sync_all().map_err(|_| Destination)?;
        drop(output);
        // Recheck the path too. An editor may atomically replace the
        // original while the handle still sees the old, unchanged file.
        let after = fs::symlink_metadata(&source.path).map_err(|_| Source)?;
        if !after.is_file()
            || after.len() != before.len()
            || after.modified().map_err(|_| Source)? != before.modified().map_err(|_| Source)?
        {
            return Err(Source);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (after.dev(), after.ino()) != (before.dev(), before.ino()) {
                return Err(Source);
            }
        }

        // classify() only admits UTF-8 capture names with a known extension.
        let name = source.path.file_name().and_then(|n| n.to_str()).ok_or(Source)?;
        self.link(&temp, name, cancelled).map_err(|_| Destination)
    }

    pub(super) fn publish_manifest(
        &mut self,
        entries: &[ManifestEntry],
        mut cancelled: impl FnMut() -> bool,
    ) -> ManifestOutcome {
        let result = stage_manifest(&self.folder, entries, &mut cancelled).and_then(|temp| match temp {
            Some(temp) => self.link(&temp, MANIFEST_NAME, cancelled),
            None => Ok(None),
        });
        match result {
            Ok(Some(path)) => ManifestOutcome::Saved(path),
            Ok(None) => ManifestOutcome::Cancelled,
            Err(_) => ManifestOutcome::Failed(self.folder.clone()),
        }
    }

    /// Generated package files use the same private staging and exclusive
    /// publication as copied media. Only pass a basename, never a user title.
    pub(super) fn publish_generated(
        &mut self,
        name: &str,
        write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        let (temp, file) = stage(&self.folder)?;
        let mut output = BufWriter::new(file);
        write(&mut output)?;
        output.flush()?;
        output.get_ref().sync_all()?;
        drop(output);
        self.link(&temp, name, || false)?.ok_or_else(|| io::ErrorKind::Interrupted.into())
    }

    fn destination(&self, name: &str, suffix: u64) -> io::Result<PathBuf> {
        if suffix == 1 && name.len() <= MAX_NAME_BYTES {
            return Ok(self.folder.join(name));
        }
        // Keep the dot with the extension. A leading dot alone belongs to the stem.
        let split = name.rfind('.').filter(|&i| i != 0).unwrap_or(name.len());
        let (stem, extension) = name.split_at(split);
        let number = if suffix == 1 { String::new() } else { format!(" ({suffix})") };
        // Recompute on every collision, including the transition from (9) to (10).
        let budget = MAX_NAME_BYTES.checked_sub(number.len() + extension.len()).ok_or(io::ErrorKind::InvalidInput)?;
        let mut end = stem.len().min(budget);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        Ok(self.folder.join(format!("{}{number}{extension}", &stem[..end])))
    }

    // Both media and manifests go through the same no-clobber commit point.
    fn link(&mut self, temp: &Staging, name: &str, mut cancelled: impl FnMut() -> bool) -> io::Result<Option<PathBuf>> {
        let mut suffix = self.next_suffix.get(name).copied().unwrap_or(1);
        loop {
            if cancelled() {
                return Ok(None);
            }
            let path = self.destination(name, suffix)?;
            match fs::hard_link(&temp.0, &path) {
                Ok(()) => {
                    if suffix > 1 {
                        self.next_suffix.insert(name.to_owned(), suffix + 1);
                    }
                    return Ok(Some(path));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensionless_names_and_long_stems_fit_every_suffix() {
        let copier = Copier::new(PathBuf::from("out"));
        for (name, suffix, expected) in [
            ("capture".into(), 2, "capture (2)".into()),
            (".hidden".into(), 2, ".hidden (2)".into()),
            ("capture.v1.mov".into(), 3, "capture.v1 (3).mov".into()),
            ("a".repeat(400), 1, "a".repeat(255)),
            ("b".repeat(255), 9, format!("{} (9)", "b".repeat(251))),
            ("图".repeat(120), 10, format!("{} (10)", "图".repeat(83))),
            (format!("{}.jpeg", "📷".repeat(100)), 100, format!("{} (100).jpeg", "📷".repeat(61))),
            (format!("{}.png", "x".repeat(512)), u64::MAX, format!("{} ({}).png", "x".repeat(228), u64::MAX)),
        ] {
            let path = copier.destination(&name, suffix).unwrap();
            assert_eq!(path, Path::new("out").join(expected));
            assert!(path.file_name().unwrap().to_str().unwrap().len() <= 255);
        }
    }
}
