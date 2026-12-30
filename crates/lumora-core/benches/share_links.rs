//! Local link operations. Use --publish to time the first and later shares
//! of a 64 KiB export. Compare the public read operation with the
//! metadata-only path used by Manage Local Links. Use --revoke to compare
//! first and repeated revocations with reused and fresh adapters. --startup
//! includes creating a fresh adapter for each sweep or list. --roots checks
//! live links under paths with different URL escaping needs. --ids times
//! batches of 4096 calls to ShareId::from_string. No UI or network.
use lumora_core::share::{
    LocalFileShareAdapter, LocalShare, ShareAdapter, ShareError, ShareId, ShareOptions, SharePrivacy, ShareSource,
};
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Copy)]
struct BenchConfig {
    warmup: usize,
    samples: usize,
    rounds: usize,
}

impl BenchConfig {
    fn from_args() -> Self {
        if std::env::args().any(|arg| arg == "--short") {
            Self { warmup: 1, samples: 9, rounds: 2 }
        } else {
            Self { warmup: 3, samples: 21, rounds: 5 }
        }
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn measure<Value>(
    config: BenchConfig,
    mut run: impl FnMut() -> Result<Value, ShareError>,
    check: impl Fn(Value),
) -> (u128, u128) {
    for _ in 0..config.warmup {
        check(run().unwrap());
    }
    let mut samples = vec![0; config.samples];
    for sample in &mut samples {
        let start = Instant::now();
        let result = run().unwrap();
        *sample = start.elapsed().as_nanos();
        check(result);
    }
    samples.sort_unstable();
    (samples[config.samples / 2], samples[(95 * config.samples).div_ceil(100) - 1])
}

fn publish_batch(store: &LocalFileShareAdapter, path: &std::path::Path, config: BenchConfig) -> Vec<LocalShare> {
    fs::write(path, b"export").unwrap();
    let source = ShareSource::from_capture(path).unwrap();
    let mut expected = Vec::new();
    for index in 0..config.warmup + config.samples {
        let options = if index % 2 == 0 {
            ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(60) }
        } else {
            ShareOptions { privacy: SharePrivacy::Public, expires_in_secs: None }
        };
        let link = store.publish_at(&source, options, 100 + index as u64).unwrap();
        expected.push(LocalShare { link, file_name: source.file_name().to_owned() });
    }
    fs::remove_file(path).unwrap();
    expected.reverse();
    expected
}

fn report(config: BenchConfig, method: &str, (p50, p95): (u128, u128)) {
    println!("{method}\t{}\t{}\t{p50}\t{p95}", config.warmup, config.samples);
}

fn publish(path: &std::path::Path, config: BenchConfig) {
    let bytes = vec![0x5a; 64 * 1024];
    fs::write(path, &bytes).unwrap();
    let source = ShareSource::from_capture(path).unwrap();
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    for (label, privacy) in [("private", SharePrivacy::Private), ("public", SharePrivacy::Public)] {
        let options = ShareOptions { privacy, expires_in_secs: Some(60) };
        for (case, first) in [("existing", false), ("first", true)] {
            let method = format!("{case}_{label}");
            // Prepare one adapter per action. Only the first-share case needs
            // a separate, absent root for each sample, including warmup.
            let stores: Vec<_> = (0..config.warmup + config.samples)
                .map(|i| {
                    let index = if first { i } else { 0 };
                    LocalFileShareAdapter::new(path.with_file_name(format!("分享 #1-{method}-{index}")))
                })
                .collect();
            let mut stores = stores.iter();
            let timings = measure(
                config,
                || {
                    let store = stores.next().unwrap();
                    let link = store.publish_at(&source, options, 100)?;
                    Ok((store, link))
                },
                |(store, link)| {
                    assert_eq!(link.privacy, privacy);
                    assert_eq!(link.expires_at, Some(160));
                    assert!(store.open_at(&link, 159).unwrap() == bytes);
                },
            );
            report(config, &method, timings);
        }
    }
}

fn scan_root(
    config: BenchConfig,
    label: &str,
    fresh: &impl Fn() -> LocalFileShareAdapter,
    expected: &[LocalShare],
    next: Option<u64>,
) {
    report(
        config,
        &format!("{label}_sweep"),
        measure(config, || fresh().purge_and_next(130), |result| assert_eq!(result, (0, next))),
    );
    report(config, &format!("{label}_list"), measure(config, || fresh().list(), |shares| assert!(shares == expected)));
}

fn publish_private(store: &LocalFileShareAdapter, path: &std::path::Path) -> LocalShare {
    fs::write(path, b"export").unwrap();
    let source = ShareSource::from_capture(path).unwrap();
    let options = ShareOptions { privacy: SharePrivacy::Private, expires_in_secs: Some(60) };
    let link = store.publish_at(&source, options, 100).unwrap();
    fs::remove_file(path).unwrap();
    LocalShare { link, file_name: source.file_name().to_owned() }
}

fn startup(scratch: &std::path::Path, config: BenchConfig) {
    // Like share_io, build the root path and adapter for every operation.
    // The directory and any published copy are prepared outside timing.
    let parent = scratch.join("Library/Application Support/Lumora");
    fs::create_dir_all(&parent).unwrap();
    let fresh = || LocalFileShareAdapter::new(parent.join("Shares"));

    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    scan_root(config, "missing", &fresh, &[], None);
    let store = fresh();
    assert!(!store.root().try_exists().unwrap());
    fs::create_dir(store.root()).unwrap();
    scan_root(config, "empty", &fresh, &[], None);
    let saved = publish_private(&store, &scratch.join("export.png"));
    scan_root(config, "live", &fresh, &[saved], Some(160));
}

fn roots(scratch: &std::path::Path, config: BenchConfig) {
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    let path = scratch.join("export.png");
    for (label, name) in [
        ("plain", "Library/Support/Lumora"),
        ("app", "Library/Application Support/Lumora"),
        ("escaped", "图片与视频/共享文件 #1%/Library/Application Support/Lumora"),
    ] {
        let parent = scratch.join(name);
        let fresh = || LocalFileShareAdapter::new(parent.join("Shares"));
        let saved = publish_private(&fresh(), &path);
        report(
            config,
            &format!("{label}_validate"),
            measure(config, || fresh().validate_at(black_box(&saved.link), 130), |()| {}),
        );
        scan_root(config, label, &fresh, std::slice::from_ref(&saved), Some(160));
        assert!(matches!(fresh().validate_at(&saved.link, 160), Err(ShareError::Expired)));
        fresh().revoke(&saved.link).unwrap();
        assert!(fresh().list().unwrap().is_empty());
    }
}

fn parse_ids(config: BenchConfig) {
    const BATCH: usize = 4096;
    let lower: String = (0..32).map(|i| char::from_digit(i % 16, 16).unwrap()).collect();
    let mut mixed = lower.clone();
    mixed[..16].make_ascii_uppercase();
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    for (method, value, valid) in [
        ("id_lower", lower.as_str(), true),
        ("id_mixed", mixed.as_str(), true),
        ("id_bad_first", &format!("x{}", &lower[1..]), false),
        ("id_bad_last", &format!("{}x", &lower[..31]), false),
        ("id_short", &lower[..31], false),
    ] {
        let timings = measure(
            config,
            || {
                let mut accepted = 0;
                for _ in 0..BATCH {
                    accepted += usize::from(black_box(ShareId::from_string(black_box(value))).is_ok());
                }
                Ok(accepted)
            },
            |accepted| assert_eq!(accepted, if valid { BATCH } else { 0 }),
        );
        report(config, method, timings);
    }
}

fn manage(store: &LocalFileShareAdapter, path: &std::path::Path, config: BenchConfig) {
    let expected = publish_batch(store, path, config);
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    let private = &expected.last().unwrap().link;
    report(config, "validate", measure(config, || store.validate_at(black_box(private), 130), |()| {}));
    report(config, "list", measure(config, || store.list(), |shares| assert!(shares == expected)));
    report(config, "sweep", measure(config, || store.purge_and_next(130), |result| assert_eq!(result, (0, Some(160)))));
    let mut shares = expected.iter();
    report(config, "revoke", measure(config, || store.revoke(&shares.next().unwrap().link), |()| {}));
    assert!(store.list().unwrap().is_empty());
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 0);
}

fn revoke(store: &LocalFileShareAdapter, path: &std::path::Path, config: BenchConfig) {
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    for (prefix, fresh) in [("reuse", false), ("fresh", true)] {
        let batch = publish_batch(store, path, config);
        let run = |case: &str, orphan: bool| {
            let mut shares = batch.iter();
            let timings = measure(
                config,
                || {
                    let link = &shares.next().unwrap().link;
                    Ok(if fresh {
                        LocalFileShareAdapter::new(store.root().to_path_buf()).revoke(link)
                    } else {
                        store.revoke(link)
                    })
                },
                |result| {
                    if orphan {
                        assert!(matches!(result, Err(ShareError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
                    } else {
                        result.unwrap();
                    }
                },
            );
            report(config, &format!("{prefix}_{case}"), timings);
        };
        run("present", false);
        assert_eq!(fs::read_dir(store.root()).unwrap().count(), 0);
        run("missing", false);
        assert_eq!(fs::read_dir(store.root()).unwrap().count(), 0);
        for share in &batch {
            fs::create_dir(store.root().join(share.link.id.as_str())).unwrap();
        }
        run("empty", false);
        for share in &batch {
            fs::write(store.root().join(&share.link.object_key), b"keep").unwrap();
        }
        run("orphan", true);
        for share in &batch {
            let payload = store.root().join(&share.link.object_key);
            assert_eq!(fs::read(&payload).unwrap(), b"keep");
            fs::remove_file(payload).unwrap();
            fs::remove_dir(store.root().join(share.link.id.as_str())).unwrap();
        }
    }
}

fn main() {
    let config = BenchConfig::from_args();
    if std::env::args().any(|arg| arg == "--ids") {
        return parse_ids(config);
    }
    let path = std::env::temp_dir().join(format!("lumora-links-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    if std::env::args().any(|arg| arg == "--startup") {
        return startup(&scratch.0, config);
    }
    if std::env::args().any(|arg| arg == "--roots") {
        return roots(&scratch.0, config);
    }
    let store = LocalFileShareAdapter::new(scratch.0.join("分享 #1"));
    let path = scratch.0.join("export.png");
    if std::env::args().any(|arg| arg == "--publish") {
        return publish(&path, config);
    }
    if std::env::args().any(|arg| arg == "--revoke") {
        return revoke(&store, &path, config);
    }
    if std::env::args().any(|arg| arg == "--manage") {
        return manage(&store, &path, config);
    }
    println!("round\tbytes\tprivacy\tmethod\twarmup\tsamples\tp50_ns\tp95_ns");
    for (len, privacy) in
        [(0, SharePrivacy::Private), (64 * 1024, SharePrivacy::Public), (4 * 1024 * 1024, SharePrivacy::Private)]
    {
        let bytes = vec![0x5a; len];
        fs::write(&path, &bytes).unwrap();
        let source = ShareSource::from_capture(&path).unwrap();
        let options = ShareOptions { privacy, expires_in_secs: Some(60) };
        let link = store.publish_at(&source, options, 100).unwrap();
        fs::remove_file(&path).unwrap();
        let saved = store.list().unwrap().pop().unwrap().link;
        assert_eq!(saved, link);
        assert_eq!(store.open_at(&saved, 159).unwrap(), bytes);
        store.validate_at(&saved, 159).unwrap();
        assert!(matches!(store.validate_at(&saved, 160), Err(ShareError::Expired)));
        assert!(matches!(store.open_at(&saved, 160), Err(ShareError::Expired)));
        let mut altered = saved.clone();
        altered.expires_at = None;
        assert!(store.validate_at(&altered, 160).is_err() && store.open_at(&altered, 160).is_err());

        for round in 1..=config.rounds {
            for read in [round % 2 == 1, round % 2 == 0] {
                let (method, (p50, p95)) = if read {
                    (
                        "open",
                        measure(
                            config,
                            || store.open_at(black_box(&saved), black_box(159)).map(|data| drop(black_box(data))),
                            |()| {},
                        ),
                    )
                } else {
                    ("validate", measure(config, || store.validate_at(black_box(&saved), black_box(159)), |()| {}))
                };
                println!("{round}\t{len}\t{privacy:?}\t{method}\t{}\t{}\t{p50}\t{p95}", config.warmup, config.samples);
            }
        }
        store.revoke(&saved).unwrap();
        assert!(store.validate_at(&saved, 159).is_err() && store.open_at(&saved, 159).is_err());
        assert!(store.list().unwrap().is_empty());
    }
}
