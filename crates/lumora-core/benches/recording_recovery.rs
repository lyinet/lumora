//! Warm MP4 scans. The default compares streaming through payloads in
//! 64 KiB chunks with seeking. --recovery-2 compares header seeks with
//! positional reads on Unix. No decoder or AVFoundation dependency.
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

fn fixture(file: &mut File, count: usize, payload: usize, moof: usize) -> io::Result<u64> {
    let body = vec![0x5a; payload];
    let padding = vec![0; moof - 12];
    for kind in [b"ftyp", b"moov"] {
        file.write_all(&12u32.to_be_bytes())?;
        file.write_all(kind)?;
        file.write_all(&[0; 4])?;
    }
    for i in 0..=count {
        file.write_all(&(moof as u32).to_be_bytes())?;
        file.write_all(b"moof")?;
        file.write_all(&(i as u32).to_be_bytes())?;
        file.write_all(&padding)?;
        file.write_all(&(payload as u32 + 8).to_be_bytes())?;
        file.write_all(b"mdat")?;
        file.write_all(if i == count { &body[..31] } else { &body })?;
    }
    Ok((24 + count * (moof + 8 + payload)) as u64)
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
    Err(io::Error::new(io::ErrorKind::Unsupported, "--recovery-2 requires Unix"))
}

fn main() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("lumora-recovery-{}.mp4", std::process::id()));
    let second = std::env::args().any(|arg| arg == "--recovery-2");
    // Fixture shape and expected (read requests, bytes) for the positional scan.
    // Small boxes share a 64-byte read. The last payload has only 31 bytes.
    let mut cases = vec![
        ("short", 4, 256 * 1024, 12, (5, 307)),
        ("dense", 128, 64 * 1024, 12, (129, 8243)),
        ("large", 16, 1024 * 1024, 12, (17, 1075)),
    ];
    if second {
        // Medium promotes after the first miss. Wide skips across the
        // entire 2 KiB window, so both headers get small reads.
        cases.extend([("medium", 32, 256 * 1024, 1536, (34, 67175)), ("wide", 32, 256 * 1024, 3072, (66, 4199))]);
    }
    let extra = if second { "\treads" } else { "" };
    println!("pair\tcase\tmethod\tbytes_read\tend\tp50_us\tp95_us{extra}");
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
        for pair in 1..=5 {
            for baseline in [pair % 2 == 1, pair % 2 == 0] {
                let windowed = second && !baseline;
                r.streaming = !second && baseline;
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
                let extra = if second { format!("\t{}", r.reads) } else { String::new() };
                println!("{pair}\t{case}\t{method}\t{}\t{expected}\t{:.3}\t{:.3}{extra}", r.bytes, us[10], us[19]);
            }
        }
        drop(r);
        fs::remove_file(&path)?;
    }
    Ok(())
}
