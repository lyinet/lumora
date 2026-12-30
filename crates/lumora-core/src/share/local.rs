//! Look up links from the existing manifests, including after an app restart.
use super::{
    LocalFileShareAdapter, ShareError, ShareId, ShareLink, ShareManifest, SharePrivacy, MANIFEST_FILE_NAME,
    PAYLOAD_FILE_NAME,
};
use serde::Deserialize;
use std::borrow::Cow;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// A managed copy and its original download name. No source path or payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalShare {
    pub link: ShareLink,
    pub file_name: String,
}

fn check_key(id: &str, object_key: &str) -> Result<(), ShareError> {
    // Keep the common expired-link rejection allocation-free.
    if object_key.split_once('/') != Some((id, PAYLOAD_FILE_NAME)) {
        return Err(ShareError::InvalidLink("unexpected local object key".into()));
    }
    Ok(())
}

// Only list() retains the link past the next read. Escaped JSON strings
// still need storage for their decoded contents.
#[derive(Deserialize)]
struct ManifestLink<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    url: Cow<'a, str>,
    #[serde(borrow)]
    object_key: Cow<'a, str>,
    privacy: SharePrivacy,
    created_at: u64,
    expires_at: Option<u64>,
}

type ReadManifest<'a> = ShareManifest<'a, ManifestLink<'a>>;

// Inspect the same handle we will read. A FIFO must not block the
// regular-file check, and a terminal must not become controlling.
#[cfg(unix)]
fn open_nofollow(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
    fs::OpenOptions::new().read(true).custom_flags(flags).open(path)
}

fn open_manifest(path: &Path) -> Result<(fs::File, fs::Metadata), ShareError> {
    #[cfg(unix)]
    {
        let file = open_nofollow(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(ShareError::InvalidLink("expected a regular manifest".into()));
        }
        Ok((file, metadata))
    }
    #[cfg(not(unix))]
    {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(ShareError::InvalidLink("expected a regular manifest".into()));
        }
        Ok((fs::File::open(path)?, metadata))
    }
}

struct CheckedPayload {
    file: fs::File,
    #[cfg(unix)]
    len: u64,
}

impl CheckedPayload {
    fn read(self) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        #[cfg(unix)]
        {
            // The checked handle starts at offset zero. Offer its known size
            // in one read without querying the length and position again.
            let mut file = self.file;
            if let Ok(len) = usize::try_from(self.len) {
                bytes.try_reserve_exact(len)?;
                if super::read_into_spare(&mut file, &mut bytes, len)? < len {
                    return Ok(bytes);
                }
            }
            // The size is a hint. Probe for EOF even for an empty file and
            // keep any growth. Take uses the generic loop without a new stat.
            file.take(u64::MAX).read_to_end(&mut bytes)?;
        }
        #[cfg(not(unix))]
        (&self.file).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

fn open_payload(path: &Path, privacy: SharePrivacy) -> Result<CheckedPayload, ShareError> {
    let check = |meta: &fs::Metadata| {
        if !meta.is_file() {
            return Err(ShareError::InvalidLink("expected a regular payload".into()));
        }
        #[cfg(unix)]
        if privacy == SharePrivacy::Private {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(ShareError::InvalidLink("private copy permissions changed".into()));
            }
        }
        Ok(())
    };
    #[cfg(unix)]
    {
        let file = match open_nofollow(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Err(error.into()),
            Err(error) => {
                // Preserve the original metadata errors for a symlink,
                // non-file or widened private file that cannot be opened.
                if let Ok(meta) = fs::symlink_metadata(path) {
                    check(&meta)?;
                }
                return Err(error.into());
            }
        };
        let meta = file.metadata()?;
        check(&meta)?;
        Ok(CheckedPayload { file, len: meta.len() })
    }
    #[cfg(not(unix))]
    {
        let _ = privacy;
        check(&fs::symlink_metadata(path)?)?;
        Ok(CheckedPayload { file: fs::File::open(path)? })
    }
}

impl PartialEq<ShareLink> for ManifestLink<'_> {
    fn eq(&self, link: &ShareLink) -> bool {
        let ShareLink { id, url, object_key, privacy, created_at, expires_at } = link;
        self.id == id.as_str()
            && self.url == *url
            && self.object_key == *object_key
            && self.privacy == *privacy
            && self.created_at == *created_at
            && self.expires_at == *expires_at
    }
}

struct ManifestBuffer {
    // Read::read takes an initialized slice, even for bytes it will overwrite.
    small: [u8; 1024],
    large: Vec<u8>,
}

impl ManifestBuffer {
    fn new() -> Self {
        Self { small: [0; 1024], large: Vec::new() }
    }
}

// Keep one byte beyond the reported size so a growing file is rejected.
// A short read alone is not EOF.
fn read_bytes<'a>(
    mut input: impl Read,
    size: u64,
    small: &'a mut [u8],
    large: &'a mut Vec<u8>,
) -> Result<&'a [u8], ShareError> {
    let limit = size.saturating_add(1);
    let bytes = if limit <= small.len() as u64 {
        let buf = &mut small[..limit as usize];
        let mut used = 0;
        while used < buf.len() {
            match input.read(&mut buf[used..]) {
                Ok(0) => break,
                Ok(n) => used += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
        &buf[..used]
    } else {
        large.clear();
        large.reserve(limit.min(4096) as usize);
        input.take(limit).read_to_end(large)?;
        large.as_slice()
    };
    if bytes.len() as u64 != size {
        return Err(ShareError::InvalidLink("inconsistent share metadata".into()));
    }
    Ok(bytes)
}

impl LocalFileShareAdapter {
    fn read_manifest<'a>(
        &self,
        path: &Path,
        id: &ShareId,
        buffer: &'a mut ManifestBuffer,
    ) -> Result<ReadManifest<'a>, ShareError> {
        let (file, metadata) = open_manifest(path)?;
        let bytes = read_bytes(file, metadata.len(), &mut buffer.small, &mut buffer.large)?;
        let manifest: ReadManifest = serde_json::from_slice(bytes)?;
        let link = &manifest.link;
        // The expected id already passed ShareId validation. Preserve the
        // deserialization error for malformed ids on the mismatch path.
        if link.id != id.as_str() {
            ShareId::from_string(link.id.as_ref()).map_err(<serde_json::Error as serde::de::Error>::custom)?;
            return Err(ShareError::InvalidLink("inconsistent share metadata".into()));
        }
        check_key(&link.id, &link.object_key)?;
        #[cfg(unix)]
        let url_matches = link.url.strip_prefix(self.root_url()) == Some(link.object_key.as_ref());
        #[cfg(not(unix))]
        let url_matches = link.url == super::file_url(&path.with_file_name(PAYLOAD_FILE_NAME));
        if !url_matches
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
fn remove_copy(dir: &mut PathBuf) -> Result<(), ShareError> {
    for name in [PAYLOAD_FILE_NAME, MANIFEST_FILE_NAME] {
        dir.push(name);
        let result = fs::remove_file(&*dir);
        dir.pop();
        match result {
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
    fn checked_dir(&self, id: &ShareId) -> Result<PathBuf, ShareError> {
        let dir = self.share_dir(id);
        if !fs::symlink_metadata(&dir)?.is_dir() {
            return Err(ShareError::InvalidLink("expected a share directory".into()));
        }
        Ok(dir)
    }

    fn check_link(&self, dir: &mut PathBuf, link: &ShareLink) -> Result<(), ShareError> {
        dir.push(MANIFEST_FILE_NAME);
        let matches = self.read_manifest(dir, &link.id, &mut ManifestBuffer::new()).map(|m| m.link == *link);
        dir.pop();
        if !matches? {
            return Err(ShareError::InvalidLink("share metadata does not match the link".into()));
        }
        Ok(())
    }

    /// Recheck a persisted URL before copying it, without loading the file.
    pub fn validate_at(&self, link: &ShareLink, now: u64) -> Result<(), ShareError> {
        self.checked_payload(link, now).map(drop)
    }

    fn checked_payload(&self, link: &ShareLink, now: u64) -> Result<CheckedPayload, ShareError> {
        check_key(link.id.as_str(), &link.object_key)?;
        if link.is_expired(now) {
            return Err(ShareError::Expired);
        }
        let mut payload = self.checked_dir(&link.id)?;
        self.check_link(&mut payload, link)?;
        payload.push(PAYLOAD_FILE_NAME);
        open_payload(&payload, link.privacy)
    }

    /// Read a local share after checking its identity, manifest and expiry.
    pub fn open_at(&self, link: &ShareLink, now: u64) -> Result<Vec<u8>, ShareError> {
        Ok(self.checked_payload(link, now)?.read()?)
    }

    /// List managed copies, including expired copies still awaiting cleanup.
    /// A damaged or unrelated entry must never authorize a deletion.
    pub fn list(&self) -> Result<Vec<LocalShare>, ShareError> {
        let mut shares = Vec::new();
        self.visit(|_, id, manifest| {
            let link = ShareLink {
                id,
                url: manifest.link.url.into_owned(),
                object_key: manifest.link.object_key.into_owned(),
                privacy: manifest.link.privacy,
                created_at: manifest.link.created_at,
                expires_at: manifest.link.expires_at,
            };
            shares.push(LocalShare { link, file_name: manifest.file_name.into_owned() });
            Ok(())
        })?;
        shares.sort_unstable_by(|a, b| {
            b.link.created_at.cmp(&a.link.created_at).then_with(|| a.link.id.as_str().cmp(b.link.id.as_str()))
        });
        Ok(shares)
    }

    // Pass the manifest path through unchanged. Only deletion needs its parent.
    fn visit(
        &self,
        mut visit: impl FnMut(&mut PathBuf, ShareId, ReadManifest<'_>) -> Result<(), ShareError>,
    ) -> Result<(), ShareError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut buffer = ManifestBuffer::new();
        let mut path = PathBuf::new();
        for entry in entries {
            let entry = entry?;
            // Reuse the directory name as the owned id for the list.
            let Ok(name) = entry.file_name().into_string() else { continue };
            if !ShareId::valid(&name) {
                continue;
            }
            let id = ShareId(name);
            if !entry.file_type()?.is_dir() {
                continue;
            }
            // Start from the original root each time, even after a failed read.
            self.set_share_dir(&mut path, &id);
            path.push(MANIFEST_FILE_NAME);
            if let Ok(manifest) = self.read_manifest(&path, &id, &mut buffer) {
                visit(&mut path, id, manifest)?;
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
        self.visit(|path, _, manifest| {
            if let Some(end) = manifest.link.expires_at {
                if now >= end {
                    path.pop();
                    remove_copy(path)?;
                    removed += 1;
                } else {
                    next = Some(next.map_or(end, |old| old.min(end)));
                }
            }
            Ok(())
        })?;
        Ok((removed, next))
    }

    pub(super) fn remove_link(&self, link: &ShareLink) -> Result<(), ShareError> {
        check_key(link.id.as_str(), &link.object_key)?;
        // An earlier revoke or expiry sweep may have removed the whole directory.
        let mut dir = match self.checked_dir(&link.id) {
            Err(ShareError::Io(error)) if error.kind() == ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        match self.check_link(&mut dir, link) {
            Ok(()) => remove_copy(&mut dir),
            Err(ShareError::Io(error)) if error.kind() == ErrorKind::NotFound => {
                // Reject an orphaned payload first. Otherwise recheck the
                // manifest too, in case it appeared since the failed read.
                for name in [PAYLOAD_FILE_NAME, MANIFEST_FILE_NAME] {
                    dir.push(name);
                    if dir.try_exists()? {
                        return Err(error.into());
                    }
                    dir.pop();
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

#[test]
fn plain_link_fields_borrow_the_manifest_buffer() {
    let id = super::new_share_id().unwrap();
    let link = ShareLink {
        url: format!("file:///shares/{id}/{PAYLOAD_FILE_NAME}"),
        object_key: format!("{id}/{PAYLOAD_FILE_NAME}"),
        id,
        privacy: SharePrivacy::Private,
        created_at: 1,
        expires_at: Some(61),
    };
    let bytes = serde_json::to_vec(&link).unwrap();
    let parsed: ManifestLink = serde_json::from_slice(&bytes).unwrap();
    assert!(parsed == link);
    assert!(matches!(parsed.id, Cow::Borrowed(_)));
    assert!(matches!(parsed.url, Cow::Borrowed(_)));
    assert!(matches!(parsed.object_key, Cow::Borrowed(_)));
}

#[cfg(unix)]
#[test]
fn checked_payload_reads_to_eof_even_when_the_length_changes() {
    let path = std::env::temp_dir().join(format!("lumora-read-{}", super::new_share_id().unwrap()));
    for (before, after) in [(0, 31), (1, 8193), (8192, 8193), (8193, 1), (65536, 0)] {
        fs::write(&path, vec![0; before]).unwrap();
        let payload = open_payload(&path, SharePrivacy::Public).unwrap();
        let expected: Vec<_> = (0..after).map(|i| i as u8).collect();
        fs::write(&path, &expected).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(payload.read().unwrap() == expected);
    }
}

#[test]
fn manifest_reads_check_length_across_the_buffer_boundary() {
    let mut small = [0; 1024];
    let mut large = Vec::new();
    for size in [0, 1, 1023, 1024, 1025, 8192, 512] {
        let data = vec![b'x'; size];
        let (first, rest) = data.split_at(size / 2);
        let read = read_bytes(first.chain(rest), size as u64, &mut small, &mut large).unwrap();
        assert_eq!(read, data);
        let extra = data.as_slice().chain(&b"!"[..]);
        assert!(matches!(read_bytes(extra, size as u64, &mut small, &mut large), Err(ShareError::InvalidLink(_))));
        if size > 0 {
            let short = &data[..size - 1];
            assert!(matches!(read_bytes(short, size as u64, &mut small, &mut large), Err(ShareError::InvalidLink(_))));
        }
    }
}
