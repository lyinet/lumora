//! Sequential uploads. The store owns the upload ID and the ordered part receipts.

use std::fs::{self, File};
use std::io::Read;
use std::time::Duration;

use super::{S3CompatibleStore, ShareError, ShareObjectMetadata, ShareSource};

/// Payload buffer size. A file fitting in one buffer uses a single PUT.
pub const PART_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARTS: u64 = 10_000;

/// Optional capability returned by [`S3CompatibleStore::multipart`].
pub trait MultipartStore {
    /// Start one upload, preserving the same metadata as a single PUT.
    fn begin_multipart(
        &self,
        key: &str,
        metadata: &ShareObjectMetadata,
        total_bytes: u64,
    ) -> Result<Box<dyn MultipartUpload + '_>, ShareError>;
}

/// One in-flight upload. The caller never uploads parts concurrently.
pub trait MultipartUpload {
    /// Record the receipt for this one-based part number on success. A retry
    /// sends identical bytes and replaces any previous receipt for that number.
    fn put_part(&mut self, number: u32, bytes: &[u8]) -> Result<(), ShareError>;

    /// Commit all receipts in order. Called once, only after every part succeeds.
    fn complete(&mut self) -> Result<(), ShareError>;

    /// Discard uncommitted parts. Also attempted if completion returns an error.
    fn abort(&mut self) -> Result<(), ShareError>;
}

fn put_with_retry(
    store: &dyn S3CompatibleStore,
    mut send: impl FnMut() -> Result<(), ShareError>,
) -> Result<(), ShareError> {
    for millis in [50, 100] {
        let Err(error) = send() else { return Ok(()) };
        let Some(delay) = store.retry_delay(&error, Duration::from_millis(millis)) else {
            return Err(error);
        };
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    send()
}

fn needs_multipart(len: u64) -> Result<bool, ShareError> {
    let count = len.div_ceil(PART_BYTES as u64);
    if count > MAX_PARTS {
        return Err(ShareError::InvalidSource("too many upload parts".into()));
    }
    Ok(count > 1)
}

pub(super) fn put(
    store: &dyn S3CompatibleStore,
    key: &str,
    source: &ShareSource,
    metadata: &ShareObjectMetadata,
) -> Result<(), ShareError> {
    let single = || put_with_retry(store, || store.put_file(key, source, metadata));
    let Some(multipart) = store.multipart() else { return single() };
    let info = fs::metadata(source.path())?;
    if !info.is_file() {
        return Err(ShareError::InvalidSource("expected a regular file".into()));
    }
    let len = info.len();
    if !needs_multipart(len)? {
        return single();
    }

    let mut file = File::open(source.path())?;
    let mut upload = multipart.begin_multipart(key, metadata, len)?;
    let result = send_parts(store, &mut *upload, &mut file, len).and_then(|()| upload.complete());
    if result.is_err() {
        // Preserve the original failure even if the transport cannot clean up.
        let _ = upload.abort();
    }
    result
}

fn send_parts(
    store: &dyn S3CompatibleStore,
    upload: &mut dyn MultipartUpload,
    file: &mut File,
    total_bytes: u64,
) -> Result<(), ShareError> {
    // Align the payload for large sequential copies without zeroing a whole part.
    const ALIGN: usize = 64;
    let mut buffer = Vec::<u8>::with_capacity(PART_BYTES + ALIGN);
    let padding = (buffer.as_ptr() as usize).wrapping_neg() % ALIGN;
    buffer.resize(padding, 0);
    let mut remaining = total_bytes;
    let mut number = 1;
    while remaining > 0 {
        let len = remaining.min(PART_BYTES as u64);
        if number == 1 {
            // Initialize the first full part without zeroing the payload.
            if file.take(len).read_to_end(&mut buffer)? as u64 != len {
                return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
            }
        } else {
            // Later parts fit in the initialized slice. Trim the tail before
            // reading so neither a short read nor file growth can leak bytes.
            buffer.truncate(padding + len as usize);
            file.read_exact(&mut buffer[padding..])?;
        }
        put_with_retry(store, || upload.put_part(number, &buffer[padding..]))?;
        remaining -= len;
        number += 1;
    }
    // A resize can also occur while the transport is sending the last part.
    if file.metadata()?.len() != total_bytes {
        return Err(ShareError::InvalidSource("file length changed during upload".into()));
    }
    Ok(())
}

#[test]
fn part_limit_is_checked_without_allocating_a_large_file() {
    let part = PART_BYTES as u64;
    assert!(!needs_multipart(0).unwrap());
    assert!(!needs_multipart(part).unwrap());
    assert!(needs_multipart(part + 1).unwrap());
    assert!(needs_multipart(MAX_PARTS * part).unwrap());
    for len in [MAX_PARTS * part + 1, u64::MAX] {
        assert!(matches!(needs_multipart(len), Err(ShareError::InvalidSource(_))));
    }
}
