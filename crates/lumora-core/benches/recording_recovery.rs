//! Warm MP4 scans. The default compares streaming through payloads in
//! 64 KiB chunks with seeking. --recovery-2 compares header seeks with
//! positional reads on Unix. --recovery-3 runs only the positional scan
//! for three short rounds. --recovery-4 runs four short rounds with the
//! reduced initial window. --recovery-5 adds a long init segment, packed
//! fragments and alternating small headers. --recovery-6 also checks large
//! init boxes, transient spikes, periodic headers and small size changes.
//! --recovery-7 adds early and late changes in the spacing of wide headers.
//! --recovery-8 adds successive misses, intervening metadata and packed wide headers.
//! --recovery-9 checks padding at and across the predicted window and short refill.
//! --recovery-10 adds consecutive growth, a plateau and a delayed increase.
//! --recovery-11 checks compact tails after growth and early wide returns.
//! --recovery-12 checks the interior of a first repeat and early wide returns.
//! --recovery-13 repeats the same cases with coalesced packed reads.
//! --recovery-14 widens one prediction after a compact group grows.
//! No decoder or AVFoundation dependency.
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

// The last moof always has a torn payload.
fn fragments(count: usize, pattern: &[usize]) -> Vec<usize> {
    pattern.iter().copied().cycle().take(count + 1).collect()
}

fn fixture(
    file: &mut File,
    payload: usize,
    moofs: &[usize],
    moov: usize,
    padding_after_second_moof: &[usize],
) -> io::Result<u64> {
    let body = vec![0x5a; payload];
    let padding = vec![0; moofs.iter().max().unwrap() - 12];
    let count = moofs.len() - 1;
    for (kind, size) in [(b"ftyp", 12), (b"moov", moov)] {
        file.write_all(&(size as u32).to_be_bytes())?;
        file.write_all(kind)?;
        file.write_all(&vec![0; size - 8])?;
    }
    let mut end = 12 + moov;
    for (i, &moof) in moofs.iter().enumerate() {
        if i < count {
            end += moof + 8 + payload;
        }
        file.write_all(&(moof as u32).to_be_bytes())?;
        file.write_all(b"moof")?;
        file.write_all(&(i as u32).to_be_bytes())?;
        file.write_all(&padding[..moof - 12])?;
        if i == 1 && i < count {
            for &size in padding_after_second_moof {
                file.write_all(&(size as u32).to_be_bytes())?;
                file.write_all(b"free")?;
                file.write_all(&vec![0; size - 8])?;
                end += size;
            }
        }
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
    let args: Vec<_> = std::env::args().collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let pass = (2..=14).rev().find(|n| has(&format!("--recovery-{n}"))).unwrap_or(0);
    let reverse = has("--reverse");
    let focused = pass >= 3;
    let positional_scan = pass >= 2;
    // When building this same bench against the previous revision, only
    // the expected counters change. The linked scanner selects the policy.
    let expect_aw = focused && has("--expect-aw");
    let expect_ax3 = focused && has("--expect-ax3");
    let expect_ax4 = positional_scan && has("--expect-ax4");
    let expect_ax5 = positional_scan && has("--expect-ax5");
    let expect_ax6 = positional_scan && has("--expect-ax6");
    let expect_ax7 = positional_scan && has("--expect-ax7");
    let expect_ax8 = positional_scan && has("--expect-ax8");
    let expect_ax9 = positional_scan && has("--expect-ax9");
    let expect_ax10 = positional_scan && has("--expect-ax10");
    let expect_ax11 = positional_scan && has("--expect-ax11");
    let legacy = expect_aw || expect_ax3 || expect_ax4;
    let ax6_or_later = !legacy && !expect_ax5;
    let ax7 = ax6_or_later && !expect_ax6;
    let ax8 = ax7 && !expect_ax7;
    let ax9 = ax8 && !expect_ax8;
    let ax10 = ax9 && !expect_ax9;
    let ax11 = ax10 && !expect_ax10;
    let ax12 = ax11 && !expect_ax11;
    let ax13 = ax12 && !has("--expect-ax12");
    let ax14 = ax13 && !has("--expect-ax13");
    // After one run of k compact groups, probe only the middle k - 2.
    let probe_saving = if ax12 { 1568 - 192 } else { 0 };
    // AX9 reserves an extra 16 bytes for an extended mdat after padding.
    let refill = if ax9 {
        80
    } else if ax8 {
        64
    } else {
        2048
    };
    let saved_per_miss = 2048 - refill;
    let initial = if ax6_or_later {
        192
    } else if expect_aw || expect_ax3 {
        64
    } else {
        56
    };
    // The first mdat header ends at 32 + moof. A miss adds a 2 KiB read.
    let first = |moof: usize| if moof as u64 + 32 <= initial { (1, initial) } else { (2, initial + 2048) };
    let tiny = |name, count, payload| {
        let bytes = if legacy { count as u64 * initial + 51 } else { initial + 64 + (count as u64 - 1) * 32 };
        (name, payload, fragments(count, &[12]), 12, (count as u64 + 1, bytes))
    };
    let mut cases = vec![tiny("short", 4, 256 * 1024), tiny("dense", 128, 64 * 1024), tiny("large", 16, 1024 * 1024)];
    // After the first fragment there are 31 full fragments and a torn one.
    let fixed = |name, moof, span| {
        let (reads, start) = first(moof);
        let span = if expect_aw { 2048 } else { span };
        let bytes = if legacy { start + 31 * span + moof as u64 + 8 + 31 } else { start + span + 31 * (span - 32) };
        (name, 256 * 1024, fragments(32, &[moof]), 12, (reads + 32, bytes))
    };
    if focused {
        cases.extend([fixed("compact", 128, 192), fixed("regular", 512, 576)]);
        // The first 512-byte moof outgrows the initial prediction once.
        let (reads, start) = first(128);
        let varying = if ax7 {
            // Fourteen full reads shrink from 544 to 192 bytes.
            (34, 18919 - 14 * (544 - 192) - saved_per_miss)
        } else if expect_aw {
            (34, 65767)
        } else {
            let span = if legacy { 576 } else { 544 };
            (reads + 33, start + 192 + 2048 + 30 * span + 167)
        };
        cases.push(("varying", 256 * 1024, fragments(32, &[128, 512]), 12, varying));
    }
    if positional_scan {
        cases.push(fixed("medium", 1536, 1600));
        let wide = if legacy { 65 * initial + 8 + 31 } else { initial + 64 + 64 * 32 };
        cases.push(("wide", 256 * 1024, fragments(32, &[3072]), 12, (66, wide)));
    }
    if pass >= 5 {
        // Controls for init padding, adjacent reads and first-jump slack.
        let counters = |old, prev, new| {
            if expect_ax4 {
                old
            } else if ax6_or_later {
                new
            } else {
                prev
            }
        };
        cases.extend([
            ("long_init", 256 * 1024, fragments(32, &[128]), 1024, counters((34, 35999), (34, 7256), (34, 7392))),
            (
                "packed",
                512,
                fragments(32, &[128]),
                12,
                counters(
                    (12, 18159),
                    (11, 18655),
                    if ax13 { (7, 192 + 2 * 2048 + 3 * 4096 + 2111) } else { (11, 18663) },
                ),
            ),
            ("drift", 256 * 1024, fragments(32, &[32, 64]), 12, counters((34, 5647), (34, 5183), (33, 3271))),
        ]);
    }
    if pass >= 6 {
        let mut lead = fragments(32, &[128]);
        lead[0] = 1536;
        let mut rebound = fragments(32, &[128]);
        for moof in rebound.iter_mut().step_by(9) {
            *moof = 1536;
        }
        let mut burst = fragments(32, &[128, 512]);
        burst[6] = 1800;
        let counters = |prev, new| if ax6_or_later { new } else { prev };
        let changed = |prev, sixth, seventh| if ax7 { seventh } else { counters(prev, sixth) };
        cases.extend([
            ("deep_init", 65536, fragments(32, &[512]), 4096, counters((35, 19576), (34, 19680))),
            ("deep_tiny", 65536, fragments(32, &[12]), 4096, counters((34, 1144), (34, 3296))),
            ("lead_in", 65536, lead, 12, counters((34, 50911), (34, 18656))),
            ("burst", 65536, burst, 12, changed((36, 54879), (35, 31207), (35, 30503 - 2 * saved_per_miss))),
            (
                "periodic",
                65536,
                fragments(32, &[1536, 128, 128, 128, 128]),
                12,
                changed((34, 50911), (34, 51047), (34, 27655 - 2 * probe_saving)),
            ),
            (
                "rebound",
                65536,
                rebound,
                12,
                changed((34, 50911), (35, 51687), (35, 35175 - saved_per_miss - 6 * probe_saving)),
            ),
            ("jitter", 65536, fragments(32, &[128, 128, 144]), 12, counters((34, 7256), (33, 5344))),
        ]);
        if pass >= 7 {
            // Two runs of three compact groups, then a wide header two
            // groups early (repeated) or two groups late (new interval).
            let mut early = fragments(32, &[128]);
            for i in [0, 4, 8, 10, 14, 18, 20, 24, 28, 30] {
                early[i] = 1536;
            }
            let mut late = fragments(32, &[128]);
            for i in [0, 4, 8, 14, 20, 26, 32] {
                late[i] = 1536;
            }
            cases.extend([
                (
                    "early",
                    65536,
                    early,
                    12,
                    changed((34, 50911), (34, 51047), (35, 50343 - saved_per_miss - probe_saving)),
                ),
                ("late", 65536, late, 12, changed((34, 52312), (34, 52448), (34, 34560 - 4 * probe_saving))),
            ]);
        }
    }
    if pass >= 8 {
        // Four misses after payload jumps. Without a jump, a full refill
        // still covers several adjacent headers in the packed control.
        let mut ramp = fragments(32, &[128]);
        ramp[1..5].copy_from_slice(&[256, 512, 1024, 1536]);
        // After two increases AX10 covers both remaining steps. The two
        // speculative reads at the cap give way to a learned 1,568 bytes.
        // AX14 covers the third fragment in 640 bytes instead of 320 + a refill.
        let ramp_reads = if ax14 { 34 } else { 35 };
        let prefix = 192 + 192 + refill + if ax14 { 640 } else { 320 + refill };
        // After two compact groups, trim the next six reads until
        // the eighth group commits the ordinary shrink to 160 bytes.
        let full = prefix + 1280 + 2 * 2048 + 7 * 1568 + 20 * 160;
        let trim = if ax11 { 1568 - 192 } else { 0 };
        let grown = full - 6 * trim;
        let ramp_counts = if ax10 { (ramp_reads, grown) } else { (37, 30400 - 4 * saved_per_miss) };
        let long = if ax10 {
            // Padding adds 32 to the learned span, doubled on the third read in AX14.
            (ramp_reads, grown + if ax14 { 64 } else { 32 } + 128)
        } else if ax8 && !ax9 {
            // AX8 fills its entire short refill with a 64-byte free box.
            (38, 30624 + refill)
        } else {
            (37, 30624 - 4 * saved_per_miss)
        };
        cases.extend([
            ("metadata", 65536, ramp.clone(), 12, ramp_counts),
            ("metadata_long", 65536, ramp.clone(), 12, long),
            ("ramp", 65536, ramp.clone(), 12, ramp_counts),
            (
                "packed_wide",
                128,
                fragments(32, &[512]),
                12,
                if ax13 { (8, 192 + 3 * 2048 + 3 * 4096 + 1335) } else { (11, 19175) },
            ),
        ]);
        if pass >= 9 {
            // The 8-byte mdat fits after 72 bytes of padding, but not 73.
            let over = if ax10 {
                // The padding miss disables short refills. AX14 avoids the next miss.
                (ramp_reads + 1, long.1 + 2048 + if ax14 { 0 } else { saved_per_miss })
            } else if ax9 {
                (38, 30624 + refill)
            } else {
                long
            };
            // A 160-byte moof leaves 32 bytes in the predicted 192-byte
            // window. The first free header fits; the next word spills.
            let mut split = ramp.clone();
            split[1] = 160;
            let saved_after_padding = if ax9 { 2048 - 192 } else { 0 };
            let split_counts = if ax10 {
                (ramp_reads, grown + 192 - refill)
            } else {
                (37, 30400 - saved_after_padding - 3 * saved_per_miss)
            };
            // A second 192-byte free box costs AX9 one extra read.
            // The next two media misses still get short refills.
            let limit_bytes = 25952 - 2 * saved_per_miss;
            let limit = if ax10 {
                // The learned 1,664 bytes now cover the final step directly.
                (36, 192 + 192 + 192 + 2048 + 416 + 80 + 9 * 1664 + 2048 + 20 * 160)
            } else if ax9 {
                (37, limit_bytes + 192)
            } else {
                (36, limit_bytes)
            };
            cases.extend([
                ("metadata_fit", 65536, ramp.clone(), 12, long),
                ("metadata_over", 65536, ramp.clone(), 12, over),
                ("metadata_split", 65536, split.clone(), 12, split_counts),
                ("metadata_pair", 65536, split.clone(), 12, split_counts),
                ("metadata_limit", 65536, split, 12, limit),
            ]);
            if pass >= 10 {
                // A 1,280-byte prediction covers 1,272 bytes plus mdat.
                // One more byte forces a refill. Stop and restart growth
                // to measure overreads and coverage after the boost expires.
                let mut fit = ramp.clone();
                fit[3] = 1272;
                let mut over = ramp.clone();
                over[3] = 1273;
                let mut stop = ramp.clone();
                stop[3..].fill(512);
                let mut late = ramp.clone();
                late[4..6].copy_from_slice(&[1024, 1200]);
                let over_counts = if ax10 { (ramp_reads + 1, grown + refill) } else { (37, ramp_counts.1 + 32) };
                // The final 512-byte moof has only 8 + 31 bytes after it.
                let stop_counts = (ramp_reads, prefix + 29 * 640 + (512 + 8 + 31) + if ax10 { 640 } else { 0 });
                let late_counts = if ax10 {
                    (ramp_reads, prefix + 1280 + 2048 + 9 * 1280 + 19 * 160)
                } else {
                    (36, prefix + 640 + refill + 10 * 1280 + 19 * 160)
                };
                cases.extend([
                    ("ramp_fit", 65536, fit, 12, ramp_counts),
                    ("ramp_over", 65536, over, 12, over_counts),
                    ("ramp_stop", 65536, stop, 12, stop_counts),
                    ("ramp_late", 65536, late, 12, late_counts),
                ]);
                if pass >= 11 {
                    // An exact fit or one-byte miss after two compact
                    // groups, or a return to wide groups after one or two.
                    let tail = |start, size| {
                        let mut sizes = ramp.clone();
                        sizes[start..].fill(size);
                        sizes
                    };
                    let resumed = full + 20 * (1568 - 160);
                    let miss = if ax11 { 1 } else { 0 };
                    let over_bytes = full + 20 * (224 - 160) - trim + miss * refill;
                    cases.extend([
                        ("drop_fit", 65536, tail(7, 184), 12, (ramp_reads, grown + 20 * (192 - 160))),
                        ("drop_over", 65536, tail(7, 185), 12, (ramp_reads + miss, over_bytes)),
                        ("drop_one", 65536, tail(6, 1536), 12, (ramp_reads, resumed)),
                        ("drop_rebound", 65536, tail(7, 1536), 12, (ramp_reads + miss, resumed - trim + miss * refill)),
                    ]);
                }
            }
        }
    }
    if pass >= 12 {
        // A wide group, four compact groups, then a second wide group.
        // The first compact group and the fourth keep the full span.
        let run = |name, tail: &[usize], probes, early| {
            let mut sizes = vec![1536, 128, 128, 128, 128, 1536];
            sizes.extend_from_slice(tail);
            let groups = sizes.len() as u64;
            let misses = u64::from(ax12 && early);
            let bytes = 192 + 2048 + 1600 + (groups - 2) * 1568 - probes * probe_saving + misses * refill;
            (name, 65536, sizes, 12, (groups + 1 + misses, bytes))
        };
        cases.extend([
            run("run_fit", &[128, 184, 184, 128, 1536], 2, false),
            run("run_guard", &[128, 128, 128, 1536], 2, false),
            run("run_first", &[1536], 0, false),
            run("run_over", &[128, 185, 1536], 1, true),
            // Two early returns. Only the first one should need a refill.
            run("run_retry", &[128, 1536, 128, 128, 128, 128, 1536, 128, 1536], 1, true),
        ]);
    }
    if reverse {
        cases.reverse();
    }
    let extra = if positional_scan { "\treads" } else { "" };
    let (label, rounds) = if focused { ("round", pass) } else { ("pair", 5) };
    println!("{label}\tcase\tmethod\tbytes_read\tend\tp50_us\tp95_us{extra}");
    for (case, payload, moofs, moov, expected_window) in cases {
        let count = moofs.len() - 1;
        let mut f = File::create_new(&path)?;
        let padding: &[usize] = match case {
            "metadata" => &[24],
            "metadata_long" | "metadata_split" => &[64],
            "metadata_fit" => &[72],
            "metadata_over" => &[73],
            "metadata_pair" => &[32, 80],
            "metadata_limit" => &[32, 192],
            _ => &[],
        };
        let expected = fixture(&mut f, payload, &moofs, moov, padding)?;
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
                        assert_eq!((r.reads, r.bytes), expected_window, "{case}");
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
