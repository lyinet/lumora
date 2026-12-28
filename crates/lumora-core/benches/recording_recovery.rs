//! Warm MP4 scans. The default compares streaming through payloads in
//! 64 KiB chunks with seeking. --recovery-2 compares header seeks with
//! positional reads on Unix. --recovery-3 runs only the positional scan
//! for three short rounds. --recovery-4 runs four short rounds with the
//! reduced initial window. No decoder or AVFoundation dependency.
use lumora_core::recording::draft::complete_prefix;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::time::Instant;

const SAMPLES: usize = 21;
const WARM: usize = 3;

struct Reader {
    file: File,
    streaming: bool,
    position: u64,
    bytes: u64,
    reads: u64,
    buf: Box<[u8]>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.reads += 1;
        self.position += n as u64;
        self.bytes += n as u64;
        Ok(n)
    }
}

impl Seek for Reader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        if let SeekFrom::Start(offset) = pos {
            if self.streaming && self.position <= offset {
                while self.position < offset {
                    let n = (offset - self.position).min(self.buf.len() as u64) as usize;
                    self.file.read_exact(&mut self.buf[..n])?;
                    self.reads += 1;
                    self.bytes += n as u64;
                    self.position += n as u64;
                }
                return Ok(offset);
            }
        }
        self.position = self.file.seek(pos)?;
        Ok(self.position)
    }
}

fn fixture(file: &mut File, count: usize, payload: usize, moofs: [usize; 2]) -> io::Result<u64> {
    let body = vec![0x5a; payload];
    let padding = vec![0; moofs[0].max(moofs[1]) - 12];
    for kind in [b"ftyp", b"moov"] {
        file.write_all(&12u32.to_be_bytes())?;
        file.write_all(kind)?;
        file.write_all(&[0; 4])?;
    }
    let mut end = 24;
    for i in 0..=count {
        let moof = moofs[i % 2];
        if i < count {
            end += moof + 8 + payload;
        }
        file.write_all(&(moof as u32).to_be_bytes())?;
        file.write_all(b"moof")?;
        file.write_all(&(i as u32).to_be_bytes())?;
        file.write_all(&padding[..moof - 12])?;
        file.write_all(&(payload as u32 + 8).to_be_bytes())?;
        file.write_all(b"mdat")?;
        file.write_all(if i == count { &body[..31] } else { &body })?;
    }
    Ok(end as u64)
}

#[cfg(unix)]
fn positional(r: &mut Reader, len: u64) -> io::Result<u64> {
    use lumora_core::recording::draft::complete_prefix_at;
    use std::os::unix::fs::FileExt;
    complete_prefix_at(len, |buf, at| {
        r.file.read_exact_at(buf, at)?;
        r.bytes += buf.len() as u64;
        r.reads += 1;
        Ok(())
    })
}

#[cfg(not(unix))]
fn positional(_: &mut Reader, _: u64) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Positional scans require Unix · 定位扫描需要 Unix · 定位掃描需要 Unix",
    ))
}

fn main() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("lumora-recovery-{}.mp4", std::process::id()));
    let third = std::env::args().any(|arg| arg == "--recovery-3");
    let fourth = std::env::args().any(|arg| arg == "--recovery-4");
    let reverse = std::env::args().any(|arg| arg == "--reverse");
    let focused = third || fourth;
    let positional_scan = focused || std::env::args().any(|arg| arg == "--recovery-2");
    // When building this same bench against the previous revision, only
    // the expected counters change. The linked scanner selects the policy.
    let expect_aw = focused && std::env::args().any(|arg| arg == "--expect-aw");
    let expect_ax3 = focused && std::env::args().any(|arg| arg == "--expect-ax3");
    // Fixture shape and expected (read requests, bytes) for the positional scan.
    // The final read contains a 12-byte moof, an 8-byte mdat header and 31 bytes of payload.
    let small = if expect_aw || expect_ax3 { 64 } else { 56 };
    let mut cases = vec![
        ("short", 4, 256 * 1024, [12; 2], (5, 4 * small + 51)),
        ("dense", 128, 64 * 1024, [12; 2], (129, 128 * small + 51)),
        ("large", 16, 1024 * 1024, [12; 2], (17, 16 * small + 51)),
    ];
    // Two reads for the initial headers, then 31 more complete fragments
    // and one torn fragment whose last read stops at EOF.
    let fixed = |name, moof, span| {
        let span = if expect_aw { 2048 } else { span };
        let bytes = small + 2048 + 31 * span + moof as u64 + 8 + 31;
        (name, 32, 256 * 1024, [moof; 2], (34, bytes))
    };
    if focused {
        cases.extend([fixed("compact", 128, 192), fixed("regular", 512, 576)]);
        // The first 512-byte moof outgrows the 192-byte prediction once.
        // The remaining 30 full fragments fit in 576 bytes per read.
        let varying = if expect_aw { (34, 65767) } else { (35, small + 2048 + 192 + 2048 + 30 * 576 + 167) };
        cases.push(("varying", 32, 256 * 1024, [128, 512], varying));
    }
    if positional_scan {
        // Wide skips across the entire 2 KiB window, so both headers get small reads.
        cases.push(fixed("medium", 1536, 1600));
        cases.push(("wide", 32, 256 * 1024, [3072; 2], (66, 65 * small + 8 + 31)));
    }
    if reverse {
        cases.reverse();
    }
    let extra = if positional_scan { "\treads" } else { "" };
    let (label, rounds) = if fourth {
        ("round", 4)
    } else if third {
        ("round", 3)
    } else {
        ("pair", 5)
    };
    println!("{label}\tcase\tmethod\tbytes_read\tend\tp50_us\tp95_us{extra}");
    for (case, count, payload, moof, expected_window) in cases {
        let mut f = File::create_new(&path)?;
        let expected = fixture(&mut f, count, payload, moof)?;
        let len = f.metadata()?.len();
        drop(f);
        let mut r = Reader {
            file: File::open(&path)?,
            streaming: false,
            position: 0,
            bytes: 0,
            reads: 0,
            buf: vec![0; 65536].into_boxed_slice(),
        };
        for pair in 1..=rounds {
            for baseline in [pair % 2 == 1, pair % 2 == 0] {
                if focused && baseline {
                    continue;
                }
                let windowed = positional_scan && !baseline;
                r.streaming = !positional_scan && baseline;
                let method = if windowed {
                    "window"
                } else if r.streaming {
                    "stream"
                } else {
                    "seek"
                };
                let mut us = [0.0; SAMPLES];
                for i in 0..WARM + SAMPLES {
                    r.bytes = 0;
                    r.reads = 0;
                    let start = Instant::now();
                    let end = if windowed { positional(&mut r, len)? } else { complete_prefix(&mut r)? };
                    let elapsed = start.elapsed().as_secs_f64() * 1e6;
                    assert_eq!(end, expected);
                    if windowed {
                        assert_eq!((r.reads, r.bytes), expected_window);
                    } else if r.streaming {
                        assert_eq!(r.bytes, len - 31);
                    } else {
                        let headers = (4 + 2 * count) as u64;
                        assert_eq!((r.reads, r.bytes), (headers, headers * 8));
                    }
                    if i >= WARM {
                        us[i - WARM] = elapsed;
                    }
                }
                us.sort_by(f64::total_cmp);
                let extra = if positional_scan { format!("\t{}", r.reads) } else { String::new() };
                println!("{pair}\t{case}\t{method}\t{}\t{expected}\t{:.3}\t{:.3}{extra}", r.bytes, us[10], us[19]);
            }
        }
        drop(r);
        fs::remove_file(&path)?;
    }
    Ok(())
}
