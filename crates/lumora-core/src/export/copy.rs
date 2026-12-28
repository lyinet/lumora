//! A bounded, cancellable copy. The only public name is created by a
//! no-clobber link to a completed, independent staging file in that folder.
use super::{ExportFailure, ExportSource};
use std::collections::HashMap;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

const CHUNK: usize = 256 * 1024;

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stage(folder: &Path) -> io::Result<(Staging, File)> {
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
    if !meta.is_file() || meta.len() == 0 || meta.len() != source.size || modified != source.modified {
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
        let (stem, ext) = name.rsplit_once('.').ok_or(Source)?;
        let mut suffix = self.next_suffix.get(name).copied().unwrap_or(1);
        loop {
            if cancelled() {
                return Ok(None);
            }
            let path =
                if suffix == 1 { self.folder.join(name) } else { self.folder.join(format!("{stem} ({suffix}).{ext}")) };
            match fs::hard_link(&temp.0, &path) {
                Ok(()) => {
                    if suffix > 1 {
                        self.next_suffix.insert(name.to_owned(), suffix + 1);
                    }
                    return Ok(Some(path));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
                Err(_) => return Err(Destination),
            }
        }
    }
}
