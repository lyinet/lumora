//! Short, serial replay through the real share adapter. No HTTP or wall-clock backoff.
//! Compare whole PUT retries against part PUT retries at the same logical offset.
//! Pass `-- --parts` for a single build's multipart timings and a small-file control.
//! Use `-- --parts-short` for the same cases with one warmup and nine samples.
//! Use `-- --parts-reuse-short` to retain a multipart buffer across each case's ten calls.
//! On Linux, `-- --parts-reads` counts reads separately from the timing runs.
//! Add `--parts-resize` to the short or read runs to change the file during begin.
//! Add `--expect-late-abort` only when measuring the pre-check baseline.

use std::fs::{self, File};
use std::hint::black_box;
use std::io::{Error, ErrorKind, Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lumora_core::share::{
    MultipartBuffer, MultipartStore, MultipartUpload, S3CompatibleShareAdapter, S3CompatibleStore, ShareError,
    ShareObjectMetadata, ShareOptions, ShareSource, PART_BYTES,
};

const TAIL: usize = 64 * 1024;
const LARGE: usize = 4 * PART_BYTES + TAIL;
const RUNS: usize = 9;

#[derive(Clone, Copy)]
struct Resize {
    len: usize,
    expect_late_abort: bool,
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    len: usize,
    fail_part: usize,
    failures: usize,
    resize: Option<Resize>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Stats {
    puts: usize,
    sent: usize,
    faults: usize,
    begins: usize,
    completes: usize,
    aborts: usize,
}

struct Sink {
    case: Case,
    multipart: bool,
    writer: Option<File>,
    stats: Mutex<Stats>,
}

impl Sink {
    fn receive(&self, number: usize, bytes: &[u8]) -> Result<(), ShareError> {
        black_box(bytes);
        let mut stats = self.stats.lock().unwrap();
        stats.sent += bytes.len();
        if number == self.case.fail_part && stats.faults < self.case.failures {
            stats.faults += 1;
            return Err(Error::from(ErrorKind::ConnectionReset).into());
        }
        Ok(())
    }
}

impl S3CompatibleStore for Sink {
    fn multipart(&self) -> Option<&dyn MultipartStore> {
        self.multipart.then_some(self)
    }

    fn put_file(&self, _: &str, source: &ShareSource, _: &ShareObjectMetadata) -> Result<(), ShareError> {
        self.stats.lock().unwrap().puts += 1;
        let mut file = File::open(source.path())?;
        let mut buffer = vec![0; self.case.len.min(PART_BYTES)];
        for (index, offset) in (0..self.case.len).step_by(PART_BYTES).enumerate() {
            let part = &mut buffer[..(self.case.len - offset).min(PART_BYTES)];
            file.read_exact(part)?;
            self.receive(index + 1, part)?;
        }
        Ok(())
    }

    fn retry_delay(&self, error: &ShareError, _: Duration) -> Option<Duration> {
        matches!(error, ShareError::Io(e) if e.kind() == ErrorKind::ConnectionReset).then_some(Duration::ZERO)
    }

    fn share_url(&self, _: &str, _: lumora_core::share::SharePrivacy, _: Option<u64>) -> Result<String, ShareError> {
        Ok("https://example.invalid/bench".into())
    }

    fn delete_object(&self, _: &str) -> Result<(), ShareError> {
        unreachable!()
    }
}

impl MultipartStore for Sink {
    fn begin_multipart(
        &self,
        _: &str,
        _: &ShareObjectMetadata,
        len: u64,
    ) -> Result<Box<dyn MultipartUpload + '_>, ShareError> {
        assert_eq!(len, self.case.len as u64);
        self.stats.lock().unwrap().begins += 1;
        if let Some(resize) = self.case.resize {
            self.writer.as_ref().unwrap().set_len(resize.len as u64)?;
        }
        Ok(Box::new(self))
    }
}

impl MultipartUpload for &Sink {
    fn put_part(&mut self, number: u32, bytes: &[u8]) -> Result<(), ShareError> {
        self.stats.lock().unwrap().puts += 1;
        self.receive(number as usize, bytes)
    }

    fn complete(&mut self) -> Result<(), ShareError> {
        self.stats.lock().unwrap().completes += 1;
        Ok(())
    }

    fn abort(&mut self) -> Result<(), ShareError> {
        self.stats.lock().unwrap().aborts += 1;
        Ok(())
    }
}

impl Case {
    // Independently account for bytes through the failed part, including its final byte.
    fn expected(self, enabled: bool) -> Stats {
        if let Some(resize) = self.resize {
            // A short final part cannot be sent. Growth used to be caught
            // only after the last announced byte had already been sent.
            let sent = if !resize.expect_late_abort {
                0
            } else if resize.len < self.len {
                resize.len / PART_BYTES * PART_BYTES
            } else {
                self.len
            };
            return Stats { begins: 1, aborts: 1, puts: sent.div_ceil(PART_BYTES), sent, ..Stats::default() };
        }
        let multipart = enabled && self.len > PART_BYTES;
        let success = self.failures < 3;
        let prefix = (self.fail_part - 1) * PART_BYTES;
        let stop = (prefix + PART_BYTES).min(self.len);
        let replay = if multipart { stop - prefix } else { stop };
        let extra = self.failures - usize::from(!success);
        let logical_parts = if success { self.len.div_ceil(PART_BYTES) } else { self.fail_part };
        Stats {
            puts: (if multipart { logical_parts } else { 1 }) + extra,
            sent: (if success { self.len } else { stop }) + extra * replay,
            faults: self.failures,
            begins: usize::from(multipart),
            completes: usize::from(multipart && success),
            aborts: usize::from(multipart && !success),
        }
    }

    fn measure(self, source: &ShareSource, multipart: bool, buffer: Option<&mut MultipartBuffer>) -> (u128, Stats) {
        let writer = self.resize.map(|_| File::options().write(true).open(source.path()).unwrap());
        let store = Sink { case: self, multipart, writer, stats: Mutex::default() };
        let adapter = S3CompatibleShareAdapter::new(store, "bench");
        let start = Instant::now();
        let result = match buffer {
            Some(buffer) => adapter.publish_at_with_buffer(source, ShareOptions::default(), 100, buffer),
            None => adapter.publish_at(source, ShareOptions::default(), 100),
        };
        let nanos = start.elapsed().as_nanos();
        let store = adapter.into_store();
        if let Some(resize) = self.resize {
            store.writer.unwrap().set_len(self.len as u64).unwrap();
            if resize.len < self.len {
                assert!(matches!(result, Err(ShareError::Io(e)) if e.kind() == ErrorKind::UnexpectedEof));
            } else {
                assert!(matches!(result, Err(ShareError::InvalidSource(_))));
            }
        } else if self.failures < 3 {
            black_box(result.unwrap());
        } else {
            assert!(matches!(result, Err(ShareError::Io(e)) if e.kind() == ErrorKind::ConnectionReset));
        }
        let stats = store.stats.into_inner().unwrap();
        assert_eq!(stats, self.expected(multipart));
        (nanos, stats)
    }

    fn run_reads(self, source: &ShareSource, report_parts: bool) {
        // One read per snapshot, including the read counted by the next snapshot.
        fn syscr() -> u64 {
            let mut buf = [0; 1024];
            let n = File::open("/proc/self/io").unwrap().read(&mut buf).unwrap();
            std::str::from_utf8(&buf[..n])
                .unwrap()
                .lines()
                .find_map(|line| line.strip_prefix("syscr: "))
                .unwrap()
                .parse()
                .unwrap()
        }

        let before = syscr();
        assert_eq!(syscr() - before, 1);
        for mode in ["fresh", "reuse"] {
            let mut buffer = (mode == "reuse").then(MultipartBuffer::default);
            for sample in 0..=RUNS {
                let start = syscr();
                let (_, stats) = self.measure(source, true, buffer.as_mut());
                let reads = syscr() - start - 1;
                if report_parts {
                    println!("{mode}\tupload_{}\t{sample}\t{reads}\t{}\t{}", self.name, stats.puts, stats.sent);
                } else {
                    println!("{mode}\tupload_{}\t{sample}\t{reads}", self.name);
                }
            }
        }
    }

    fn run_parts<const SAMPLES: usize>(self, source: &ShareSource, warmups: usize, reuse: bool) {
        let mut buffer = reuse.then(MultipartBuffer::default);
        for _ in 0..warmups {
            self.measure(source, true, buffer.as_mut());
        }
        let mut times = [0; SAMPLES];
        for sample in &mut times {
            *sample = self.measure(source, true, buffer.as_mut()).0;
        }
        times.sort_unstable();
        let p50 = times[SAMPLES / 2] as f64 / 1e6;
        let p95 = times[(SAMPLES * 95).div_ceil(100) - 1] as f64 / 1e6;
        println!("upload_{}\t{SAMPLES}\t{p50:.6}\t{p95:.6}", self.name);
    }

    fn run(self, source: &ShareSource, group: usize) {
        let mut samples = [[0; RUNS]; 2];
        // Warm both paths once, then alternate which path goes first.
        for round in 0..=RUNS {
            for order in 0..2 {
                let mode = (group + round + order) % 2;
                let (nanos, _) = self.measure(source, mode == 1, None);
                if round > 0 {
                    samples[mode][round - 1] = nanos;
                }
            }
        }
        for (index, mut times) in samples.into_iter().enumerate() {
            times.sort_unstable();
            let mode = ["whole", "multipart"][index];
            let s = self.expected(index == 1);
            println!(
                "{group}\t{}\t{mode}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{RUNS}\t{}",
                self.name,
                self.len,
                s.faults,
                s.puts,
                s.sent,
                s.begins,
                s.completes,
                s.aborts,
                usize::from(self.failures < 3),
                times[RUNS / 2]
            );
        }
    }
}

fn main() {
    let reads = std::env::args().any(|arg| arg == "--parts-reads");
    let resize = std::env::args().any(|arg| arg == "--parts-resize");
    let expect_late_abort = std::env::args().any(|arg| arg == "--expect-late-abort");
    assert!(!reads || cfg!(target_os = "linux"), "Linux only · 仅限 Linux · 僅限 Linux");
    let path = std::env::temp_dir().join(format!("lumora-upload-bench-{}.mp4", std::process::id()));
    let mut file = File::create_new(&path).unwrap();
    let block = vec![0x5a; PART_BYTES];
    for _ in 0..4 {
        file.write_all(&block).unwrap();
    }
    file.write_all(&block[..TAIL]).unwrap();
    drop(block);
    drop(file);
    let source = ShareSource::from_path(&path).unwrap();
    let reuse = std::env::args().any(|arg| arg == "--parts-reuse-short");
    let short = reuse || std::env::args().any(|arg| arg == "--parts-short");
    let parts_only = reads || short || std::env::args().any(|arg| arg == "--parts");
    assert!(!resize || short || reads);
    assert!(!expect_late_abort || resize);
    if reads && resize {
        println!("mode\tmetric\tsample\tsyscr\tputs\tsent_bytes");
    } else if reads {
        println!("mode\tmetric\tsample\tsyscr");
    } else if parts_only {
        println!("metric\tsamples\tp50_ms\tp95_ms");
    } else {
        println!(
            "group\tcase\tmode\tfile_bytes\tfaults\tputs\tsent_bytes\tbegins\tcompletes\taborts\tsuccess\truns\tp50_ns"
        );
    }
    let run = |case: Case| {
        if reads {
            case.run_reads(&source, resize);
        } else if short {
            case.run_parts::<RUNS>(&source, 1, reuse);
        } else if parts_only {
            case.run_parts::<41>(&source, 3, false);
        } else {
            for group in 1..=3 {
                case.run(&source, group);
            }
        }
    };
    let clean = Case { name: "clean", len: LARGE, fail_part: 1, failures: 0, resize: None };
    for (name, fail_part, failures) in
        [("clean", 1, 0), ("middle", 3, 1), ("tail", 5, 1), ("twice", 5, 2), ("exhausted", 5, 3)]
    {
        run(Case { name, fail_part, failures, ..clean });
    }
    if resize {
        for (name, len) in [("shrink", LARGE - 1), ("grow", LARGE + 1)] {
            run(Case { name, resize: Some(Resize { len, expect_late_abort }), ..clean });
        }
    }
    let shrink = |len: usize| fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(len as u64).unwrap();
    if parts_only {
        shrink(PART_BYTES + 1);
        run(Case { name: "boundary", len: PART_BYTES + 1, ..clean });
    }
    shrink(TAIL);
    run(Case { name: "small", len: TAIL, ..clean });
    fs::remove_file(path).unwrap();
}
