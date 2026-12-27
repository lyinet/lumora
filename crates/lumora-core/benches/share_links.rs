//! Warm local link rechecks. Compare the public read operation with the
//! metadata-only path used by Manage Local Links. No AppKit or network.
use lumora_core::share::{LocalFileShareAdapter, ShareAdapter, ShareError, ShareOptions, SharePrivacy, ShareSource};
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

fn measure(mut run: impl FnMut() -> Result<(), ShareError>) -> (u128, u128) {
    for _ in 0..WARM {
        run().unwrap();
    }
    let mut samples = [0; SAMPLES];
    for sample in &mut samples {
        let start = Instant::now();
        run().unwrap();
        *sample = start.elapsed().as_nanos();
    }
    samples.sort_unstable();
    (samples[SAMPLES / 2], samples[(95 * SAMPLES).div_ceil(100) - 1])
}

fn main() {
    let path = std::env::temp_dir().join(format!("lumora-links-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let store = LocalFileShareAdapter::new(scratch.0.join("分享 #1"));
    let path = scratch.0.join("export.png");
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
                        measure(|| store.open_at(black_box(&saved), black_box(159)).map(|data| drop(black_box(data)))),
                    )
                } else {
                    ("validate", measure(|| store.validate_at(black_box(&saved), black_box(159))))
                };
                println!("{round}\t{len}\t{privacy:?}\t{method}\t{WARM}\t{SAMPLES}\t{p50}\t{p95}");
            }
        }
        store.revoke(&saved).unwrap();
        assert!(store.validate_at(&saved, 159).is_err() && store.open_at(&saved, 159).is_err());
        assert!(store.list().unwrap().is_empty());
    }
}
