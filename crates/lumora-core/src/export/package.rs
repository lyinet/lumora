//! A portable folder of checked screenshots. Capture the selection on main,
//! then validate each file and write the manifest last on the export queue.

use super::{copy::Copier, ExportFailure, ExportSource};
use crate::history::{HistorySearch, ItemKind, SourceFile};
use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Eq)]
struct Screenshot {
    source: ExportSource,
    title: String,
    note: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScreenshotPackage {
    rows: Vec<Screenshot>,
    skipped: usize,
}

// History actions are logged. Neither the selection nor its text belongs there.
impl std::fmt::Debug for ScreenshotPackage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenshotPackage").field("count", &self.rows.len()).field("skipped", &self.skipped).finish()
    }
}

impl HistorySearch {
    pub fn screenshot_package(&self) -> ScreenshotPackage {
        let mut package = ScreenshotPackage { rows: Vec::new(), skipped: 0 };
        for item in self.checked_items() {
            if let Some(source) = ExportSource::from_item(item).filter(|_| item.kind == ItemKind::Screenshot) {
                package.rows.push(Screenshot {
                    source,
                    title: item.display_title().into_owned(),
                    note: item.details.note.clone(),
                });
            } else {
                package.skipped += 1;
            }
        }
        package
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PackageReport {
    /// Generated basename only, safe to show without logging the parent path.
    pub folder: String,
    pub saved: usize,
    pub skipped: usize,
    pub renamed: usize,
    pub without_text: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageError {
    Empty,
    NoScreenshots,
    Source,
    Destination,
    /// A failed write left files behind. Do not report a successful export.
    Incomplete,
}

#[derive(Serialize)]
struct Entry<'a> {
    file_name: String,
    text_file: String,
    created_at: u64,
    title: &'a str,
    note: &'a str,
    ocr_text: Option<&'a str>,
}

fn create_folder(parent: &Path, base: &str) -> io::Result<String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    for n in 1u64.. {
        let name = if n == 1 { base.to_owned() } else { format!("{base} ({n})") };
        match builder.create(parent.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

// A user can open the folder and replace a file while later items are
// copying. Never delete the replacement when unwinding a failed package.
struct Published {
    path: PathBuf,
    identity: SourceFile,
}

impl Published {
    fn identity(path: &Path) -> Option<SourceFile> {
        SourceFile::from_metadata(&fs::symlink_metadata(path).ok()?)
    }

    fn remember(path: PathBuf) -> Result<Self, PackageError> {
        let identity = Self::identity(&path).ok_or(PackageError::Destination)?;
        Ok(Self { path, identity })
    }

    fn current(&self) -> bool {
        Self::identity(&self.path) == Some(self.identity)
    }

    fn rollback(folder: &Path, files: Vec<Self>, reason: PackageError) -> PackageError {
        for file in files {
            if file.current() {
                let _ = fs::remove_file(file.path);
            }
        }
        if fs::remove_dir(folder).is_ok() {
            reason
        } else {
            PackageError::Incomplete
        }
    }
}

/// Keep generated links exact. A file created by another writer in our
/// new folder must neither be overwritten nor become an index link target.
pub(crate) fn write_notes(
    parent: &Path,
    files: impl IntoIterator<Item = (String, String)>,
    index: String,
    sources_current: impl FnOnce() -> bool,
) -> Result<String, PackageError> {
    use PackageError::Destination;
    let folder = create_folder(parent, "Lumora OCR").map_err(|_| Destination)?;
    let path = parent.join(&folder);
    let mut copier = Copier::new(path.clone());
    let mut written = Vec::new();
    // Rendering and syncing many groups can take time. Recheck the sources
    // after the last note, before publishing the links to those notes.
    let finish = std::iter::once_with(|| sources_current().then(|| ("index.md".to_string(), index)));
    for file in files.into_iter().map(Some).chain(finish) {
        let Some((name, body)) = file else {
            return Err(Published::rollback(&path, written, PackageError::Source));
        };
        if Path::new(&name).file_name() != Some(name.as_ref()) || !name.ends_with(".md") {
            return Err(Published::rollback(&path, written, Destination));
        }
        let published = copier.publish_generated(&name, |out| out.write_all(body.as_bytes()));
        let Ok(file) = published.map_err(|_| Destination).and_then(Published::remember) else {
            return Err(Published::rollback(&path, written, Destination));
        };
        let exact = file.path == path.join(name);
        written.push(file);
        if !exact {
            return Err(Published::rollback(&path, written, Destination));
        }
    }
    if !written.iter().all(Published::current) {
        return Err(Published::rollback(&path, written, Destination));
    }
    Ok(folder)
}

impl ScreenshotPackage {
    pub fn item_count(&self) -> usize {
        self.rows.len()
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Never reuse an existing folder, even if empty. Roll back only names
    /// published by this invocation, never recursively delete the destination.
    pub fn write(self, parent: &Path) -> Result<PackageReport, PackageError> {
        if self.rows.is_empty() {
            return Err(if self.skipped == 0 { PackageError::Empty } else { PackageError::NoScreenshots });
        }
        let folder = create_folder(parent, "Lumora").map_err(|_| PackageError::Destination)?;
        let path = parent.join(&folder);
        let mut written = Vec::new();
        let mut report =
            PackageReport { folder, saved: self.rows.len(), skipped: self.skipped, renamed: 0, without_text: 0 };
        if let Err(reason) = self.write_files(&path, &mut written, &mut report) {
            return Err(Published::rollback(&path, written, reason));
        }
        Ok(report)
    }

    fn write_files(
        &self,
        path: &Path,
        written: &mut Vec<Published>,
        report: &mut PackageReport,
    ) -> Result<(), PackageError> {
        use PackageError::{Destination, Source};
        let mut copier = Copier::new(path.to_owned());
        let mut entries = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            // A vanished screenshot can reappear under the same name while
            // the folder panel is open. Never pair stale text with that file.
            let source = &row.source;
            if source.identity.is_none() {
                return Err(Source);
            }
            let image = copier
                .publish(source, || false)
                .map_err(|e| match e {
                    ExportFailure::Source => Source,
                    ExportFailure::Destination => Destination,
                })?
                .ok_or(Destination)?;
            let image_renamed = image.file_name() != source.path.file_name();
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            let file_name = name(&image);
            let text_name = name(&image.with_extension("txt"));
            written.push(Published::remember(image)?);
            let ocr_text = source.ocr_text.as_deref();
            let text = ocr_text.unwrap_or_default();
            if text.trim().is_empty() {
                report.without_text += 1;
            }
            let sidecar =
                copier.publish_generated(&text_name, |out| out.write_all(text.as_bytes())).map_err(|_| Destination)?;
            let text_file = name(&sidecar);
            if image_renamed || text_file != text_name {
                report.renamed += 1;
            }
            entries.push(Entry {
                file_name,
                text_file,
                created_at: source.created_at,
                title: &row.title,
                note: &row.note,
                ocr_text,
            });
            written.push(Published::remember(sidecar)?);
        }
        if !written.iter().all(Published::current) {
            return Err(Destination);
        }
        copier
            .publish_generated("manifest.json", |out| {
                serde_json::to_writer_pretty(out, &entries)?;
                Ok(())
            })
            .map_err(|_| Destination)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_rollback_preserves_replaced_files_and_unrelated_names() {
        let dir = std::env::temp_dir().join(format!("lumora-rollback-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let image = dir.join("capture.png");
        let text = dir.join("capture.txt");
        fs::write(&image, b"package image").unwrap();
        fs::write(&text, b"package text").unwrap();
        let written = vec![Published::remember(image.clone()).unwrap(), Published::remember(text.clone()).unwrap()];
        fs::write(&text, b"new text from outside").unwrap();
        fs::write(dir.join("extra"), b"unrelated").unwrap();
        assert!(!written.iter().all(Published::current));
        assert_eq!(Published::rollback(&dir, written, PackageError::Source), PackageError::Incomplete);
        assert!(!image.exists());
        assert_eq!(fs::read(text).unwrap(), b"new text from outside");
        assert_eq!(fs::read(dir.join("extra")).unwrap(), b"unrelated");
        fs::remove_dir_all(dir).unwrap();
    }
}
