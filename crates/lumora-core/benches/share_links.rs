//! Warm local link rechecks. Compare the public read operation with the
//! metadata-only path used by Manage Local Links. No AppKit or network.
use lumora_core::share::{
    LocalFileShareAdapter, LocalShare, ShareAdapter, ShareError, ShareOptions, SharePrivacy, ShareSource,
};
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

const WARM: usize = 3;
const SAMPLES: usize = 21;
const ROUNDS: usize = 5;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn measure<Value>(mut run: impl FnMut() -> Result<Value, ShareError>, check: impl Fn(Value)) -> (u128, u128) {
    for _ in 0..WARM {
        check(run().unwrap());
    }
    let mut samples = [0; SAMPLES];
    for sample in &mut samples {
        let start = Instant::now();
        let result = run().unwrap();
        *sample = start.elapsed().as_nanos();
        check(result);
    }
    samples.sort_unstable();
    (samples[SAMPLES / 2], samples[(95 * SAMPLES).div_ceil(100) - 1])
}

fn manage(store: &LocalFileShareAdapter, path: &std::path::Path) {
    fs::write(path, b"export").unwrap();
    let source = ShareSource::from_capture(path).unwrap();
    let mut expected = Vec::new();
    for index in 0..WARM + SAMPLES {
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
    let report = |method: &str, (p50, p95): (u128, u128)| {
        println!("{method}\t{WARM}\t{SAMPLES}\t{p50}\t{p95}");
    };
    println!("method\twarmup\tsamples\tp50_ns\tp95_ns");
    let private = &expected.last().unwrap().link;
    report("validate", measure(|| store.validate_at(black_box(private), 130), |()| {}));
    report("list", measure(|| store.list(), |shares| assert!(shares == expected)));
    report("sweep", measure(|| store.purge_and_next(130), |result| assert_eq!(result, (0, Some(160)))));
    let mut shares = expected.iter();
    report("revoke", measure(|| store.revoke(&shares.next().unwrap().link), |()| {}));
    assert!(store.list().unwrap().is_empty());
    assert_eq!(fs::read_dir(store.root()).unwrap().count(), 0);
}

fn main() {
    let path = std::env::temp_dir().join(format!("lumora-links-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let store = LocalFileShareAdapter::new(scratch.0.join("分享 #1"));
    let path = scratch.0.join("export.png");
    if std::env::args().any(|arg| arg == "--manage") {
        return manage(&store, &path);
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

        for round in 1..=ROUNDS {
            for read in [round % 2 == 1, round % 2 == 0] {
                let (method, (p50, p95)) = if read {
                    (
                        "open",
                        measure(
                            || store.open_at(black_box(&saved), black_box(159)).map(|data| drop(black_box(data))),
                            |()| {},
                        ),
                    )
                } else {
                    ("validate", measure(|| store.validate_at(black_box(&saved), black_box(159)), |()| {}))
                };
                println!("{round}\t{len}\t{privacy:?}\t{method}\t{WARM}\t{SAMPLES}\t{p50}\t{p95}");
            }
        }
        store.revoke(&saved).unwrap();
        assert!(store.validate_at(&saved, 159).is_err() && store.open_at(&saved, 159).is_err());
        assert!(store.list().unwrap().is_empty());
    }
}
