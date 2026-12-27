//! Short, serial replay through the real share adapter. No HTTP or wall-clock backoff.
//! Compare whole PUT retries against part PUT retries at the same logical offset.

use std::fs::{self, File};
use std::hint::black_box;
use std::io::{Error, ErrorKind, Read, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lumora_core::share::{
    MultipartStore, MultipartUpload, S3CompatibleShareAdapter, S3CompatibleStore, ShareError, ShareObjectMetadata,
    ShareOptions, ShareSource, PART_BYTES,
};

const TAIL: usize = 64 * 1024;
const LARGE: usize = 4 * PART_BYTES + TAIL;
const RUNS: usize = 9;

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    len: usize,
    fail_part: usize,
    failures: usize,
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

    fn measure(self, source: &ShareSource, multipart: bool) -> u128 {
        let store = Sink { case: self, multipart, stats: Mutex::default() };
        let adapter = S3CompatibleShareAdapter::new(store, "bench");
        let start = Instant::now();
        let result = adapter.publish_at(source, ShareOptions::default(), 100);
        let nanos = start.elapsed().as_nanos();
        if self.failures < 3 {
            black_box(result.unwrap());
        } else {
            assert!(matches!(result, Err(ShareError::Io(e)) if e.kind() == ErrorKind::ConnectionReset));
        }
        assert_eq!(adapter.into_store().stats.into_inner().unwrap(), self.expected(multipart));
        nanos
    }

    fn run(self, source: &ShareSource, group: usize) {
        let mut samples = [[0; RUNS]; 2];
        // Warm both paths once, then alternate which path goes first.
        for round in 0..=RUNS {
            for order in 0..2 {
                let mode = (group + round + order) % 2;
                let nanos = self.measure(source, mode == 1);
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
    println!(
        "group\tcase\tmode\tfile_bytes\tfaults\tputs\tsent_bytes\tbegins\tcompletes\taborts\tsuccess\truns\tp50_ns"
    );
    for (name, fail_part, failures) in
        [("clean", 1, 0), ("middle", 3, 1), ("tail", 5, 1), ("twice", 5, 2), ("exhausted", 5, 3)]
    {
        for group in 1..=3 {
            Case { name, len: LARGE, fail_part, failures }.run(&source, group);
        }
    }
    fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(TAIL as u64).unwrap();
    for group in 1..=3 {
        Case { name: "small", len: TAIL, fail_part: 1, failures: 0 }.run(&source, group);
    }
    fs::remove_file(path).unwrap();
}
