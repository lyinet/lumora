//! Short, warm-cache comparison of two ways of traversing the same MP4
//! boxes. The streaming reference consumes intervening payloads in 64 KiB
//! chunks. Both paths use the production prefix parser and verify the
//! boundary before reporting. No decoder or AVFoundation dependency.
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
    buf: Box<[u8]>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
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

fn fixture(file: &mut File, count: usize, payload: usize) -> io::Result<u64> {
    let body = vec![0x5a; payload];
    for kind in [b"ftyp", b"moov"] {
        file.write_all(&12u32.to_be_bytes())?;
        file.write_all(kind)?;
        file.write_all(&[0; 4])?;
    }
    for i in 0..=count {
        file.write_all(&12u32.to_be_bytes())?;
        file.write_all(b"moof")?;
        file.write_all(&(i as u32).to_be_bytes())?;
        file.write_all(&(payload as u32 + 8).to_be_bytes())?;
        file.write_all(b"mdat")?;
        file.write_all(if i == count { &body[..31] } else { &body })?;
    }
    Ok((24 + count * (20 + payload)) as u64)
}

fn main() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("lumora-recovery-{}.mp4", std::process::id()));
    println!("pair\tcase\tmethod\tbytes_read\tend\tp50_us\tp95_us");
    for (case, count, payload) in [("short", 4, 256 * 1024), ("dense", 128, 64 * 1024), ("large", 16, 1024 * 1024)] {
        let mut f = File::create_new(&path)?;
        let expected = fixture(&mut f, count, payload)?;
        drop(f);
        let mut r = Reader {
            file: File::open(&path)?,
            streaming: false,
            position: 0,
            bytes: 0,
            buf: vec![0; 65536].into_boxed_slice(),
        };
        for pair in 1..=5 {
            for streaming in [pair % 2 == 1, pair % 2 == 0] {
                r.streaming = streaming;
                let mut us = [0.0; SAMPLES];
                for i in 0..WARM + SAMPLES {
                    r.bytes = 0;
                    let start = Instant::now();
                    let end = complete_prefix(&mut r)?;
                    let elapsed = start.elapsed().as_secs_f64() * 1e6;
                    assert_eq!(end, expected);
                    assert_eq!(r.bytes, if streaming { expected + 20 } else { (8 * (4 + 2 * count)) as u64 });
                    if i >= WARM {
                        us[i - WARM] = elapsed;
                    }
                }
                us.sort_by(f64::total_cmp);
                let method = if streaming { "stream" } else { "seek" };
                println!("{pair}\t{case}\t{method}\t{}\t{expected}\t{:.3}\t{:.3}", r.bytes, us[10], us[19]);
            }
        }
        drop(r);
        fs::remove_file(&path)?;
    }
    Ok(())
}
