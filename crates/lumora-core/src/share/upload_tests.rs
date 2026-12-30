//! Contract tests for the injected store, without network requests or real delays.

use super::*;
use std::io::{Error, ErrorKind};
use std::sync::Mutex;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    Single,
    Begin,
    Part(u32, usize),
    Wait(u64),
    Complete,
    Abort,
    Url,
    Delete,
}
use Call::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    Transient(Option<u32>, usize),
    Permanent,
    Start,
    Finish,
    Link,
    ResizeOnBegin(u64),
    TruncateAndRetry(u32),
    Resize(u32, u64),
}

struct Store {
    source: ShareSource,
    expected: Vec<u8>,
    multipart: bool,
    fault: Fault,
    calls: Mutex<Vec<Call>>,
    key: Mutex<Option<String>>,
    buffer: Mutex<Option<usize>>,
}

impl Store {
    fn new(len: usize, fault: Fault) -> Self {
        let path = std::env::temp_dir().join(format!("lumora-upload-{}.mp4", new_share_id().unwrap()));
        let mut expected = vec![0; len];
        for (index, part) in expected.chunks_mut(PART_BYTES).enumerate() {
            part.fill(3 + index as u8);
        }
        fs::write(&path, &expected).unwrap();
        Self {
            source: ShareSource::from_path(&path).unwrap(),
            expected,
            multipart: true,
            fault,
            calls: Mutex::default(),
            key: Mutex::default(),
            buffer: Mutex::default(),
        }
    }

    fn record(&self, call: Call) {
        self.calls.lock().unwrap().push(call);
    }

    fn check_key(&self, key: &str) {
        assert!(key.starts_with("exports/") && key.ends_with("/payload"));
        assert_eq!(self.key.lock().unwrap().get_or_insert_with(|| key.into()), key);
    }

    fn check_metadata(&self, key: &str, metadata: &ShareObjectMetadata) {
        self.check_key(key);
        assert_eq!(metadata.file_name, self.source.file_name());
        assert_eq!(metadata.content_type, "video/mp4");
        assert_eq!(metadata.privacy, SharePrivacy::Private);
        assert_eq!((metadata.created_at, metadata.expires_at), (500, Some(530)));
    }

    fn maybe_fail(&self, number: u32) -> Result<(), ShareError> {
        if let Fault::Transient(target, count) = self.fault {
            let calls = self.calls.lock().unwrap();
            let attempts = calls
                .iter()
                .filter(|call| match call {
                    Single => number == 0,
                    Part(n, _) => *n == number,
                    _ => false,
                })
                .count();
            if target.map_or(true, |n| n == number) && attempts <= count {
                return Err(Error::new(ErrorKind::TimedOut, format!("attempt {attempts}")).into());
            }
        }
        Ok(())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.source.path());
    }
}

impl S3CompatibleStore for Store {
    fn multipart(&self) -> Option<&dyn MultipartStore> {
        self.multipart.then_some(self)
    }

    fn put_file(&self, key: &str, source: &ShareSource, metadata: &ShareObjectMetadata) -> Result<(), ShareError> {
        self.check_metadata(key, metadata);
        assert_eq!(source, &self.source);
        self.record(Single);
        self.maybe_fail(0)
    }

    fn retry_delay(&self, error: &ShareError, backoff: Duration) -> Option<Duration> {
        if matches!(error, ShareError::Io(e) if e.kind() == ErrorKind::TimedOut) {
            self.record(Wait(backoff.as_millis() as u64));
            Some(Duration::ZERO)
        } else {
            None
        }
    }

    fn share_url(&self, key: &str, privacy: SharePrivacy, expires: Option<u64>) -> Result<String, ShareError> {
        self.check_key(key);
        assert_eq!((privacy, expires), (SharePrivacy::Private, Some(530)));
        self.record(Url);
        if self.fault == Fault::Link {
            return Err(ShareError::Backend("link".into()));
        }
        Ok("https://example.invalid/export".into())
    }

    fn delete_object(&self, key: &str) -> Result<(), ShareError> {
        self.check_key(key);
        self.record(Delete);
        Ok(())
    }
}

impl MultipartStore for Store {
    fn begin_multipart(
        &self,
        key: &str,
        metadata: &ShareObjectMetadata,
        total_bytes: u64,
    ) -> Result<Box<dyn MultipartUpload + '_>, ShareError> {
        self.check_metadata(key, metadata);
        self.record(Begin);
        assert_eq!(total_bytes, self.expected.len() as u64);
        if self.fault == Fault::Start {
            return Err(Error::from(ErrorKind::TimedOut).into());
        }
        if let Fault::ResizeOnBegin(len) = self.fault {
            fs::OpenOptions::new().write(true).open(self.source.path())?.set_len(len)?;
        }
        Ok(Box::new(self))
    }
}

impl MultipartUpload for &Store {
    fn put_part(&mut self, number: u32, bytes: &[u8]) -> Result<(), ShareError> {
        self.record(Part(number, bytes.len()));
        let offset = (number as usize - 1) * PART_BYTES;
        assert!(bytes == &self.expected[offset..self.expected.len().min(offset + PART_BYTES)]);
        let address = bytes.as_ptr() as usize;
        assert_eq!(address % 64, 0);
        assert_eq!(*self.buffer.lock().unwrap().get_or_insert(address), address);
        match self.fault {
            Fault::TruncateAndRetry(part) if part == number && self.source.path().metadata()?.len() > 0 => {
                fs::OpenOptions::new().write(true).open(self.source.path())?.set_len(0)?;
                return Err(Error::from(ErrorKind::TimedOut).into());
            }
            Fault::Resize(part, len) if number == part => {
                fs::OpenOptions::new().write(true).open(self.source.path())?.set_len(len)?;
            }
            Fault::Permanent => return Err(ShareError::Backend("part".into())),
            _ => {}
        }
        self.maybe_fail(number)
    }

    fn complete(&mut self) -> Result<(), ShareError> {
        self.record(Complete);
        if self.fault == Fault::Finish {
            return Err(Error::from(ErrorKind::TimedOut).into());
        }
        Ok(())
    }

    fn abort(&mut self) -> Result<(), ShareError> {
        self.record(Abort);
        Err(ShareError::Backend("cleanup".into()))
    }
}

fn publish(store: Store, expected: &[Call]) -> Result<(), ShareError> {
    let adapter = S3CompatibleShareAdapter::new(store, "/exports/");
    let options = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(30) };
    let result = adapter.publish_at(&adapter.store().source, options, 500);
    assert_eq!(*adapter.store().calls.lock().unwrap(), expected);
    if let Ok(link) = &result {
        adapter.store().check_key(&link.object_key);
        assert_eq!((link.created_at, link.expires_at), (500, Some(530)));
        adapter.revoke(link).unwrap();
        assert_eq!(adapter.store().calls.lock().unwrap().last(), Some(&Delete));
    }
    result.map(|_| ())
}

const P: usize = PART_BYTES;

#[cfg(unix)]
#[test]
fn upload_object_keys_preserve_id_padding_and_prefix_boundaries() {
    for value in [0, 1, 0xabcd, 1 << 120, u128::MAX] {
        let id = ShareId::from_bytes(value.to_be_bytes());
        let expected = format!("{value:032x}");
        assert!(id.as_str() == expected);
        for (prefix, directory) in [("", ""), ("///", ""), ("/exports/", "exports/"), ("//a/b//", "a/b/")] {
            let adapter = S3CompatibleShareAdapter::new((), prefix);
            assert!(adapter.object_key(&id) == format!("{directory}{expected}/payload"));
        }
    }
}

#[test]
fn one_put_for_small_files_and_legacy_stores() {
    for len in [0, 1, P] {
        publish(Store::new(len, Fault::None), &[Single, Url]).unwrap();
    }
    let mut store = Store::new(P + 1, Fault::Transient(Some(0), 2));
    store.multipart = false;
    publish(store, &[Single, Wait(50), Single, Wait(100), Single, Url]).unwrap();
}

#[test]
fn batch_reuses_storage_across_short_tails_failures_and_different_payloads() {
    let mut buffer = MultipartBuffer::default();
    let options = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(30) };
    let mut address = None;
    let mut send = |store: Store, expected: &[Call]| {
        let adapter = S3CompatibleShareAdapter::new(store, "/exports/");
        let store = adapter.store();
        let result = adapter.publish_at_with_buffer(&store.source, options, 500, &mut buffer);
        assert_eq!(*store.calls.lock().unwrap(), expected);
        if let Some(current) = *store.buffer.lock().unwrap() {
            assert_eq!(*address.get_or_insert(current), current);
        }
        result
    };

    // A failed start must leave both cold and initialized buffers reusable.
    for tail in [1, 13] {
        let err = send(Store::new(P + tail, Fault::ResizeOnBegin(17)), &[Begin, Abort]).unwrap_err();
        assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
        send(Store::new(P + tail, Fault::None), &[Begin, Part(1, P), Part(2, tail), Complete, Url]).unwrap();
    }
    let short_tail = Store::new(P + 13, Fault::Resize(1, P as u64 + 12));
    let err = send(short_tail, &[Begin, Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
    send(Store::new(17, Fault::None), &[Single, Url]).unwrap();
    let mut next = Store::new(P + 13, Fault::Transient(Some(2), 1));
    next.expected[..P].fill(91);
    next.expected[P..].fill(92);
    fs::write(next.source.path(), &next.expected).unwrap();
    send(next, &[Begin, Part(1, P), Part(2, 13), Wait(50), Part(2, 13), Complete, Url]).unwrap();
}

#[test]
fn warmed_buffer_retries_the_same_first_part_then_aborts_on_short_read() {
    let mut buffer = MultipartBuffer::default();
    let options = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(30) };
    let first = S3CompatibleShareAdapter::new(Store::new(P + 1, Fault::None), "/exports/");
    first.publish_at_with_buffer(&first.store().source, options, 500, &mut buffer).unwrap();

    let mut changed = Store::new(2 * P, Fault::TruncateAndRetry(1));
    changed.expected[..P].fill(77);
    fs::write(changed.source.path(), &changed.expected).unwrap();
    let second = S3CompatibleShareAdapter::new(changed, "/exports/");
    let store = second.store();
    let err = second.publish_at_with_buffer(&store.source, options, 500, &mut buffer).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
    assert_eq!(*store.calls.lock().unwrap(), [Begin, Part(1, P), Wait(50), Part(1, P), Abort]);
    assert_eq!(*store.buffer.lock().unwrap(), *first.store().buffer.lock().unwrap());
}

#[test]
fn batch_checks_expiration_before_touching_the_store() {
    let adapter = S3CompatibleShareAdapter::new(Store::new(1, Fault::None), "/exports/");
    let options = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(0) };
    let result = adapter.publish_with_buffer(&adapter.store().source, options, &mut MultipartBuffer::default());
    assert!(matches!(result, Err(ShareError::InvalidExpiration)));
    assert!(adapter.store().calls.lock().unwrap().is_empty());
}

#[test]
fn retry_only_the_failed_part_then_continue_without_an_empty_tail() {
    publish(
        Store::new(3 * P, Fault::Transient(Some(2), 2)),
        &[Begin, Part(1, P), Part(2, P), Wait(50), Part(2, P), Wait(100), Part(2, P), Part(3, P), Complete, Url],
    )
    .unwrap();
}

#[test]
fn each_part_has_its_own_budget_and_tail_is_exact() {
    publish(
        Store::new(P + 13, Fault::Transient(None, 2)),
        &[
            Begin,
            Part(1, P),
            Wait(50),
            Part(1, P),
            Wait(100),
            Part(1, P),
            Part(2, 13),
            Wait(50),
            Part(2, 13),
            Wait(100),
            Part(2, 13),
            Complete,
            Url,
        ],
    )
    .unwrap();
}

#[test]
fn exhausted_retries_abort_once_and_return_the_last_put_error() {
    let err = publish(
        Store::new(P + 1, Fault::Transient(Some(2), 3)),
        &[Begin, Part(1, P), Part(2, 1), Wait(50), Part(2, 1), Wait(100), Part(2, 1), Abort],
    )
    .unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.to_string() == "attempt 3"));
}

#[test]
fn permanent_error_and_lifecycle_failures_do_not_replay() {
    let err = publish(Store::new(P + 1, Fault::Permanent), &[Begin, Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Backend(s) if s == "part"));
    let err = publish(Store::new(P + 1, Fault::Start), &[Begin]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::TimedOut));
    let err = publish(Store::new(P + 1, Fault::Finish), &[Begin, Part(1, P), Part(2, 1), Complete, Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::TimedOut));
    let err =
        publish(Store::new(P + 1, Fault::Link), &[Begin, Part(1, P), Part(2, 1), Complete, Url, Delete]).unwrap_err();
    assert!(matches!(err, ShareError::Backend(s) if s == "link"));
}

#[test]
fn resize_during_begin_aborts_before_sending_even_a_complete_first_part() {
    let err = publish(Store::new(P + 1, Fault::ResizeOnBegin(P as u64)), &[Begin, Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
    let err = publish(Store::new(P + 1, Fault::ResizeOnBegin(P as u64 + 2)), &[Begin, Abort]).unwrap_err();
    assert!(matches!(err, ShareError::InvalidSource(_)));
}

#[test]
fn short_middle_read_never_sends_a_partial_or_stale_part() {
    let store = Store::new(2 * P + 1, Fault::Resize(1, P as u64 + 17));
    let err = publish(store, &[Begin, Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
}

#[test]
fn short_tail_aborts_before_sending_bytes_from_the_previous_part() {
    let store = Store::new(P + 13, Fault::Resize(1, P as u64 + 12));
    let err = publish(store, &[Begin, Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
}

#[test]
fn growth_before_tail_never_extends_the_announced_payload() {
    let store = Store::new(P + 13, Fault::Resize(1, 2 * P as u64));
    let err = publish(store, &[Begin, Part(1, P), Part(2, 13), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::InvalidSource(_)));
}

#[test]
fn first_retry_reuses_buffered_bytes_after_source_truncation() {
    let store = Store::new(P + 1, Fault::TruncateAndRetry(1));
    let err = publish(store, &[Begin, Part(1, P), Wait(50), Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
}

#[test]
fn tail_retry_resends_only_buffered_tail_then_rejects_truncation() {
    let store = Store::new(P + 13, Fault::TruncateAndRetry(2));
    let err = publish(store, &[Begin, Part(1, P), Part(2, 13), Wait(50), Part(2, 13), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::InvalidSource(_)));
}

#[test]
fn source_length_changed_during_upload_aborts() {
    let err = publish(Store::new(P + 1, Fault::Resize(1, 0)), &[Begin, Part(1, P), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::Io(e) if e.kind() == ErrorKind::UnexpectedEof));
    let err = publish(Store::new(P + 1, Fault::Resize(2, P as u64 + 2)), &[Begin, Part(1, P), Part(2, 1), Abort])
        .unwrap_err();
    assert!(matches!(err, ShareError::InvalidSource(_)));
}

#[test]
fn last_part_cannot_commit_a_truncated_source() {
    let err = publish(Store::new(P + 1, Fault::Resize(2, 0)), &[Begin, Part(1, P), Part(2, 1), Abort]).unwrap_err();
    assert!(matches!(err, ShareError::InvalidSource(_)));
}

#[test]
fn missing_file_fails_before_any_upload() {
    let store = Store::new(0, Fault::None);
    fs::remove_file(store.source.path()).unwrap();
    assert!(matches!(publish(store, &[]), Err(ShareError::Io(e)) if e.kind() == ErrorKind::NotFound));
}
