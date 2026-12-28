//! Look up links from the existing manifests, including after an app restart.
use super::{
    file_url, LocalFileShareAdapter, ShareError, ShareId, ShareLink, ShareManifest, MANIFEST_FILE_NAME,
    PAYLOAD_FILE_NAME,
};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// A managed copy and its original download name. No source path or payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalShare {
    pub link: ShareLink,
    pub file_name: String,
}

fn check_key(link: &ShareLink) -> Result<(), ShareError> {
    // Keep the common expired-link rejection allocation-free.
    if link.object_key.split_once('/') != Some((link.id.as_str(), PAYLOAD_FILE_NAME)) {
        return Err(ShareError::InvalidLink("unexpected local object key".into()));
    }
    Ok(())
}

struct ManifestReader {
    bytes: Vec<u8>,
    root_url: String,
}

impl ManifestReader {
    fn new(root: &Path) -> Self {
        // Match Path::join on Unix without allocating a temporary root path.
        let mut root_url = file_url(root);
        if !root_url.ends_with('/') {
            root_url.push('/');
        }
        Self { bytes: Vec::new(), root_url }
    }

    fn read(&mut self, path: &Path, id: &str) -> Result<ShareManifest<'_>, ShareError> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(ShareError::InvalidLink("expected a regular manifest".into()));
        }
        let limit = metadata.len().saturating_add(1);
        self.bytes.clear();
        self.bytes.reserve(limit.min(4096) as usize);
        fs::File::open(path)?.take(limit).read_to_end(&mut self.bytes)?;
        if self.bytes.len() as u64 != metadata.len() {
            return Err(ShareError::InvalidLink("inconsistent share metadata".into()));
        }
        let manifest: ShareManifest = serde_json::from_slice(&self.bytes)?;
        let link = &manifest.link;
        check_key(link)?;
        let url_matches = if cfg!(unix) {
            link.url.strip_prefix(&self.root_url) == Some(link.object_key.as_str())
        } else {
            link.url == file_url(&path.with_file_name(PAYLOAD_FILE_NAME))
        };
        if link.id.as_str() != id
            || !url_matches
            || link.expires_at.is_some_and(|end| end <= link.created_at)
            || manifest.file_name.trim().is_empty()
            || manifest.content_type.trim().is_empty()
        {
            return Err(ShareError::InvalidLink("inconsistent share metadata".into()));
        }
        Ok(manifest)
    }
}

// A share owns two files. Never recursively delete an unexpected child.
fn remove_copy(dir: &Path) -> Result<(), ShareError> {
    for name in [PAYLOAD_FILE_NAME, MANIFEST_FILE_NAME] {
        match fs::remove_file(dir.join(name)) {
            Ok(()) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    // Extra files can keep the directory alive after revocation.
    let _ = fs::remove_dir(dir);
    Ok(())
}

impl LocalFileShareAdapter {
    fn checked_dir(&self, link: &ShareLink) -> Result<PathBuf, ShareError> {
        let mut dir = self.share_dir(&link.id);
        if !fs::symlink_metadata(&dir)?.is_dir() {
            return Err(ShareError::InvalidLink("expected a share directory".into()));
        }
        dir.push(MANIFEST_FILE_NAME);
        if ManifestReader::new(&self.root).read(&dir, link.id.as_str())?.link != *link {
            return Err(ShareError::InvalidLink("share metadata does not match the link".into()));
        }
        dir.pop();
        Ok(dir)
    }

    /// Recheck a persisted URL before copying it, without loading the file.
    pub fn validate_at(&self, link: &ShareLink, now: u64) -> Result<(), ShareError> {
        // Check current read access too, without allocating a payload buffer.
        fs::File::open(self.checked_payload(link, now)?)?;
        Ok(())
    }

    fn checked_payload(&self, link: &ShareLink, now: u64) -> Result<PathBuf, ShareError> {
        check_key(link)?;
        if link.is_expired(now) {
            return Err(ShareError::Expired);
        }
        let mut payload = self.checked_dir(link)?;
        payload.push(PAYLOAD_FILE_NAME);
        let meta = fs::symlink_metadata(&payload)?;
        if !meta.is_file() {
            return Err(ShareError::InvalidLink("expected a regular payload".into()));
        }
        #[cfg(unix)]
        if link.privacy == super::SharePrivacy::Private {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(ShareError::InvalidLink("private copy permissions changed".into()));
            }
        }
        Ok(payload)
    }

    /// Read a local share after checking its identity, manifest and expiry.
    pub fn open_at(&self, link: &ShareLink, now: u64) -> Result<Vec<u8>, ShareError> {
        Ok(fs::read(self.checked_payload(link, now)?)?)
    }

    /// List managed copies, including expired copies still awaiting cleanup.
    /// A damaged or unrelated entry must never authorize a deletion.
    pub fn list(&self) -> Result<Vec<LocalShare>, ShareError> {
        let mut shares = Vec::new();
        self.visit(|_, manifest| {
            shares.push(LocalShare { link: manifest.link, file_name: manifest.file_name.into_owned() });
            Ok(())
        })?;
        shares.sort_unstable_by(|a, b| {
            b.link.created_at.cmp(&a.link.created_at).then_with(|| a.link.id.as_str().cmp(b.link.id.as_str()))
        });
        Ok(shares)
    }

    fn visit(
        &self,
        mut visit: impl FnMut(&Path, ShareManifest<'_>) -> Result<(), ShareError>,
    ) -> Result<(), ShareError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut reader = ManifestReader::new(&self.root);
        let mut path = PathBuf::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().filter(|name| ShareId::valid(name)) else { continue };
            if !entry.file_type()?.is_dir() {
                continue;
            }
            // Start from the original root each time, even after a failed read.
            path.clear();
            path.push(&self.root);
            path.push(id);
            path.push(MANIFEST_FILE_NAME);
            if let Ok(manifest) = reader.read(&path, id) {
                path.pop();
                visit(&path, manifest)?;
            }
        }
        Ok(())
    }

    /// Remove only expired copies with a manifest bound to this directory.
    pub fn purge_expired(&self, now: u64) -> Result<usize, ShareError> {
        Ok(self.purge_and_next(now)?.0)
    }

    /// Return the number removed and the earliest remaining expiry. A single
    /// writer can skip subsequent scans until that time or a new publication.
    pub fn purge_and_next(&self, now: u64) -> Result<(usize, Option<u64>), ShareError> {
        let mut removed = 0;
        let mut next: Option<u64> = None;
        self.visit(|dir, manifest| {
            if manifest.link.is_expired(now) {
                remove_copy(dir)?;
                removed += 1;
            } else if let Some(end) = manifest.link.expires_at {
                next = Some(next.map_or(end, |old| old.min(end)));
            }
            Ok(())
        })?;
        Ok((removed, next))
    }

    pub(super) fn remove_link(&self, link: &ShareLink) -> Result<(), ShareError> {
        check_key(link)?;
        match self.checked_dir(link) {
            Ok(dir) => remove_copy(&dir),
            Err(ShareError::Io(error)) if error.kind() == ErrorKind::NotFound => {
                let dir = self.share_dir(&link.id);
                if dir.join(MANIFEST_FILE_NAME).try_exists()? || dir.join(PAYLOAD_FILE_NAME).try_exists()? {
                    return Err(error.into());
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}
