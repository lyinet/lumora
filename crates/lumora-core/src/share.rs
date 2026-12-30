//! Share-link adapters for exported files.
//!
//! Sharing is deliberately separate from capture and export. Existing export
//! code produces a local path first, then the app can pass that path
//! to a [`ShareAdapter`]. The adapter owns upload, link creation and
//! revocation. It never receives credentials from this crate.
//!
//! [`S3CompatibleShareAdapter`] is the contract boundary for self-hosted S3
//! and Cloudflare R2 implementations. This crate ships a [`LocalFileShareAdapter`]
//! for local copies. No cloud client or network request is included.

use std::borrow::Cow;
use std::fmt;
use std::fs;
#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod local;
pub use local::LocalShare;
#[cfg(test)]
mod policy_tests;
mod upload;
#[cfg(test)]
mod upload_tests;
pub use upload::{MultipartBuffer, MultipartStore, MultipartUpload, PART_BYTES};

/// Seven days is the safe default for a newly-created link.
pub const DEFAULT_EXPIRATION_SECS: u64 = 7 * 24 * 60 * 60;
const PAYLOAD_FILE_NAME: &str = "payload";
const MANIFEST_FILE_NAME: &str = "share.json";

/// Whether a link should require a bearer token or be publicly readable.
///
/// The S3-compatible backend must enforce this policy when it creates the
/// URL. A `Private` link should use a signed URL or an equivalent access
/// mechanism. `Public` means the configured bucket or gateway is expected to
/// serve the object publicly. Lumora never changes bucket ACLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharePrivacy {
    Private,
    /// Sharing privacy is opt-in. New links are public by default.
    #[default]
    Public,
}

/// Controls privacy and link lifetime for one publish operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareOptions {
    pub privacy: SharePrivacy,
    /// Lifetime in seconds. `None` requests a link without an expiry.
    pub expires_in_secs: Option<u64>,
}

impl Default for ShareOptions {
    fn default() -> Self {
        Self { privacy: SharePrivacy::Public, expires_in_secs: Some(DEFAULT_EXPIRATION_SECS) }
    }
}

impl ShareOptions {
    /// Resolve the expiration against a caller-provided clock.
    pub fn expires_at(self, now: u64) -> Result<Option<u64>, ShareError> {
        self.expires_in_secs
            .map(|seconds| {
                if seconds == 0 {
                    return Err(ShareError::InvalidExpiration);
                }
                now.checked_add(seconds).ok_or(ShareError::InvalidExpiration)
            })
            .transpose()
    }
}

/// Limits configured by the publisher. The default keeps the original
/// unrestricted adapter contract. A finite cap also disallows permanent links.
/// Backends still have to enforce the requested permissions and expiry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SharePolicy {
    pub require_private: bool,
    pub max_lifetime_secs: Option<u64>,
}

impl SharePolicy {
    /// Reject incompatible options before generating an ID or touching storage.
    /// Successful requests keep the exact privacy and lifetime the caller chose.
    pub fn expires_at(self, options: ShareOptions, now: u64) -> Result<Option<u64>, ShareError> {
        let expires_at = options.expires_at(now)?;
        if self.require_private && options.privacy == SharePrivacy::Public {
            return Err(ShareError::PublicDisabled);
        }
        if let Some(limit) = self.max_lifetime_secs {
            if !matches!(options.expires_in_secs, Some(seconds) if seconds <= limit) {
                return Err(ShareError::LifetimeExceeded);
            }
        }
        Ok(expires_at)
    }
}

/// A local file and the metadata an object-store adapter should preserve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareSource {
    path: PathBuf,
    file_name: String,
    content_type: String,
}

impl ShareSource {
    /// Build a source with explicit download metadata.
    pub fn new(
        path: PathBuf,
        file_name: impl Into<String>,
        content_type: impl Into<String>,
    ) -> Result<Self, ShareError> {
        let file_name = file_name.into();
        if file_name.trim().is_empty()
            || file_name.chars().any(|character| character == '/' || character == '\\')
            || file_name == "."
            || file_name == ".."
        {
            return Err(ShareError::InvalidSource("file name is invalid".to_string()));
        }
        let content_type = content_type.into();
        if content_type.trim().is_empty() {
            return Err(ShareError::InvalidSource("content type is empty".to_string()));
        }
        Ok(Self { path, file_name, content_type })
    }

    /// Limit the app's capture actions to flattened exports. Never fall back
    /// to the original image in an editable document or follow a sidecar link.
    pub fn from_capture(path: &Path) -> Result<Self, ShareError> {
        if !matches!(
            content_type_for_path(path),
            "image/png" | "image/jpeg" | "image/gif" | "video/mp4" | "video/quicktime"
        ) || !fs::symlink_metadata(path)?.is_file()
        {
            return Err(ShareError::InvalidSource("expected an exported capture".into()));
        }
        Self::from_file_name(path)
    }

    /// Build a source from an existing export and infer its media type.
    pub fn from_path(path: &Path) -> Result<Self, ShareError> {
        let metadata = fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(ShareError::InvalidSource(format!("{} is not a regular file", path.display())));
        }
        Self::from_file_name(path)
    }

    fn from_file_name(path: &Path) -> Result<Self, ShareError> {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| ShareError::InvalidSource("source has no valid file name".to_string()))?;
        Self::new(path.to_path_buf(), file_name, content_type_for_path(path))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn content_type(&self) -> &str {
        &self.content_type
    }
}

/// Opaque identifier for one share object.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct ShareId(String);

impl ShareId {
    #[cfg(unix)]
    fn from_bytes(bytes: [u8; 16]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut id = [0; 32];
        for (pair, byte) in id.chunks_exact_mut(2).zip(bytes) {
            pair[0] = HEX[(byte >> 4) as usize];
            pair[1] = HEX[(byte & 15) as usize];
        }
        Self(std::str::from_utf8(&id).expect("hex digits are ASCII").to_owned())
    }

    /// Parse an identifier received from persisted share metadata.
    pub fn from_string(value: impl Into<String>) -> Result<Self, ShareError> {
        let value = value.into();
        if !Self::valid(&value) {
            return Err(ShareError::InvalidLink("share id must be 32 hexadecimal characters".to_string()));
        }
        Ok(Self(value))
    }

    fn valid(value: &str) -> bool {
        // Most directory names are valid IDs. A fixed-width reduction lets
        // the compiler check several bytes at once without an exit per byte.
        value.len() == 32 && value.bytes().fold(true, |valid, b| valid & b.is_ascii_hexdigit())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ShareId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::from_string(value).map_err(serde::de::Error::custom)
    }
}

impl AsRef<str> for ShareId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for ShareId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The result returned after a successful publish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLink {
    pub id: ShareId,
    pub url: String,
    /// The object key is retained so revocation does not need to parse a URL.
    pub object_key: String,
    pub privacy: SharePrivacy,
    pub created_at: u64,
    pub expires_at: Option<u64>,
}

impl ShareLink {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|expires_at| now >= expires_at)
    }
}

/// Metadata sent to an S3-compatible object store alongside the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareObjectMetadata {
    pub file_name: String,
    pub content_type: String,
    pub privacy: SharePrivacy,
    pub created_at: u64,
    pub expires_at: Option<u64>,
}

/// Errors common to local and object-store share adapters.
#[derive(Debug, Error)]
pub enum ShareError {
    #[error("share source is invalid: {0}")]
    InvalidSource(String),
    #[error("share expiration is invalid")]
    InvalidExpiration,
    #[error("public sharing is disabled")]
    PublicDisabled,
    #[error("share lifetime exceeds policy")]
    LifetimeExceeded,
    #[error("share link is invalid: {0}")]
    InvalidLink(String),
    #[error("share link has expired")]
    Expired,
    #[error("share backend failed: {0}")]
    Backend(String),
    #[error("share metadata is invalid: {0}")]
    Metadata(#[from] serde_json::Error),
    #[error("share file operation failed: {0}")]
    Io(#[from] std::io::Error),
}

/// The lifecycle every share provider must implement.
pub trait ShareAdapter: Send + Sync {
    /// Upload or copy `source`, then return a link governed by `options`.
    fn publish(&self, source: &ShareSource, options: ShareOptions) -> Result<ShareLink, ShareError>;

    /// Remove the object so a previously issued link is no longer usable.
    /// Implementations should make this operation idempotent.
    fn revoke(&self, link: &ShareLink) -> Result<(), ShareError>;
}

/// The small transport contract a future S3 or Cloudflare R2 client must
/// implement. Credential handling, HTTP, service-specific error classification
/// and signing stay in the transport.
pub trait S3CompatibleStore: Send + Sync {
    /// Upload `source` under `key` and preserve the supplied metadata.
    /// Retries overwrite the same key. Keep the export immutable until publish returns.
    fn put_file(&self, key: &str, source: &ShareSource, metadata: &ShareObjectMetadata) -> Result<(), ShareError>;

    /// Opt in to sequential uploads of up to 10,000 parts of [`PART_BYTES`].
    /// Smaller files that fit in one part and stores returning `None` use `put_file`.
    fn multipart(&self) -> Option<&dyn MultipartStore> {
        None
    }

    /// Called only after a failed file or part PUT, with 50 then 100 ms backoff.
    /// Return `None` for permanent failures or if the transport already retries.
    /// The default retries a small set of transport I/O failures. An HTTP
    /// implementation can classify its own errors here without parsing text in core.
    fn retry_delay(&self, error: &ShareError, backoff: Duration) -> Option<Duration> {
        use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, TimedOut};
        match error {
            ShareError::Io(e) if matches!(e.kind(), TimedOut | ConnectionReset | ConnectionAborted | BrokenPipe) => {
                Some(backoff)
            }
            _ => None,
        }
    }

    /// Delete an object. The method should treat an already-missing object as
    /// success so `ShareAdapter::revoke` remains idempotent.
    fn delete_object(&self, key: &str) -> Result<(), ShareError>;

    /// Return a URL that enforces `privacy` and `expires_at`. A private URL is
    /// normally presigned. A public URL is normally the configured public
    /// object URL. The store decides how its gateway implements the policy.
    fn share_url(&self, key: &str, privacy: SharePrivacy, expires_at: Option<u64>) -> Result<String, ShareError>;
}

/// S3/R2 lifecycle adapter over an injected, credential-owning store client.
///
/// This type is intentionally usable without a cloud dependency. A macOS app
/// integration can supply an implementation backed by an S3-compatible SDK or
/// HTTP client while keeping credentials and network code out of the core
/// crate.
pub struct S3CompatibleShareAdapter<S> {
    store: S,
    prefix: String,
    policy: SharePolicy,
}

impl<S> S3CompatibleShareAdapter<S> {
    pub fn new(store: S, prefix: impl Into<String>) -> Self {
        Self { store, prefix: prefix.into().trim_matches('/').to_string(), policy: SharePolicy::default() }
    }

    /// Apply a publisher policy to all whole-file and multipart requests.
    pub fn with_policy(mut self, policy: SharePolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn into_store(self) -> S {
        self.store
    }

    fn object_key(&self, id: &ShareId) -> String {
        if self.prefix.is_empty() {
            [id.as_str(), PAYLOAD_FILE_NAME].join("/")
        } else {
            [self.prefix.as_str(), id.as_str(), PAYLOAD_FILE_NAME].join("/")
        }
    }
}

impl<S: S3CompatibleStore> S3CompatibleShareAdapter<S> {
    /// Deterministic-clock variant used by simulations and contract tests.
    pub fn publish_at(&self, source: &ShareSource, options: ShareOptions, now: u64) -> Result<ShareLink, ShareError> {
        self.publish_inner(source, options, now, None)
    }

    /// Publish one item of a sequential batch, reusing the same [`MultipartBuffer`]
    /// across calls. Single PUTs leave the buffer untouched.
    pub fn publish_with_buffer(
        &self,
        source: &ShareSource,
        options: ShareOptions,
        buffer: &mut MultipartBuffer,
    ) -> Result<ShareLink, ShareError> {
        self.publish_at_with_buffer(source, options, unix_now(), buffer)
    }

    /// Like [`Self::publish_with_buffer`] with a caller-provided clock.
    pub fn publish_at_with_buffer(
        &self,
        source: &ShareSource,
        options: ShareOptions,
        now: u64,
        buffer: &mut MultipartBuffer,
    ) -> Result<ShareLink, ShareError> {
        self.publish_inner(source, options, now, Some(buffer))
    }

    fn publish_inner(
        &self,
        source: &ShareSource,
        options: ShareOptions,
        now: u64,
        buffer: Option<&mut MultipartBuffer>,
    ) -> Result<ShareLink, ShareError> {
        let expires_at = self.policy.expires_at(options, now)?;
        let id = new_share_id()?;
        let object_key = self.object_key(&id);
        let metadata = ShareObjectMetadata {
            file_name: source.file_name().to_string(),
            content_type: source.content_type().to_string(),
            privacy: options.privacy,
            created_at: now,
            expires_at,
        };
        upload::put(&self.store, &object_key, source, &metadata, buffer)?;
        let url = match self.store.share_url(&object_key, options.privacy, expires_at) {
            Ok(url) => url,
            Err(error) => {
                let _ = self.store.delete_object(&object_key);
                return Err(error);
            }
        };
        Ok(ShareLink { id, url, object_key, privacy: options.privacy, created_at: now, expires_at })
    }
}

impl<S: S3CompatibleStore> ShareAdapter for S3CompatibleShareAdapter<S> {
    fn publish(&self, source: &ShareSource, options: ShareOptions) -> Result<ShareLink, ShareError> {
        self.publish_at(source, options, unix_now())
    }

    fn revoke(&self, link: &ShareLink) -> Result<(), ShareError> {
        if link.object_key != self.object_key(&link.id) {
            return Err(ShareError::InvalidLink("link belongs to another object-store prefix".to_string()));
        }
        self.store.delete_object(&link.object_key)
    }
}

/// A local adapter that copies a file into a share directory.
///
/// A direct filesystem read uses OS permissions. The adapter checks expiry
/// on access, and the host should call `purge_expired` to remove old copies.
/// The returned URL is a `file://` URL. Private files use owner-only mode on
/// Unix, public files use owner/group/other-read mode, and both modes still
/// require the local filesystem to be reachable.
pub struct LocalFileShareAdapter {
    root: PathBuf,
    // Empty scans and missing links never need a URL. Only the root is
    // immutable. Link checks must still reread the manifest.
    #[cfg(unix)]
    root_url: std::sync::OnceLock<String>,
    policy: SharePolicy,
}

impl LocalFileShareAdapter {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            #[cfg(unix)]
            root_url: std::sync::OnceLock::new(),
            policy: SharePolicy::default(),
        }
    }

    #[cfg(unix)]
    fn root_url(&self) -> &str {
        self.root_url.get_or_init(|| {
            // On Unix the validated object key is already a URL-safe suffix.
            let mut url = file_url(&self.root);
            if !url.ends_with('/') {
                url.push('/');
            }
            url
        })
    }

    /// Apply limits to new links. Existing links retain their original terms.
    pub fn with_policy(mut self, policy: SharePolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Deterministic-clock variant used by tests and local simulations.
    pub fn publish_at(&self, source: &ShareSource, options: ShareOptions, now: u64) -> Result<ShareLink, ShareError> {
        let expires_at = self.policy.expires_at(options, now)?;
        let id = new_share_id()?;
        let dir = self.share_dir(&id);
        // Never reuse an existing directory. Keep the entire copy private
        // until both the payload and the owner-only manifest are ready.
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        // Usually only the leaf is new. Retry once if its parents are missing.
        if let Err(error) = builder.create(&dir) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error.into());
            }
            fs::create_dir_all(&self.root)?;
            builder.create(&dir)?;
        }
        let result = self.write_share(&dir, source, options, id, now, expires_at);
        if result.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        result
    }

    fn write_share(
        &self,
        dir: &Path,
        source: &ShareSource,
        options: ShareOptions,
        id: ShareId,
        now: u64,
        expires_at: Option<u64>,
    ) -> Result<ShareLink, ShareError> {
        let (payload_mode, directory_mode) = match options.privacy {
            SharePrivacy::Private => (0o600, 0o700),
            SharePrivacy::Public => (0o644, 0o755),
        };
        let mut path = dir.join(PAYLOAD_FILE_NAME);
        fs::copy(source.path(), &path)?;
        set_mode(&path, payload_mode)?;
        let object_key = [id.as_str(), "/", PAYLOAD_FILE_NAME].concat();
        let link = ShareLink {
            id,
            #[cfg(unix)]
            url: [self.root_url(), &object_key].concat(),
            #[cfg(not(unix))]
            url: file_url(&path),
            object_key,
            privacy: options.privacy,
            created_at: now,
            expires_at,
        };
        let manifest = ShareManifest {
            link,
            file_name: Cow::Borrowed(source.file_name()),
            content_type: Cow::Borrowed(source.content_type()),
        };
        path.set_file_name(MANIFEST_FILE_NAME);
        // Most pretty-printed manifests fit without growing this buffer.
        let mut bytes = Vec::with_capacity(512);
        serde_json::to_writer_pretty(&mut bytes, &manifest)?;
        crate::lumora_doc::write_atomic(&path, &bytes)?;
        set_mode(&path, 0o600)?;
        set_mode(dir, directory_mode)?;
        Ok(manifest.link)
    }

    fn share_dir(&self, id: &ShareId) -> PathBuf {
        let mut dir = PathBuf::new();
        self.set_share_dir(&mut dir, id);
        dir
    }

    fn set_share_dir(&self, dir: &mut PathBuf, id: &ShareId) {
        // Leave room for the manifest or payload and both separators.
        let capacity = self.root.as_os_str().len() + id.as_str().len() + MANIFEST_FILE_NAME.len() + 2;
        dir.clear();
        dir.reserve_exact(capacity);
        dir.push(&self.root);
        dir.push(id.as_str());
    }
}

impl ShareAdapter for LocalFileShareAdapter {
    fn publish(&self, source: &ShareSource, options: ShareOptions) -> Result<ShareLink, ShareError> {
        self.publish_at(source, options, unix_now())
    }

    fn revoke(&self, link: &ShareLink) -> Result<(), ShareError> {
        self.remove_link(link)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct ShareManifest<'a, L = ShareLink> {
    link: L,
    // Most names and media types borrow the JSON buffer until the next read.
    // Escaped strings still need owned storage for the decoded text.
    #[serde(borrow)]
    file_name: Cow<'a, str>,
    #[serde(borrow)]
    content_type: Cow<'a, str>,
}

fn content_type_for_path(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or_default();
    if extension.eq_ignore_ascii_case("png") {
        "image/png"
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        "image/jpeg"
    } else if extension.eq_ignore_ascii_case("gif") {
        "image/gif"
    } else if extension.eq_ignore_ascii_case("mp4") {
        "video/mp4"
    } else if extension.eq_ignore_ascii_case("mov") {
        "video/quicktime"
    } else if extension.eq_ignore_ascii_case("webm") {
        "video/webm"
    } else if extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm") {
        "text/html; charset=utf-8"
    } else if extension.eq_ignore_ascii_case("md") {
        "text/markdown; charset=utf-8"
    } else if extension.eq_ignore_ascii_case("srt") {
        "application/x-subrip"
    } else if extension.eq_ignore_ascii_case("vtt") {
        "text/vtt; charset=utf-8"
    } else if extension.eq_ignore_ascii_case("json") {
        "application/json"
    } else {
        "application/octet-stream"
    }
}

fn file_url(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    const ESCAPE: [bool; 256] = {
        let mut table = [true; 256];
        let mut i = 0;
        while i < table.len() {
            let b = i as u8;
            table[i] = !(b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/'));
            i += 1;
        }
        table
    };
    let path = path.to_string_lossy();
    // Each escape adds two bytes. Leave space for root_url's final slash.
    let escapes = path.bytes().enumerate().filter(|&(_, b)| ESCAPE[b as usize]);
    let count = escapes.clone().count();
    let mut url = String::with_capacity("file://".len() + path.len() + 2 * count + 1);
    url.push_str("file://");
    let mut start = 0;
    // Once the last escape is written, copy the suffix without scanning it again.
    for (i, byte) in escapes.take(count) {
        // Only slice nonempty ASCII runs. Adjacent escapes can be bytes
        // of the same UTF-8 character, with no character boundary between.
        if start < i {
            url.push_str(&path[start..i]);
        }
        url.push('%');
        url.push(HEX[(byte >> 4) as usize] as char);
        url.push(HEX[(byte & 15) as usize] as char);
        start = i + 1;
    }
    url.push_str(&path[start..]);
    url
}

// Append up to len bytes directly into reserved capacity. A short read
// need not be EOF. Keep the original length on I/O errors.
#[cfg(unix)]
fn read_into_spare(file: &mut File, buffer: &mut Vec<u8>, len: usize) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd;

    let mut rest = &mut buffer.spare_capacity_mut()[..len];
    while !rest.is_empty() {
        // Some platforms reject a single read larger than INT_MAX.
        let count = rest.len().min(i32::MAX as usize);
        // SAFETY: The file stays open and rest is exclusively writable for
        // the requested count. read(2) accepts uninitialized output storage.
        let n = unsafe { libc::read(file.as_raw_fd(), rest.as_mut_ptr().cast(), count) };
        if n < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if n == 0 {
            break;
        }
        rest = &mut rest[n as usize..];
    }
    let read = len - rest.len();
    // SAFETY: Only the contiguous prefix initialized by successful reads
    // becomes visible. The original spare slice bounds the new length.
    unsafe { buffer.set_len(buffer.len() + read) };
    Ok(read)
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Set the entire mode, independent of the source mode and umask.
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn new_share_id() -> Result<ShareId, ShareError> {
    #[cfg(unix)]
    {
        let mut bytes = [0_u8; 16];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(ShareId::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        Err(ShareError::Backend("a secure random source is unavailable on this platform".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn temp_dir(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("lumora-share-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    fn source(dir: &Path) -> ShareSource {
        let path = dir.join("capture.png");
        fs::create_dir_all(dir).unwrap();
        fs::write(&path, b"simulated-png").unwrap();
        ShareSource::from_path(&path).unwrap()
    }

    #[test]
    fn default_options_leave_privacy_disabled() {
        let options = ShareOptions::default();
        assert_eq!(options.privacy, SharePrivacy::Public);
        assert_eq!(options.expires_in_secs, Some(DEFAULT_EXPIRATION_SECS));
    }

    #[cfg(unix)]
    #[test]
    fn share_id_encoding_preserves_byte_order_and_leading_zeros() {
        for position in 0..16 {
            for byte in 0..=u8::MAX {
                let mut bytes = [0; 16];
                bytes[position] = byte;
                let expected = format!("{:032x}", u128::from_be_bytes(bytes));
                assert!(ShareId::from_bytes(bytes).as_str() == expected, "position {position}, byte {byte}");
            }
        }
    }

    #[test]
    fn share_id_checks_every_byte_and_exact_width() {
        let mut bytes = [b'0'; 32];
        for offset in 0..bytes.len() {
            for byte in 0..=127 {
                bytes[offset] = byte;
                let value = std::str::from_utf8(&bytes).unwrap();
                assert_eq!(ShareId::valid(value), byte.is_ascii_hexdigit(), "offset {offset}, byte {byte}");
            }
            bytes[offset] = b'0';
        }
        assert!(!ShareId::valid(&"a".repeat(31)));
        assert!(!ShareId::valid(&"a".repeat(33)));
        assert!(!ShareId::valid(&format!("{}é", "a".repeat(30))));
    }

    #[test]
    fn share_id_deserialization_rejects_path_like_values() {
        assert!(serde_json::from_str::<ShareId>(r#""../outside""#).is_err());
    }

    #[test]
    fn local_private_share_copies_metadata_and_reads_before_expiry() {
        let root = temp_dir("private");
        let input_dir = temp_dir("input-private");
        let adapter = LocalFileShareAdapter::new(root.clone());
        let link = adapter
            .publish_at(
                &source(&input_dir),
                ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(60) },
                100,
            )
            .unwrap();

        assert!(link.url.starts_with("file://"));
        assert_eq!(link.created_at, 100);
        assert_eq!(link.expires_at, Some(160));
        assert_eq!(adapter.open_at(&link, 159).unwrap(), b"simulated-png");
        assert_eq!(
            serde_json::from_slice::<ShareManifest>(
                &fs::read(root.join(link.id.as_str()).join(MANIFEST_FILE_NAME)).unwrap()
            )
            .unwrap()
            .content_type,
            "image/png"
        );
        assert!(matches!(adapter.open_at(&link, 160), Err(ShareError::Expired)));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(root.join(link.id.as_str()).join(PAYLOAD_FILE_NAME)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(input_dir);
    }

    #[test]
    fn local_public_share_can_be_revoked_and_purged() {
        let root = temp_dir("public");
        let input_dir = temp_dir("input-public");
        let adapter = LocalFileShareAdapter::new(root.clone());
        let link = adapter
            .publish_at(
                &source(&input_dir),
                ShareOptions { privacy: SharePrivacy::Public, expires_in_secs: Some(1) },
                200,
            )
            .unwrap();

        assert_eq!(adapter.purge_expired(200).unwrap(), 0);
        assert_eq!(adapter.purge_expired(201).unwrap(), 1);
        assert!(matches!(adapter.open_at(&link, 201), Err(ShareError::Expired)));
        assert!(!root.join(link.id.as_str()).exists());

        let link = adapter
            .publish_at(&source(&input_dir), ShareOptions { privacy: SharePrivacy::Public, expires_in_secs: None }, 300)
            .unwrap();
        adapter.revoke(&link).unwrap();
        adapter.revoke(&link).unwrap();
        assert!(!root.join(link.id.as_str()).exists());
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(input_dir);
    }

    #[cfg(unix)]
    #[test]
    fn local_public_payload_has_readable_mode() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("public-mode");
        let input_dir = temp_dir("input-public-mode");
        let adapter = LocalFileShareAdapter::new(root.clone());
        let link = adapter
            .publish_at(&source(&input_dir), ShareOptions { privacy: SharePrivacy::Public, expires_in_secs: None }, 1)
            .unwrap();
        let mode = fs::metadata(root.join(link.id.as_str()).join(PAYLOAD_FILE_NAME)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o644);
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(input_dir);
    }

    #[derive(Default)]
    struct MockStore {
        objects: Mutex<HashMap<String, (Vec<u8>, ShareObjectMetadata)>>,
    }

    impl S3CompatibleStore for MockStore {
        fn put_file(&self, key: &str, source: &ShareSource, metadata: &ShareObjectMetadata) -> Result<(), ShareError> {
            let bytes = fs::read(source.path())?;
            self.objects.lock().unwrap().insert(key.to_string(), (bytes, metadata.clone()));
            Ok(())
        }

        fn delete_object(&self, key: &str) -> Result<(), ShareError> {
            self.objects.lock().unwrap().remove(key);
            Ok(())
        }

        fn share_url(&self, key: &str, privacy: SharePrivacy, expires_at: Option<u64>) -> Result<String, ShareError> {
            Ok(format!("https://example.invalid/{key}?privacy={privacy:?}&expires={expires_at:?}"))
        }
    }

    #[test]
    fn default_retry_policy_only_accepts_transient_io() {
        use std::io::{Error, ErrorKind};
        let store = MockStore::default();
        let delay = Duration::from_millis(50);
        for kind in
            [ErrorKind::TimedOut, ErrorKind::ConnectionReset, ErrorKind::ConnectionAborted, ErrorKind::BrokenPipe]
        {
            assert_eq!(store.retry_delay(&Error::from(kind).into(), delay), Some(delay));
        }
        for kind in [ErrorKind::PermissionDenied, ErrorKind::NotFound, ErrorKind::InvalidData] {
            assert_eq!(store.retry_delay(&Error::from(kind).into(), delay), None);
        }
        assert_eq!(store.retry_delay(&ShareError::Backend("timeout".into()), delay), None);
    }

    #[test]
    fn s3_contract_simulation_preserves_policy_and_revokes() {
        let input_dir = temp_dir("input-s3");
        let store = MockStore::default();
        let adapter = S3CompatibleShareAdapter::new(store, "lumora/shares");
        let link = adapter
            .publish_at(
                &source(&input_dir),
                ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(30) },
                500,
            )
            .unwrap();
        assert!(link.url.starts_with("https://example.invalid/lumora/shares/"));
        assert_eq!(link.expires_at, Some(530));
        let object = adapter.store().objects.lock().unwrap().get(&link.object_key).unwrap().clone();
        assert_eq!(object.0, b"simulated-png");
        assert_eq!(object.1.privacy, SharePrivacy::Private);
        assert_eq!(object.1.expires_at, Some(530));
        adapter.revoke(&link).unwrap();
        assert!(!adapter.store().objects.lock().unwrap().contains_key(&link.object_key));
        let _ = fs::remove_dir_all(input_dir);
    }

    #[test]
    fn invalid_expiration_is_rejected_before_writing() {
        let root = temp_dir("invalid");
        let input_dir = temp_dir("input-invalid");
        let adapter = LocalFileShareAdapter::new(root.clone());
        let result = adapter.publish_at(
            &source(&input_dir),
            ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(0) },
            1,
        );
        assert!(matches!(result, Err(ShareError::InvalidExpiration)));
        assert!(!root.exists());
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(input_dir);
    }
}
