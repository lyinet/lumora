//! Sequential uploads. The store owns the upload ID and the ordered part receipts.

use std::fs::{self, File};
use std::io::{self, Read};
use std::time::Duration;

use super::{S3CompatibleStore, ShareError, ShareObjectMetadata, ShareSource};

/// Payload buffer size. A file fitting in one buffer uses a single PUT.
pub const PART_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARTS: u64 = 10_000;

/// Scratch space for a sequence of multipart uploads. Starts empty and
/// retains one aligned part (about 8 MiB) after its first multipart read.
/// Drop it at the end of the batch. The storage can contain previous payload
/// bytes. Each read overwrites the bytes to send. Dropping does not erase them.
#[derive(Default)]
pub struct MultipartBuffer {
    bytes: Vec<u8>,
}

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
    scratch: Option<&mut MultipartBuffer>,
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
    let result = send_parts(store, &mut *upload, &mut file, len, scratch).and_then(|()| upload.complete());
    if result.is_err() {
        // Preserve the original failure even if the transport cannot clean up.
        let _ = upload.abort();
    }
    result
}

// A part can only be sent in full, even when the file shrinks mid-read.
fn read_first_part(file: &mut File, buffer: &mut Vec<u8>, len: usize) -> io::Result<()> {
    let start = buffer.len();
    #[cfg(unix)]
    let read = super::read_into_spare(file, buffer, len)?;
    #[cfg(not(unix))]
    let read = file.take(len as u64).read_to_end(buffer)?;
    if read != len {
        buffer.truncate(start);
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

impl MultipartBuffer {
    fn read_part(&mut self, file: &mut File, len: usize) -> io::Result<&[u8]> {
        let buffer = &mut self.bytes;
        if !buffer.is_empty() {
            // Keep a full part initialized across tails and uploads. Only the
            // requested prefix may be sent, and only after a complete read.
            let padding = buffer.len() - PART_BYTES;
            let part = &mut buffer[padding..][..len];
            file.read_exact(part)?;
            return Ok(part);
        }

        // Multipart uploads always start with a full part. Initialize it
        // directly from the file, once per allocation.
        debug_assert_eq!(len, PART_BYTES);
        const ALIGN: usize = 64;
        buffer.reserve_exact(PART_BYTES + ALIGN);
        let padding = (buffer.as_ptr() as usize).wrapping_neg() % ALIGN;
        buffer.resize(padding, 0);
        if let Err(error) = read_first_part(file, buffer, PART_BYTES) {
            // Discard both the padding and any partial read_to_end output.
            buffer.clear();
            return Err(error);
        }
        Ok(&buffer[padding..])
    }
}

fn send_parts(
    store: &dyn S3CompatibleStore,
    upload: &mut dyn MultipartUpload,
    file: &mut File,
    total_bytes: u64,
    scratch: Option<&mut MultipartBuffer>,
) -> Result<(), ShareError> {
    // Starting a remote upload can take long enough for the source to change.
    // Check the open file before allocating or sending any doomed parts.
    let length_changed = || ShareError::InvalidSource("file length changed during upload".into());
    match file.metadata()?.len().cmp(&total_bytes) {
        std::cmp::Ordering::Less => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
        std::cmp::Ordering::Greater => return Err(length_changed()),
        std::cmp::Ordering::Equal => {}
    }

    // Keep the single-use allocation local so it drops before complete or abort.
    let mut local = MultipartBuffer::default();
    let buffer = scratch.unwrap_or(&mut local);
    let mut remaining = total_bytes;
    let mut number = 1;
    while remaining > 0 {
        let len = remaining.min(PART_BYTES as u64);
        let part = buffer.read_part(file, len as usize)?;
        put_with_retry(store, || upload.put_part(number, part))?;
        remaining -= len;
        number += 1;
    }
    // A resize can also occur while the transport is sending the last part.
    if file.metadata()?.len() != total_bytes {
        return Err(length_changed());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn first_part_joins_short_reads_and_only_exposes_a_complete_part() {
    use std::io::ErrorKind;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;

    // Packet boundaries force short reads without a timing-dependent writer.
    let (sender, receiver) = UnixDatagram::pair().unwrap();
    receiver.set_nonblocking(true).unwrap();
    let mut file = File::from(OwnedFd::from(receiver));
    let mut buffer = Vec::with_capacity(16);
    buffer.push(99);
    sender.send(&[1, 2]).unwrap();
    sender.send(&[3]).unwrap();
    sender.send(&[4, 5]).unwrap();
    read_first_part(&mut file, &mut buffer, 3).unwrap();
    assert_eq!(buffer, [99, 1, 2, 3]);
    read_first_part(&mut file, &mut buffer, 2).unwrap();
    assert_eq!(buffer, [99, 1, 2, 3, 4, 5]);

    sender.send(&[6]).unwrap();
    assert_eq!(read_first_part(&mut file, &mut buffer, 2).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert_eq!(buffer, [99, 1, 2, 3, 4, 5]);
}

#[test]
fn first_part_rejects_early_eof_without_publishing_a_prefix() {
    let path = std::env::temp_dir().join(format!("lumora-part-{}", super::new_share_id().unwrap()));
    fs::write(&path, [1, 2]).unwrap();
    let mut file = File::open(&path).unwrap();
    let mut buffer = Vec::with_capacity(8);
    buffer.push(99);
    let err = read_first_part(&mut file, &mut buffer, 3).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    assert_eq!(buffer, [99]);
    drop(file);
    fs::remove_file(path).unwrap();
}

#[test]
fn failed_first_read_leaves_scratch_ready_for_another_upload() {
    let path = std::env::temp_dir().join(format!("lumora-short-part-{}", super::new_share_id().unwrap()));
    fs::write(&path, [1, 2]).unwrap();
    let mut scratch = MultipartBuffer::default();
    let mut file = File::open(&path).unwrap();
    let err = scratch.read_part(&mut file, PART_BYTES).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    assert!(scratch.bytes.is_empty());
    drop(file);

    fs::write(&path, vec![7; PART_BYTES]).unwrap();
    let mut file = File::open(&path).unwrap();
    let part = scratch.read_part(&mut file, PART_BYTES).unwrap();
    assert_eq!(part.len(), PART_BYTES);
    assert!(part.iter().all(|&b| b == 7));
    drop(file);
    fs::remove_file(path).unwrap();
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
