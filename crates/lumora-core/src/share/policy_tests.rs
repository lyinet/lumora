use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("lumora-copy-{}", new_share_id().unwrap()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn adapter(&self) -> LocalFileShareAdapter {
        LocalFileShareAdapter::new(self.0.join("分享 #1"))
    }
    fn source(&self) -> ShareSource {
        let path = self.0.join("画面.PNG");
        fs::write(&path, b"flat export").unwrap();
        ShareSource::from_capture(&path).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

const PRIVATE: ShareOptions = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(60) };
const LIMIT: SharePolicy = SharePolicy { require_private: true, max_lifetime_secs: Some(60) };

#[test]
fn policy_boundaries_and_default_compatibility() {
    for privacy in [SharePrivacy::Private, SharePrivacy::Public] {
        for seconds in [None, Some(0), Some(1), Some(60), Some(61), Some(u64::MAX)] {
            let options = ShareOptions { privacy, expires_in_secs: seconds };
            for now in [0, 100, u64::MAX] {
                assert_eq!(SharePolicy::default().expires_at(options, now).ok(), options.expires_at(now).ok());
                let allowed = privacy == SharePrivacy::Private && matches!(seconds, Some(1..=60)) && now != u64::MAX;
                assert_eq!(LIMIT.expires_at(options, now).is_ok(), allowed);
            }
        }
    }
    assert_eq!(LIMIT.expires_at(PRIVATE, 10).unwrap(), Some(70));
    assert!(matches!(LIMIT.expires_at(PRIVATE, u64::MAX), Err(ShareError::InvalidExpiration)));
}

struct NoUpload;
impl S3CompatibleStore for NoUpload {
    fn put_file(&self, _: &str, _: &ShareSource, _: &ShareObjectMetadata) -> Result<(), ShareError> {
        panic!("unexpected upload")
    }
    fn delete_object(&self, _: &str) -> Result<(), ShareError> {
        panic!("unexpected cleanup")
    }
    fn share_url(&self, _: &str, _: SharePrivacy, _: Option<u64>) -> Result<String, ShareError> {
        panic!("unexpected URL")
    }
    fn multipart(&self) -> Option<&dyn MultipartStore> {
        panic!("unexpected multipart probe")
    }
}

#[test]
fn denied_before_local_or_remote_io() {
    let f = Fixture::new();
    let local = f.adapter().with_policy(LIMIT);
    let remote = S3CompatibleShareAdapter::new(NoUpload, "captures").with_policy(LIMIT);
    let source = f.source();
    for options in [ShareOptions::default(), ShareOptions { expires_in_secs: None, ..PRIVATE }] {
        for result in [local.publish(&source, options), remote.publish(&source, options)] {
            if options.privacy == SharePrivacy::Public {
                assert!(matches!(result, Err(ShareError::PublicDisabled)));
            } else {
                assert!(matches!(result, Err(ShareError::LifetimeExceeded)));
            }
        }
    }
    assert!(!local.root().exists());
}

#[cfg(unix)]
#[test]
fn first_and_repeat_publications_set_exact_modes_and_keep_manifest_format() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    let store = LocalFileShareAdapter::new(f.0.join("nested/分享 #1"));
    let source = f.source();
    fs::set_permissions(source.path(), fs::Permissions::from_mode(0o751)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    for (privacy, directory, payload) in [(SharePrivacy::Private, 0o700, 0o600), (SharePrivacy::Public, 0o755, 0o644)] {
        let options = ShareOptions { privacy, expires_in_secs: Some(60) };
        let link = store.publish_at(&source, options, 100).unwrap();
        let dir = store.root().join(link.id.as_str());
        let manifest = dir.join(MANIFEST_FILE_NAME);
        assert_eq!(mode(&dir), directory);
        assert_eq!(mode(&dir.join(PAYLOAD_FILE_NAME)), payload);
        assert_eq!(mode(&manifest), 0o600);
        assert_eq!(store.open_at(&link, 159).unwrap(), b"flat export");
        let expected = ShareManifest {
            link,
            file_name: Cow::Borrowed(source.file_name()),
            content_type: Cow::Borrowed(source.content_type()),
        };
        assert_eq!(fs::read(manifest).unwrap(), serde_json::to_vec_pretty(&expected).unwrap());
    }
    assert_eq!(mode(source.path()), 0o751);
    assert_eq!(store.list().unwrap().len(), 2);
}

#[test]
fn failed_publication_leaves_the_root_and_other_shares_alone() {
    let f = Fixture::new();
    let store = f.adapter();
    let source = f.source();
    fs::write(store.root(), b"keep").unwrap();
    assert!(matches!(store.publish_at(&source, ShareOptions::default(), 100), Err(ShareError::Io(_))));
    assert_eq!(fs::read(store.root()).unwrap(), b"keep");
    fs::remove_file(store.root()).unwrap();

    let link = store.publish_at(&source, ShareOptions::default(), 100).unwrap();
    fs::remove_file(source.path()).unwrap();
    assert!(matches!(store.publish_at(&source, ShareOptions::default(), 101), Err(ShareError::Io(_))));
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 1);
    assert_eq!(store.open_at(&link, 101).unwrap(), b"flat export");
}

#[test]
fn restart_recovers_links_without_source_and_honors_deadline() {
    let f = Fixture::new();
    assert!(f.adapter().list().unwrap().is_empty());
    let source = f.source();
    let a = f.adapter().with_policy(LIMIT).publish_at(&source, PRIVATE, 5).unwrap();
    let b = f.adapter().publish_at(&source, ShareOptions { expires_in_secs: None, ..PRIVATE }, 10).unwrap();
    fs::remove_file(source.path()).unwrap();
    let adapter = f.adapter();
    let list = adapter.list().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].link, b);
    assert_eq!(list[1].link, a);
    assert_eq!(list[1].file_name, "画面.PNG");
    assert!(a.url.contains("%E5%88%86%E4%BA%AB%20%231/"));
    adapter.validate_at(&a, 64).unwrap();
    assert!(matches!(adapter.validate_at(&a, 65), Err(ShareError::Expired)));
    assert_eq!(adapter.purge_expired(65).unwrap(), 1);
    assert!(adapter.validate_at(&a, 64).is_err());
    assert_eq!(adapter.open_at(&b, u64::MAX).unwrap(), b"flat export");
    adapter.revoke(&b).unwrap();
    adapter.revoke(&b).unwrap();
    assert!(adapter.list().unwrap().is_empty());
}

#[test]
fn scans_handle_mixed_manifest_sizes_and_recheck_changes() {
    let fixture = Fixture::new();
    let store = LocalFileShareAdapter::new(fixture.0.join("分享 % #1//"));
    let source = fixture.source();
    let name = "画面".repeat(1024);
    let large = ShareSource::new(source.path().to_owned(), &name, source.content_type()).unwrap();
    let older = store.publish_at(&large, PRIVATE, 1).unwrap();
    let newer = store.publish_at(&source, PRIVATE, 2).unwrap();
    let entries = store.list().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].link == newer && entries[0].file_name == source.file_name());
    assert!(entries[1].link == older && entries[1].file_name == name);
    store.validate_at(&older, 60).unwrap();

    let dir = store.share_dir(&older.id);
    let path = dir.join(MANIFEST_FILE_NAME);
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b'!');
    fs::write(path, bytes).unwrap();
    assert!(store.validate_at(&older, 60).is_err());
    assert_eq!(store.list().unwrap(), entries[..1]);
    assert_eq!(store.purge_and_next(61).unwrap(), (0, Some(62)));
    assert!(dir.join(PAYLOAD_FILE_NAME).exists());
}

#[test]
fn manifest_strings_borrow_plain_text_and_decode_escapes() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let source = fixture.source();
    let escaped = ShareSource::new(source.path().to_owned(), "a \"画面\".png", "image/png; name=\"a\"").unwrap();
    let mut expected = Vec::new();
    for (index, export) in [&source, &escaped].into_iter().enumerate() {
        let link = store.publish_at(export, PRIVATE, index as u64).unwrap();
        let bytes = fs::read(store.share_dir(&link.id).join(MANIFEST_FILE_NAME)).unwrap();
        let manifest: ShareManifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest.file_name, export.file_name());
        assert_eq!(manifest.content_type, export.content_type());
        assert_eq!(matches!(manifest.file_name, Cow::Borrowed(_)), index == 0);
        assert_eq!(matches!(manifest.content_type, Cow::Borrowed(_)), index == 0);
        store.validate_at(&link, 10).unwrap();
        expected.push(LocalShare { link, file_name: export.file_name().to_owned() });
    }
    expected.reverse();
    assert_eq!(store.list().unwrap(), expected);
    assert_eq!(store.purge_and_next(60).unwrap(), (1, Some(61)));
    assert_eq!(store.list().unwrap(), expected[..1]);
}

#[test]
fn escaped_link_fields_survive_listing_and_revalidation() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let source = fixture.source();
    let link = store.publish_at(&source, PRIVATE, 1).unwrap();
    let path = store.share_dir(&link.id).join(MANIFEST_FILE_NAME);
    let json = fs::read_to_string(&path).unwrap();
    // Escape the first hex digit wherever the id occurs, and every slash.
    let id = link.id.as_str();
    let escaped_id = format!(r"\u{:04x}{}", id.as_bytes()[0], &id[1..]);
    fs::write(&path, json.replace(id, &escaped_id).replace('/', r"\/")).unwrap();
    let later = store.publish_at(&source, PRIVATE, 2).unwrap();
    let entries = store.list().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].link, later);
    assert_eq!(entries[1].link, link);
    store.validate_at(&entries[1].link, 60).unwrap();
    assert_eq!(store.purge_and_next(60).unwrap(), (0, Some(61)));
    store.revoke(&link).unwrap();
    assert_eq!(store.list().unwrap(), entries[..1]);
}

#[test]
fn malformed_manifest_id_never_authorizes_deletion() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    let dir = store.share_dir(&link.id);
    let path = dir.join(MANIFEST_FILE_NAME);
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    json["link"]["id"] = "invalid".into();
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(matches!(store.validate_at(&link, 60), Err(ShareError::Metadata(_))));
    assert!(store.revoke(&link).is_err());
    assert!(store.list().unwrap().is_empty());
    assert_eq!(store.purge_and_next(61).unwrap(), (0, None));
    assert!(dir.join(PAYLOAD_FILE_NAME).is_file());
}

#[test]
fn sweep_skips_invalid_names_and_media_types_even_after_decoding() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let source = fixture.source();
    for field in ["file_name", "content_type"] {
        let link = store.publish_at(&source, PRIVATE, 1).unwrap();
        let dir = store.share_dir(&link.id);
        let path = dir.join(MANIFEST_FILE_NAME);
        let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        json[field] = serde_json::Value::String(" \t\n".into());
        fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        assert!(store.validate_at(&link, 10).is_err());
        assert!(store.revoke(&link).is_err());
        assert!(dir.join(PAYLOAD_FILE_NAME).is_file());
    }
    let expired = store.publish_at(&source, PRIVATE, 2).unwrap();
    let live = store.publish_at(&source, PRIVATE, 3).unwrap();
    assert_eq!(store.purge_and_next(62).unwrap(), (1, Some(63)));
    assert!(!store.share_dir(&expired.id).exists());
    assert_eq!(store.list().unwrap(), [LocalShare { link: live, file_name: source.file_name().into() }]);
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 3);
}

#[cfg(unix)]
#[test]
fn root_url_is_only_needed_for_publication_and_manifest_checks() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    assert_eq!(store.purge_and_next(1).unwrap(), (0, None));
    fs::create_dir(store.root()).unwrap();
    assert!(store.list().unwrap().is_empty());
    assert!(store.root_url.get().is_none());

    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    assert!(store.root_url.get().is_some());
    let reopened = fixture.adapter();
    assert_eq!(reopened.purge_and_next(2).unwrap(), (0, Some(61)));
    assert_eq!(reopened.root_url.get(), store.root_url.get());
    reopened.revoke(&link).unwrap();

    let fresh = fixture.adapter();
    fresh.revoke(&link).unwrap();
    assert!(fresh.root_url.get().is_none());
    assert!(reopened.list().unwrap().is_empty());
}

#[test]
fn file_url_preserves_ascii_runs_and_escapes_each_utf8_byte() {
    for (path, encoded) in [
        ("", ""),
        ("a-z/A_Z.09~/", "a-z/A_Z.09~/"),
        (" #?%/", "%20%23%3F%25/"),
        ("分享/a b/é✍", "%E5%88%86%E4%BA%AB/a%20b/%C3%A9%E2%9C%8D"),
        ("📷", "%F0%9F%93%B7"),
    ] {
        assert_eq!(file_url(Path::new(path)), format!("file://{encoded}"));
    }
    for b in 0_u8..=127 {
        let ch = char::from(b);
        let expected = match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '.' | '_' | '~' | '/' => ch.to_string(),
            _ => format!("%{b:02X}"),
        };
        assert_eq!(file_url(Path::new(&format!("x{ch}y"))), format!("file://x{expected}y"));
    }
}

#[cfg(unix)]
#[test]
fn file_url_encodes_replacement_characters_for_non_utf8_paths() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/x\xff\xfey/"));
    assert_eq!(file_url(path), "file:///x%EF%BF%BD%EF%BF%BDy/");
}

#[cfg(unix)]
#[test]
fn published_urls_match_full_payload_paths_after_restart() {
    use std::os::unix::ffi::OsStrExt;

    let fixture = Fixture::new();
    let source = fixture.source();
    for name in [b"plain".as_slice(), "分享 % #?//".as_bytes(), b"nested/./child", b"non-utf8-\xff"] {
        // APFS stores directory names as UTF-8 and rejects other bytes with
        // EILSEQ. Linux can still publish under a non-UTF-8 root.
        if cfg!(target_os = "macos") && std::str::from_utf8(name).is_err() {
            continue;
        }
        let root = fixture.0.join(std::ffi::OsStr::from_bytes(name));
        let store = LocalFileShareAdapter::new(root.clone());
        let link = store.publish_at(&source, PRIVATE, 1).unwrap();
        let payload = root.join(link.id.as_str()).join(PAYLOAD_FILE_NAME);
        // The original writer encoded the entire path, including the suffix.
        assert_eq!(link.url, file_url(&payload));
        let reopened = LocalFileShareAdapter::new(root);
        reopened.validate_at(&link, 60).unwrap();
        assert_eq!(reopened.list().unwrap()[0].link, link);
        assert_eq!(reopened.purge_and_next(61).unwrap(), (1, None));
        assert!(!payload.exists());
    }
}

#[test]
fn persisted_url_must_match_both_root_and_object_key() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    let dir = store.share_dir(&link.id);
    let path = dir.join(MANIFEST_FILE_NAME);
    let bytes = fs::read(&path).unwrap();
    let mut manifest: ShareManifest = serde_json::from_slice(&bytes).unwrap();
    for url in [link.url.replace("%23", "#"), format!("{}x", link.url)] {
        manifest.link.url = url;
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert!(store.validate_at(&manifest.link, 10).is_err());
        assert!(store.revoke(&manifest.link).is_err());
        assert_eq!(store.purge_expired(61).unwrap(), 0);
        assert!(dir.join(PAYLOAD_FILE_NAME).exists());
    }
}

#[test]
fn only_revoke_treats_a_missing_directory_as_success() {
    use std::io::ErrorKind::NotFound;

    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    assert_eq!(store.purge_expired(61).unwrap(), 1);
    assert!(!store.share_dir(&link.id).exists());

    let check_missing = || {
        store.revoke(&link).unwrap();
        assert!(matches!(store.validate_at(&link, 2), Err(ShareError::Io(e)) if e.kind() == NotFound));
        assert!(matches!(store.open_at(&link, 2), Err(ShareError::Io(e)) if e.kind() == NotFound));
        let mut bad = link.clone();
        bad.object_key.push('x');
        assert!(matches!(store.revoke(&bad), Err(ShareError::InvalidLink(_))));
    };
    check_missing();
    fs::remove_dir(store.root()).unwrap();
    check_missing();
    assert!(!store.root().exists());
}

#[test]
fn repeated_revoke_rechecks_replaced_directory() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    let dir = store.share_dir(&link.id);
    store.revoke(&link).unwrap();
    store.revoke(&link).unwrap();

    fs::write(&dir, b"keep").unwrap();
    assert!(matches!(store.revoke(&link), Err(ShareError::InvalidLink(_))));
    assert_eq!(fs::read(&dir).unwrap(), b"keep");
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    store.revoke(&link).unwrap();
    let payload = dir.join(PAYLOAD_FILE_NAME);
    fs::write(&payload, b"keep").unwrap();
    assert!(matches!(store.revoke(&link), Err(ShareError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
    assert_eq!(fs::read(payload).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn dangling_directory_symlink_is_not_an_absent_share() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    store.revoke(&link).unwrap();
    let dir = store.share_dir(&link.id);
    std::os::unix::fs::symlink(fixture.0.join("missing"), &dir).unwrap();
    assert!(matches!(store.revoke(&link), Err(ShareError::InvalidLink(_))));
    assert!(dir.is_symlink());
}

#[test]
fn missing_manifest_does_not_authorize_orphan_removal() {
    let fixture = Fixture::new();
    let store = fixture.adapter();
    let link = store.publish_at(&fixture.source(), PRIVATE, 1).unwrap();
    let dir = store.share_dir(&link.id);
    fs::remove_file(dir.join(MANIFEST_FILE_NAME)).unwrap();
    assert!(store.revoke(&link).is_err());
    assert_eq!(fs::read(dir.join(PAYLOAD_FILE_NAME)).unwrap(), b"flat export");
    fs::remove_file(dir.join(PAYLOAD_FILE_NAME)).unwrap();
    store.revoke(&link).unwrap();
}

#[test]
fn reject_mismatched_links_and_keep_unrelated_files() {
    let f = Fixture::new();
    let store = f.adapter();
    let a = store.publish_at(&f.source(), PRIVATE, 1).unwrap();
    for change in 0..5 {
        let mut bad = a.clone();
        match change {
            0 => bad.url.push('x'),
            1 => bad.privacy = SharePrivacy::Public,
            2 => bad.created_at += 1,
            3 => bad.object_key.push('x'),
            _ => bad.expires_at = None,
        }
        assert!(store.validate_at(&bad, 2).is_err());
        assert!(store.revoke(&bad).is_err());
    }
    let dir = store.share_dir(&a.id);
    let copied = store.share_dir(&new_share_id().unwrap());
    fs::create_dir(&copied).unwrap();
    fs::copy(dir.join(MANIFEST_FILE_NAME), copied.join(MANIFEST_FILE_NAME)).unwrap();
    fs::write(copied.join(PAYLOAD_FILE_NAME), b"unrelated").unwrap();
    fs::write(dir.join("keep"), b"keep").unwrap();
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(store.purge_expired(61).unwrap(), 1);
    assert!(copied.join(PAYLOAD_FILE_NAME).exists());
    assert!(dir.join("keep").exists());
    store.revoke(&a).unwrap();
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn editable_and_non_media_files_are_excluded() {
    let f = Fixture::new();
    for name in ["image.lumora", "movie.json", "draft.lumorarec", "image.png.txt", "no-extension"] {
        let file = f.0.join(name);
        fs::write(&file, b"sidecar").unwrap();
        assert!(ShareSource::from_capture(&file).is_err());
    }
    for name in ["image.png", "image.JpG", "clip.gif", "clip.mp4", "clip.MOV"] {
        let file = f.0.join(name);
        fs::write(&file, b"export").unwrap();
        assert!(ShareSource::from_capture(&file).is_ok());
    }
}

#[cfg(unix)]
#[test]
fn symlinks_do_not_substitute_for_a_copy_or_metadata() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let f = Fixture::new();
    let store = f.adapter();
    let source = f.source();
    let alias = f.0.join("alias.png");
    symlink(source.path(), &alias).unwrap();
    assert!(ShareSource::from_capture(&alias).is_err());
    let link = store.publish_at(&source, PRIVATE, 1).unwrap();
    let dir = store.share_dir(&link.id);
    assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    let manifest = dir.join(MANIFEST_FILE_NAME);
    assert_eq!(fs::metadata(&manifest).unwrap().permissions().mode() & 0o777, 0o600);
    let payload = dir.join(PAYLOAD_FILE_NAME);
    // The target itself would pass both the type and permission checks.
    let original = f.0.join("original");
    fs::rename(&payload, &original).unwrap();
    symlink(&original, &payload).unwrap();
    assert!(matches!(store.validate_at(&link, 3), Err(ShareError::InvalidLink(_))));
    assert!(matches!(store.open_at(&link, 3), Err(ShareError::InvalidLink(_))));
    let saved = f.0.join("saved");
    fs::rename(&manifest, &saved).unwrap();
    symlink(saved, manifest).unwrap();
    assert!(store.list().unwrap().is_empty());
    assert_eq!(store.purge_expired(100).unwrap(), 0);
    assert!(store.revoke(&link).is_err());
    assert!(source.path().exists());
}

#[test]
fn sweep_returns_the_next_deadline_and_ignores_permanent_links() {
    let f = Fixture::new();
    let adapter = f.adapter();
    let source = f.source();
    for now in [60, 20, 10, 20] {
        adapter.publish_at(&source, PRIVATE, now).unwrap();
    }
    let permanent = adapter.publish_at(&source, ShareOptions { expires_in_secs: None, ..PRIVATE }, 5).unwrap();
    for (now, expected) in [(1, (0, Some(70))), (70, (1, Some(80))), (80, (2, Some(120))), (121, (1, None))] {
        assert_eq!(adapter.purge_and_next(now).unwrap(), expected);
    }
    let remaining = adapter.list().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].link, permanent);
    adapter.validate_at(&permanent, 121).unwrap();
}

#[cfg(unix)]
#[test]
fn widened_private_file_cannot_be_recopied_but_can_be_revoked() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let store = f.adapter();
    let link = store.publish_at(&f.source(), PRIVATE, 10).unwrap();
    let payload = store.share_dir(&link.id).join(PAYLOAD_FILE_NAME);
    for mode in [0o644, 0o004] {
        fs::set_permissions(&payload, fs::Permissions::from_mode(mode)).unwrap();
        assert!(matches!(store.validate_at(&link, 11), Err(ShareError::InvalidLink(_))));
        assert!(matches!(store.open_at(&link, 11), Err(ShareError::InvalidLink(_))));
    }
    store.revoke(&link).unwrap();
    assert!(!payload.exists());
}

#[test]
fn payload_checks_follow_replacements_and_preserve_read_errors() {
    let f = Fixture::new();
    let store = f.adapter();
    let link = store.publish_at(&f.source(), PRIVATE, 10).unwrap();
    let payload = store.share_dir(&link.id).join(PAYLOAD_FILE_NAME);
    for len in [0, 1, 8191, 8192, 8193, 65536] {
        let bytes: Vec<_> = (0..len).map(|i| i as u8).collect();
        fs::write(&payload, &bytes).unwrap();
        store.validate_at(&link, 69).unwrap();
        assert!(store.open_at(&link, 69).unwrap() == bytes);
    }
    fs::remove_file(&payload).unwrap();
    assert!(matches!(store.validate_at(&link, 69), Err(ShareError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
    assert!(matches!(store.open_at(&link, 69), Err(ShareError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
    fs::create_dir(&payload).unwrap();
    assert!(matches!(store.validate_at(&link, 69), Err(ShareError::InvalidLink(_))));
    assert!(matches!(store.open_at(&link, 69), Err(ShareError::InvalidLink(_))));
    assert!(matches!(store.open_at(&link, 70), Err(ShareError::Expired)));
}
